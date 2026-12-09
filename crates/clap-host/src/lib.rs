//! A small CLAP host: enough to run decks, nothing a deck doesn't need.
//!
//! - [`Bundle::load`] opens a `.clap` and initialises its entry.
//! - [`Bundle::instantiate`] makes an [`Instance`] (created and `init`ed on
//!   the calling thread, which this host treats as the main thread).
//! - On the main thread: parameters ([`Instance::params`]), state
//!   ([`Instance::save_state`] / [`Instance::load_state`]), `activate`, and
//!   [`Instance::idle`] to run the plugin's main-thread callbacks.
//! - [`Instance::processor`] hands out the audio-thread half, which starts
//!   processing on its first [`Processor::process`] and stops when dropped.
//!   [`Processor::set_transport`] gives it the host's clock (tempo, beat,
//!   bar, playing) for the blocks that follow: what a drum machine or a
//!   tempo-synced effect follows.
//!
//! Threads follow CLAP's rules: the host answers `clap.thread-check` with
//! the thread that made the instance as main, any other as audio.

use anyhow::{anyhow, bail, Context, Result};
use clap_sys::{
    audio_buffer::clap_audio_buffer,
    entry::clap_plugin_entry,
    events::*,
    ext::{audio_ports::*, params::*, state::*, thread_check::*},
    factory::plugin_factory::*,
    fixedpoint::CLAP_BEATTIME_FACTOR,
    host::clap_host,
    plugin::clap_plugin,
    process::*,
    stream::{clap_istream, clap_ostream},
    version::CLAP_VERSION,
};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::ThreadId;

/// An opened `.clap` file.
pub struct Bundle {
    path: PathBuf,
    entry: *const clap_plugin_entry,
    factory: *const clap_plugin_factory,
    _lib: libloading::Library,
}

unsafe impl Send for Bundle {}
unsafe impl Sync for Bundle {}

/// A plugin the bundle offers.
#[derive(Clone, Debug)]
pub struct Descriptor {
    pub id: String,
    pub name: String,
    pub version: String,
}

/// The library to open for a `.clap`: on macOS a bundle is a directory, its
/// library at `Contents/MacOS/<name>` (the executable Info.plist names,
/// conventionally the bundle's own name); elsewhere the file itself.
/// Always an absolute path: given a bare file name ("Mixer.clap"), dlopen
/// searches the system's library folders, not the current directory.
fn library_in(path: &Path) -> PathBuf {
    let path = &std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    if !path.is_dir() { return path.to_owned(); }
    let macos = path.join("Contents/MacOS");
    let named = macos.join(path.file_stem().unwrap_or_default());
    if named.is_file() { return named; }
    // Otherwise the one file there.
    std::fs::read_dir(&macos).ok()
        .and_then(|mut d| d.find_map(|e| e.ok().map(|e| e.path()).filter(|p| p.is_file())))
        .unwrap_or(named)
}

fn cstr(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

impl Bundle {
    pub fn load(path: &Path) -> Result<Bundle> {
        let lib = unsafe { libloading::Library::new(library_in(path)) }.with_context(|| format!("dlopen {}", path.display()))?;
        let entry: *const clap_plugin_entry = unsafe {
            *lib.get::<*const clap_plugin_entry>(b"clap_entry\0").context("no clap_entry symbol")?
        };
        // `clap_entry` is the struct itself: the symbol's address.
        let entry = if entry.is_null() { bail!("null clap_entry") } else { entry };
        let e = unsafe { &*entry };
        let p = CString::new(path.to_string_lossy().as_bytes())?;
        if !unsafe { (e.init.ok_or_else(|| anyhow!("entry has no init"))?)(p.as_ptr()) } {
            bail!("{}: entry init failed", path.display());
        }
        let factory = unsafe { (e.get_factory.ok_or_else(|| anyhow!("no get_factory"))?)(CLAP_PLUGIN_FACTORY_ID.as_ptr()) }
            as *const clap_plugin_factory;
        if factory.is_null() { bail!("{}: no plugin factory", path.display()); }
        Ok(Bundle { path: path.to_owned(), entry, factory, _lib: lib })
    }

    pub fn path(&self) -> &Path { &self.path }

    pub fn descriptors(&self) -> Vec<Descriptor> {
        let f = unsafe { &*self.factory };
        let n = unsafe { f.get_plugin_count.map_or(0, |c| c(self.factory)) };
        (0..n).filter_map(|i| {
            let d = unsafe { f.get_plugin_descriptor?(self.factory, i) };
            (!d.is_null()).then(|| {
                let d = unsafe { &*d };
                Descriptor { id: cstr(d.id), name: cstr(d.name), version: cstr(d.version) }
            })
        }).collect()
    }

    /// Make and `init` an instance of `id` (the first plugin if `None`).
    pub fn instantiate(self: &Arc<Self>, id: Option<&str>) -> Result<Instance> {
        let id = match id {
            Some(i) => i.to_owned(),
            None => self.descriptors().first().ok_or_else(|| anyhow!("bundle offers no plugins"))?.id.clone(),
        };
        let ctx = HostCtx::new();
        let cid = CString::new(id.clone())?;
        let f = unsafe { &*self.factory };
        let plugin = unsafe { (f.create_plugin.ok_or_else(|| anyhow!("no create_plugin"))?)(self.factory, &ctx.host, cid.as_ptr()) };
        if plugin.is_null() { bail!("create_plugin({id}) failed"); }
        if !unsafe { ((*plugin).init.ok_or_else(|| anyhow!("no init"))?)(plugin) } {
            unsafe { (*plugin).destroy.map(|d| d(plugin)) };
            bail!("{id}: init failed");
        }
        let handle = Arc::new(Handle { plugin, _ctx: ctx, _bundle: Arc::clone(self) });
        let mut inst = Instance { h: handle, active: false, params: Vec::new() };
        inst.params = inst.scan_params();
        Ok(inst)
    }
}

impl Drop for Bundle {
    fn drop(&mut self) {
        unsafe { (*self.entry).deinit.map(|d| d()) };
    }
}

// ── the host side the plugin sees ────────────────────────────────────────

struct HostCtx {
    host: clap_host,
    main: ThreadId,
    callback: AtomicBool,
}

static THREAD_CHECK: clap_host_thread_check = clap_host_thread_check {
    is_main_thread: Some(host_is_main),
    is_audio_thread: Some(host_is_audio),
};

unsafe fn ctx_of<'a>(host: *const clap_host) -> &'a HostCtx { &*((*host).host_data as *const HostCtx) }
unsafe extern "C" fn host_is_main(h: *const clap_host) -> bool { ctx_of(h).main == std::thread::current().id() }
unsafe extern "C" fn host_is_audio(h: *const clap_host) -> bool { ctx_of(h).main != std::thread::current().id() }
unsafe extern "C" fn host_get_extension(_: *const clap_host, id: *const c_char) -> *const c_void {
    if CStr::from_ptr(id) == CLAP_EXT_THREAD_CHECK { &THREAD_CHECK as *const _ as *const c_void } else { ptr::null() }
}
unsafe extern "C" fn host_request_restart(_: *const clap_host) { log::debug!("clap: plugin asked for a restart (ignored)"); }
unsafe extern "C" fn host_request_process(_: *const clap_host) {}
unsafe extern "C" fn host_request_callback(h: *const clap_host) { ctx_of(h).callback.store(true, Ordering::Release); }

impl HostCtx {
    fn new() -> Box<HostCtx> {
        static NAME: &CStr = c"Overdeck";
        static VENDOR: &CStr = c"Audiodestrukt";
        static URL: &CStr = c"https://audiodestrukt.com";
        static VERSION: &CStr = c"0.1.0";
        let mut b = Box::new(HostCtx {
            host: clap_host {
                clap_version: CLAP_VERSION,
                host_data: ptr::null_mut(),
                name: NAME.as_ptr(), vendor: VENDOR.as_ptr(), url: URL.as_ptr(), version: VERSION.as_ptr(),
                get_extension: Some(host_get_extension),
                request_restart: Some(host_request_restart),
                request_process: Some(host_request_process),
                request_callback: Some(host_request_callback),
            },
            main: std::thread::current().id(),
            callback: AtomicBool::new(false),
        });
        b.host.host_data = &*b as *const HostCtx as *mut c_void;
        b
    }
}

/// The plugin pointer, kept alive (with its host context and bundle) until
/// both halves let go.
struct Handle {
    plugin: *const clap_plugin,
    _ctx: Box<HostCtx>,
    _bundle: Arc<Bundle>,
}
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    fn ext<T>(&self, id: &CStr) -> Option<&T> {
        let p = unsafe { (*self.plugin).get_extension?(self.plugin, id.as_ptr()) } as *const T;
        (!p.is_null()).then(|| unsafe { &*p })
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (*self.plugin).destroy.map(|d| d(self.plugin)) };
    }
}

// ── the main-thread half ─────────────────────────────────────────────────

/// A parameter the plugin offers.
#[derive(Clone, Debug)]
pub struct Param {
    pub id: u32,
    pub name: String,
    pub module: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

pub struct Instance {
    h: Arc<Handle>,
    active: bool,
    params: Vec<Param>,
}

impl Instance {
    fn scan_params(&self) -> Vec<Param> {
        let Some(p) = self.h.ext::<clap_plugin_params>(CLAP_EXT_PARAMS) else { return Vec::new() };
        let n = unsafe { p.count.map_or(0, |c| c(self.h.plugin)) };
        (0..n).filter_map(|i| {
            let mut info: clap_param_info = unsafe { std::mem::zeroed() };
            unsafe { p.get_info?(self.h.plugin, i, &mut info) }.then(|| Param {
                id: info.id,
                name: cstr(info.name.as_ptr()),
                module: cstr(info.module.as_ptr()),
                min: info.min_value, max: info.max_value, default: info.default_value,
            })
        }).collect()
    }

    pub fn params(&self) -> &[Param] { &self.params }

    /// The plugin's name, from its descriptor.
    pub fn name(&self) -> String {
        unsafe {
            let d = (*self.h.plugin).desc;
            if d.is_null() { String::new() } else { cstr((*d).name) }
        }
    }

    /// A parameter by its display name (case-insensitive).
    pub fn param(&self, name: &str) -> Option<&Param> {
        self.params.iter().find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// The plugin's value for a parameter written as text (its own parsing:
    /// "6" for a Pitch of +6 %).  Main thread.
    pub fn text_to_value(&self, id: u32, text: &str) -> Option<f64> {
        let p = self.h.ext::<clap_plugin_params>(CLAP_EXT_PARAMS)?;
        let t = CString::new(text).ok()?;
        let mut v = 0.0;
        unsafe { p.text_to_value?(self.h.plugin, id, t.as_ptr(), &mut v) }.then_some(v)
    }

    /// A parameter's current CLAP value.  Main thread.
    pub fn get_value(&self, id: u32) -> Option<f64> {
        let p = self.h.ext::<clap_plugin_params>(CLAP_EXT_PARAMS)?;
        let mut v = 0.0;
        unsafe { p.get_value?(self.h.plugin, id, &mut v) }.then_some(v)
    }

    /// The plugin's text for a parameter value ("-6.0 dB", "kill").  Main thread.
    pub fn value_to_text(&self, id: u32, value: f64) -> Option<String> {
        let p = self.h.ext::<clap_plugin_params>(CLAP_EXT_PARAMS)?;
        let mut buf = [0 as c_char; 64];
        unsafe { p.value_to_text?(self.h.plugin, id, value, buf.as_mut_ptr(), buf.len() as u32) }.then(|| cstr(buf.as_ptr()))
    }

    /// How many audio input ports the plugin has (0 if it doesn't say).
    /// A host must hand a plugin exactly this many inputs: some plugins
    /// (nih-plug's, for one) read their aux ports without checking the count.
    pub fn input_ports(&self) -> usize {
        let Some(a) = self.h.ext::<clap_plugin_audio_ports>(CLAP_EXT_AUDIO_PORTS) else { return 0 };
        unsafe { a.count.map_or(0, |c| c(self.h.plugin, true)) as usize }
    }

    /// How many audio output ports the plugin has (at least 1).  The host
    /// passes exactly this many, for the same reason as the inputs.
    pub fn output_ports(&self) -> usize {
        let Some(a) = self.h.ext::<clap_plugin_audio_ports>(CLAP_EXT_AUDIO_PORTS) else { return 1 };
        (unsafe { a.count.map_or(1, |c| c(self.h.plugin, false)) } as usize).max(1)
    }

    pub fn save_state(&self) -> Result<Vec<u8>> {
        let s = self.h.ext::<clap_plugin_state>(CLAP_EXT_STATE).ok_or_else(|| anyhow!("no clap.state"))?;
        let mut out: Vec<u8> = Vec::new();
        unsafe extern "C" fn write(st: *const clap_ostream, buf: *const c_void, n: u64) -> i64 {
            let v = &mut *((*st).ctx as *mut Vec<u8>);
            v.extend_from_slice(std::slice::from_raw_parts(buf as *const u8, n as usize));
            n as i64
        }
        let os = clap_ostream { ctx: &mut out as *mut Vec<u8> as *mut c_void, write: Some(write) };
        if !unsafe { (s.save.ok_or_else(|| anyhow!("no save"))?)(self.h.plugin, &os) } { bail!("state save failed"); }
        Ok(out)
    }

    pub fn load_state(&self, bytes: &[u8]) -> Result<()> {
        let s = self.h.ext::<clap_plugin_state>(CLAP_EXT_STATE).ok_or_else(|| anyhow!("no clap.state"))?;
        struct Cur<'a> { b: &'a [u8], at: usize }
        let mut cur = Cur { b: bytes, at: 0 };
        unsafe extern "C" fn read(st: *const clap_istream, buf: *mut c_void, n: u64) -> i64 {
            let c = &mut *((*st).ctx as *mut Cur);
            let k = (n as usize).min(c.b.len() - c.at);
            ptr::copy_nonoverlapping(c.b[c.at..].as_ptr(), buf as *mut u8, k);
            c.at += k;
            k as i64
        }
        let is = clap_istream { ctx: &mut cur as *mut Cur as *mut c_void, read: Some(read) };
        if !unsafe { (s.load.ok_or_else(|| anyhow!("no load"))?)(self.h.plugin, &is) } { bail!("state load failed"); }
        Ok(())
    }

    pub fn activate(&mut self, sample_rate: f64, min_frames: u32, max_frames: u32) -> Result<()> {
        if self.active { return Ok(()); }
        if !unsafe { ((*self.h.plugin).activate.ok_or_else(|| anyhow!("no activate"))?)(self.h.plugin, sample_rate, min_frames, max_frames) } {
            bail!("activate failed");
        }
        self.active = true;
        Ok(())
    }

    /// Run the plugin's main-thread callback if it asked for one.  Call often
    /// (every few ms) from the main thread.
    pub fn idle(&self) {
        if self.h._ctx.callback.swap(false, Ordering::AcqRel) {
            unsafe { (*self.h.plugin).on_main_thread.map(|f| f(self.h.plugin)) };
        }
    }

    /// The audio-thread half.  Only one at a time.
    pub fn processor(&self) -> Processor {
        let out_ports = self.output_ports().min(MAX_OUTPUTS);
        if self.output_ports() > MAX_OUTPUTS { log::warn!("clap: {} output ports; the host takes the first {MAX_OUTPUTS}", self.output_ports()); }
        Processor { h: Arc::clone(&self.h), started: false, steady: 0, events: Vec::new(), outs: Default::default(), out_ports, transport: None }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        if Arc::strong_count(&self.h) > 1 {
            log::warn!("clap: instance dropped while its processor lives; leaking it");
            std::mem::forget(Arc::clone(&self.h));
            return;
        }
        if self.active {
            unsafe { (*self.h.plugin).deactivate.map(|d| d(self.h.plugin)) };
        }
    }
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn the_transport_says_where_the_bar_is() {
        let t = Transport { tempo: 124.0, beat: 9.5, beats_per_bar: 4, playing: true }.to_clap();
        assert_eq!(t.bar_number, 2);
        assert_eq!(t.bar_start, 8 * CLAP_BEATTIME_FACTOR);
        assert_eq!(t.song_pos_beats, 19 * CLAP_BEATTIME_FACTOR / 2);
        assert!(t.flags & CLAP_TRANSPORT_IS_PLAYING != 0);
        let before = Transport { tempo: 120.0, beat: -0.5, beats_per_bar: 4, playing: false }.to_clap();
        assert_eq!(before.bar_number, -1);
        assert_eq!(before.flags & CLAP_TRANSPORT_IS_PLAYING, 0);
    }
}

// ── the audio-thread half ────────────────────────────────────────────────

/// The most stereo input ports a plugin gets.
pub const MAX_INPUTS: usize = 4;
/// The most stereo output ports the host reads (the main one, then aux:
/// the mixer's Phones).
pub const MAX_OUTPUTS: usize = 2;

/// A parameter change for the next block, at a frame within it.
#[derive(Clone, Copy, Debug)]
pub struct ParamEvent {
    pub frame: u32,
    pub id: u32,
    pub value: f64,
}

/// The host's clock at the first frame of a block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    pub tempo: f64,
    /// Beats since the timeline's start (quarter notes); may be negative.
    pub beat: f64,
    /// Beats in a bar (the time signature's numerator, over 4).
    pub beats_per_bar: u16,
    pub playing: bool,
}

impl Transport {
    fn to_clap(self) -> clap_event_transport {
        let bpb = f64::from(self.beats_per_bar.max(1));
        let bar = (self.beat / bpb).floor();
        let bt = |b: f64| (b * CLAP_BEATTIME_FACTOR as f64).round() as i64;
        clap_event_transport {
            header: clap_event_header { size: std::mem::size_of::<clap_event_transport>() as u32, time: 0, space_id: CLAP_CORE_EVENT_SPACE_ID, type_: CLAP_EVENT_TRANSPORT, flags: 0 },
            flags: CLAP_TRANSPORT_HAS_TEMPO | CLAP_TRANSPORT_HAS_BEATS_TIMELINE | CLAP_TRANSPORT_HAS_TIME_SIGNATURE | if self.playing { CLAP_TRANSPORT_IS_PLAYING } else { 0 },
            song_pos_beats: bt(self.beat),
            song_pos_seconds: 0,
            tempo: self.tempo,
            tempo_inc: 0.0,
            loop_start_beats: 0, loop_end_beats: 0, loop_start_seconds: 0, loop_end_seconds: 0,
            bar_start: bt(bar * bpb),
            bar_number: bar as i32,
            tsig_num: self.beats_per_bar.max(1),
            tsig_denom: 4,
        }
    }
}

pub struct Processor {
    h: Arc<Handle>,
    started: bool,
    steady: i64,
    events: Vec<clap_event_param_value>,
    /// Each output port's left and right.
    outs: [[Vec<f32>; 2]; MAX_OUTPUTS],
    out_ports: usize,
    transport: Option<clap_event_transport>,
}

unsafe impl Send for Processor {}

unsafe extern "C" fn ev_size(l: *const clap_input_events) -> u32 { (*((*l).ctx as *const Vec<clap_event_param_value>)).len() as u32 }
unsafe extern "C" fn ev_get(l: *const clap_input_events, i: u32) -> *const clap_event_header {
    let v = &*((*l).ctx as *const Vec<clap_event_param_value>);
    v.get(i as usize).map_or(ptr::null(), |e| &e.header as *const clap_event_header)
}
unsafe extern "C" fn ev_push(_: *const clap_output_events, _: *const clap_event_header) -> bool { true }

impl Processor {
    /// The host's clock for the next blocks (None: the plugin gets no transport).
    pub fn set_transport(&mut self, t: Option<Transport>) { self.transport = t.map(Transport::to_clap); }

    /// Process one block into `left` / `right` (same length), with `events`
    /// (sorted by frame).  Starts processing on the first call.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], events: &[ParamEvent]) -> Result<()> {
        self.process_with_inputs(&[], left, right, events)
    }

    /// The same, with stereo audio inputs (one per input port, in the
    /// plugin's port order: main first, then aux).
    pub fn process_with_inputs(&mut self, inputs: &[[&[f32]; 2]], left: &mut [f32], right: &mut [f32], events: &[ParamEvent]) -> Result<()> {
        let frames = left.len().min(right.len());
        if !self.started {
            if !unsafe { ((*self.h.plugin).start_processing.ok_or_else(|| anyhow!("no start_processing"))?)(self.h.plugin) } {
                bail!("start_processing failed");
            }
            self.started = true;
        }
        self.events.clear();
        for e in events {
            self.events.push(clap_event_param_value {
                header: clap_event_header {
                    size: std::mem::size_of::<clap_event_param_value>() as u32,
                    time: e.frame.min(frames.saturating_sub(1) as u32),
                    space_id: CLAP_CORE_EVENT_SPACE_ID,
                    type_: CLAP_EVENT_PARAM_VALUE,
                    flags: CLAP_EVENT_IS_LIVE,
                },
                param_id: e.id,
                cookie: ptr::null_mut(),
                note_id: -1, port_index: -1, channel: -1, key: -1,
                value: e.value,
            });
        }
        for o in self.outs.iter_mut().flatten() { o.resize(frames, 0.0); }
        let mut chans = [[ptr::null_mut::<f32>(); 2]; MAX_OUTPUTS];
        for (c, [l, r]) in chans.iter_mut().zip(self.outs.iter_mut()) { *c = [l.as_mut_ptr(), r.as_mut_ptr()]; }
        let empty_out = clap_audio_buffer { data32: ptr::null_mut(), data64: ptr::null_mut(), channel_count: 0, latency: 0, constant_mask: 0 };
        let mut out = [empty_out; MAX_OUTPUTS];
        for (b, c) in out.iter_mut().zip(chans.iter_mut()) {
            *b = clap_audio_buffer { data32: c.as_mut_ptr(), data64: ptr::null_mut(), channel_count: 2, latency: 0, constant_mask: 0 };
        }
        // CLAP wants mutable pointers even for inputs; it doesn't write them.
        // On the stack: nothing allocates per block.  Up to MAX_INPUTS ports.
        if inputs.len() > MAX_INPUTS { bail!("{} input ports; at most {MAX_INPUTS}", inputs.len()); }
        let mut in_ptrs = [[ptr::null_mut::<f32>(); 2]; MAX_INPUTS];
        for (p, [l, r]) in in_ptrs.iter_mut().zip(inputs) {
            if l.len() < frames || r.len() < frames { bail!("an input is shorter than the block"); }
            *p = [l.as_ptr() as *mut f32, r.as_ptr() as *mut f32];
        }
        let empty = clap_audio_buffer { data32: ptr::null_mut(), data64: ptr::null_mut(), channel_count: 0, latency: 0, constant_mask: 0 };
        let mut in_bufs = [empty; MAX_INPUTS];
        for (b, p) in in_bufs.iter_mut().zip(in_ptrs.iter_mut()).take(inputs.len()) {
            *b = clap_audio_buffer { data32: p.as_mut_ptr(), data64: ptr::null_mut(), channel_count: 2, latency: 0, constant_mask: 0 };
        }
        let in_bufs = &in_bufs[..inputs.len()];
        let ins = clap_input_events { ctx: &self.events as *const _ as *mut c_void, size: Some(ev_size), get: Some(ev_get) };
        let outs = clap_output_events { ctx: ptr::null_mut(), try_push: Some(ev_push) };
        let p = clap_process {
            steady_time: self.steady,
            frames_count: frames as u32,
            transport: self.transport.as_ref().map_or(ptr::null(), |t| t as *const clap_event_transport),
            audio_inputs: if in_bufs.is_empty() { ptr::null() } else { in_bufs.as_ptr() }, audio_outputs: out.as_mut_ptr(),
            audio_inputs_count: in_bufs.len() as u32, audio_outputs_count: self.out_ports as u32,
            in_events: &ins, out_events: &outs,
        };
        let st = unsafe { ((*self.h.plugin).process.ok_or_else(|| anyhow!("no process"))?)(self.h.plugin, &p) };
        self.steady += frames as i64;
        if st == CLAP_PROCESS_ERROR { bail!("process error"); }
        left[..frames].copy_from_slice(&self.outs[0][0]);
        right[..frames].copy_from_slice(&self.outs[0][1]);
        Ok(())
    }

    /// Output port `k`'s last block (left, right); port 0 is what `process`
    /// copied out.  None past the plugin's ports.
    pub fn output(&self, k: usize) -> Option<(&[f32], &[f32])> {
        (k < self.out_ports).then(|| (&self.outs[k][0][..], &self.outs[k][1][..]))
    }
}

impl Drop for Processor {
    fn drop(&mut self) {
        if self.started { unsafe { (*self.h.plugin).stop_processing.map(|s| s(self.h.plugin)) }; }
    }
}

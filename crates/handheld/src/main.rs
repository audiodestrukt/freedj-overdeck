//! overdeck-handheld <socket> [--screens template]: Overdeck's screen on a handheld.
//!
//! A handheld (R36S, RK3326, EmuELEC / ArkOS) has no desktop for
//! `overdeck-panel`'s window, so this draws with SDL straight to the display
//! (KMSDRM), 640×480, and takes the pad. It speaks the same panel protocol
//! (`crates/overdeck/src/panel.rs`) and keeps no state of its own.
//!
//! Pad:
//!   ◄ ►            pick a channel (A, B, … then MASTER)
//!   L1 / R1        pick the control: Fader, High, Mid, Low, Filter, Trim
//!                  (on MASTER: Master, Crossfader, Phones, Cue Mix)
//!   ▲ ▼ / stick    move it
//!   stick ◄ ►      the crossfader (either stick; the tilt sets how fast)
//!   A              PLAY / pause the channel's deck
//!   B (held)       CUE
//!   X              back to its default
//!   Y              the next view: MIXER, WAVES (each deck's live waveform),
//!                  METERS (the decks left to right with their meters and
//!                  the master), and DECK (the deck's own screen) with
//!                  `--screens`
//! Only the channels whose deck is there show: a `[players]` deck appears
//! when its player comes onto Link and goes when it leaves.
//!   START+SELECT   quit (Overdeck stops)
//! A keyboard works too: arrows, Q / W, Space, C, R, D (view), Esc.
//!
//! With `--screens` (Overdeck's `display = true`), each deck draws its own
//! screen into shared memory (the display contract, `overdeck-display`) and
//! Y shows the picked deck's full width, with its strip under it.
//!
//! OVERDECK_VIEW=mixer|waves|meters|deck picks the first view (default:
//! DECK with `--screens`, else MIXER).
//!
//! OVERDECK_SHOT=file.bmp saves the screen OVERDECK_SHOT_AT seconds in
//! (default 3), then quits.

use sdl2::controller::{Axis, Button, GameController};
use sdl2::event::Event;
use sdl2::keyboard::Keycode;
use sdl2::pixels::Color;
use sdl2::rect::{Point, Rect};
use sdl2::render::Canvas;
use sdl2::video::Window;
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const W: u32 = 640;
const H: u32 = 480;

#[derive(Deserialize, Clone)]
struct Param {
    id: u32, name: String, value: f64, text: String, default: f64,
    #[serde(default)] min: f64,
    #[serde(default = "one")] max: f64,
}
fn one() -> f64 { 1.0 }

#[derive(Deserialize, Clone, Default)]
struct DeckView {
    #[serde(default)] title: String,
    #[serde(default)] plugin: String,
    #[serde(default)] params: Vec<(String, String)>,
    #[serde(default)] playing: bool,
    #[serde(default)] pitch: String,
    #[serde(default)] elapsed: f64,
    /// Waveform columns since the last message (10 ms each: low, mid, high).
    #[serde(default)] cols: Vec<[f32; 3]>,
    /// False: a `[players]` deck whose player isn't on Link; hidden.
    #[serde(default = "yes")] present: bool,
}
fn yes() -> bool { true }

#[derive(Deserialize, Clone, Default)]
struct Clock { bpm: f64, beat: f64, bar: u16, playing: bool, peers: Option<u64> }

#[derive(Default)]
struct State {
    params: Vec<Param>,
    decks: Vec<DeckView>,
    clock: Option<Clock>,
    /// Per channel, then the master's L and R: peaks, falling slowly.
    chans: Vec<f32>,
    master: [f32; 2],
    /// Per deck, its waveform columns, newest last (WAVE_COLS at most).
    waves: Vec<VecDeque<[f32; 3]>>,
    connected: bool,
    ended: bool,
}

#[derive(Deserialize)]
struct Msg {
    kind: String,
    params: Option<Vec<Param>>,
    values: Option<Vec<(u32, f64, String)>>,
    decks: Option<Vec<DeckView>>,
    chans: Option<Vec<f32>>,
    master: Option<[f32; 2]>,
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

fn read(stream: UnixStream, state: Arc<Mutex<State>>) {
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        let Ok(m) = serde_json::from_str::<Msg>(&line) else { continue };
        let mut s = state.lock().unwrap();
        s.connected = true;
        match m.kind.as_str() {
            "params" => if let Some(p) = m.params { s.params = p },
            "values" => for (id, v, t) in m.values.unwrap_or_default() {
                if let Some(p) = s.params.iter_mut().find(|p| p.id == id) { p.value = v; p.text = t; }
            },
            "decks" => if let Some(mut d) = m.decks {
                if s.waves.len() != d.len() { s.waves.resize_with(d.len(), VecDeque::new); }
                for (w, v) in s.waves.iter_mut().zip(d.iter_mut()) {
                    w.extend(v.cols.drain(..));
                    while w.len() > WAVE_COLS { w.pop_front(); }
                }
                s.decks = d;
            },
            "meters" => {
                let fall = |o: f32, n: f32| n.max(o * 0.85);
                let c = m.chans.unwrap_or_default();
                if s.chans.len() != c.len() { s.chans = vec![0.0; c.len()]; }
                for (o, n) in s.chans.iter_mut().zip(c) { *o = fall(*o, n); }
                if let Some([l, r]) = m.master { s.master = [fall(s.master[0], l), fall(s.master[1], r)]; }
            }
            "clock" => if let Ok(c) = serde_json::from_value(serde_json::Value::Object(m.rest)) { s.clock = Some(c) },
            _ => {}
        }
    }
    state.lock().unwrap().ended = true;
}

/// How many waveform columns a deck keeps: one a pixel, 6.4 s across the screen.
const WAVE_COLS: usize = W as usize;

// ── Drawing ──────────────────────────────────────────────────────────────────

const BG: Color = Color::RGB(14, 15, 18);
const PANEL: Color = Color::RGB(28, 30, 36);
const LINE: Color = Color::RGB(58, 62, 72);
const TEXT: Color = Color::RGB(220, 222, 228);
const DIM: Color = Color::RGB(130, 134, 146);
const AMBER: Color = Color::RGB(255, 170, 40);
const GREEN: Color = Color::RGB(70, 210, 110);
const RED: Color = Color::RGB(240, 70, 60);
const CYAN: Color = Color::RGB(70, 190, 240);

/// Text in the 8×8 font at `scale`, clipped to `max` characters.
fn text(c: &mut Canvas<Window>, x: i32, y: i32, scale: i32, col: Color, s: &str, max: usize) {
    use font8x8::UnicodeFonts;
    c.set_draw_color(col);
    let mut rects = Vec::new();
    for (i, ch) in s.chars().take(max).enumerate() {
        let g = font8x8::BASIC_FONTS.get(ch).or_else(|| font8x8::BLOCK_FONTS.get(ch)).unwrap_or([0; 8]);
        for (row, bits) in g.iter().enumerate() {
            for b in 0..8 {
                if bits & (1 << b) != 0 {
                    rects.push(Rect::new(x + (i as i32 * 8 + b) * scale, y + row as i32 * scale, scale as u32, scale as u32));
                }
            }
        }
    }
    let _ = c.fill_rects(&rects);
}

fn fill(c: &mut Canvas<Window>, col: Color, r: Rect) { c.set_draw_color(col); let _ = c.fill_rect(r); }
fn frame(c: &mut Canvas<Window>, col: Color, r: Rect) { c.set_draw_color(col); let _ = c.draw_rect(r); }

/// A peak as a meter's height share: −48 dB at the bottom, 0 dB at the top.
fn meter_share(p: f32) -> f32 { if p <= 0.0 { 0.0 } else { ((20.0 * p.log10() + 48.0) / 48.0).clamp(0.0, 1.0) } }

/// A vertical meter: green, amber from −6 dB, red from −1 dB.
fn meter(c: &mut Canvas<Window>, r: Rect, p: f32) {
    fill(c, PANEL, r);
    let h = (meter_share(p) * r.height() as f32) as i32;
    let (amber, red) = (meter_share(0.501), meter_share(0.891));
    for y in 0..h {
        let share = y as f32 / r.height() as f32;
        let col = if share >= red { RED } else if share >= amber { AMBER } else { GREEN };
        c.set_draw_color(col);
        let yy = r.bottom() - 1 - y;
        let _ = c.draw_line(Point::new(r.left(), yy), Point::new(r.right() - 1, yy));
    }
}

/// A vertical bar for a parameter's value.
/// The crossfader across `r`: A at the left, B at the right, its knob where it sits.
fn xfader(c: &mut Canvas<Window>, r: Rect, share: f64, moving: bool) {
    let track = Rect::new(r.x() + 20, r.y() + r.height() as i32 / 2 - 2, r.width().saturating_sub(40), 4);
    fill(c, LINE, track);
    fill(c, LINE, Rect::new(track.x() + track.width() as i32 / 2 - 1, r.y() + 2, 2, r.height().saturating_sub(4)));
    text(c, r.x() + 4, r.y() + r.height() as i32 / 2 - 4, 1, DIM, "A", 1);
    text(c, r.right() - 12, r.y() + r.height() as i32 / 2 - 4, 1, DIM, "B", 1);
    let kx = track.x() + (share.clamp(0.0, 1.0) * track.width() as f64) as i32;
    fill(c, if moving { AMBER } else { TEXT }, Rect::new(kx - 6, r.y(), 12, r.height()));
}

/// How fast a stick tilted `x` (-1..1) moves the crossfader, in its whole
/// range per second: nothing in the middle (a stick at rest isn't quite
/// 0), slowly a little way out for a blend, a third of a second across at
/// full tilt for a cut.  A stick springs back to the middle, so it moves
/// the crossfader rather than placing it: let go and it stays.
fn xfade_rate(x: f64) -> f64 {
    const DEAD: f64 = 0.2;
    if x.abs() <= DEAD { return 0.0; }
    let t = ((x.abs() - DEAD) / (1.0 - DEAD)).min(1.0);
    x.signum() * t * t * 3.0
}

fn vbar(c: &mut Canvas<Window>, r: Rect, share: f64, col: Color, selected: bool) {
    fill(c, PANEL, r);
    let h = (share.clamp(0.0, 1.0) * r.height() as f64) as u32;
    fill(c, col, Rect::new(r.x(), r.bottom() - h as i32, r.width(), h));
    frame(c, if selected { AMBER } else { LINE }, r);
    if selected { frame(c, AMBER, Rect::new(r.x() - 2, r.y() - 2, r.width() + 4, r.height() + 4)); }
}

// ── What the pad moves ───────────────────────────────────────────────────────

const STRIP: [&str; 6] = ["Fader", "High", "Mid", "Low", "Filter", "Trim"];
const MASTER: [&str; 4] = ["Master", "Crossfader", "Phones", "Cue Mix"];

/// Short names under the bars.
const LABELS: [(&str, &str); 10] = [("Fader", "FDR"), ("High", "HI"), ("Mid", "MID"), ("Low", "LOW"), ("Filter", "FLT"),
    ("Trim", "TRM"), ("Master", "MST"), ("Crossfader", "XF"), ("Phones", "PHN"), ("Cue Mix", "CUE")];

/// What the cursor is on: a channel (by its deck's index) or the master.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sel { Deck(usize), Master }

/// What the screen shows; Y steps through them.
#[derive(Clone, Copy, PartialEq, Debug)]
enum View { Mixer, Waves, Meters, Deck }

impl View {
    fn parse(s: &str) -> Option<View> {
        Some(match s { "mixer" => View::Mixer, "waves" => View::Waves, "meters" => View::Meters, "deck" => View::Deck, _ => return None })
    }
    /// The view after this one (DECK only when the decks draw their screens).
    fn next(self, decks: bool) -> View {
        match self { View::Mixer => View::Waves, View::Waves => View::Meters, View::Meters if decks => View::Deck, _ => View::Mixer }
    }
}

struct Ui { sel: Sel, row: usize, quit: bool, view: View }

/// A channel's letter: its deck's place on the mixer (A, B, …).
fn letter(k: usize) -> char { (b'A' + k as u8) as char }

impl Ui {
    /// The mixer's channels (as many as it has faders, at most the decks).
    fn channels(s: &State) -> usize {
        (0..4).take_while(|k| s.params.iter().any(|p| p.name == format!("{} Fader", letter(*k)))).count()
            .min(s.decks.len().max(1))
    }
    /// The channels on screen: those whose deck is there.
    fn visible(s: &State) -> Vec<usize> {
        (0..Self::channels(s)).filter(|&k| s.decks.get(k).is_none_or(|d| d.present)).collect()
    }
    /// Keep the cursor on something on screen: a channel that went away
    /// hands it to the first one there (or the master).
    fn settle(&mut self, vis: &[usize]) {
        if let Sel::Deck(k) = self.sel { if !vis.contains(&k) { self.sel = vis.first().map_or(Sel::Master, |&k| Sel::Deck(k)); self.row = 0; } }
    }
    /// ◄ / ►: the channel before / after, the master last.
    fn step(&mut self, vis: &[usize], by: isize) {
        let mut order: Vec<Sel> = vis.iter().map(|&k| Sel::Deck(k)).collect();
        order.push(Sel::Master);
        let at = order.iter().position(|s| *s == self.sel).unwrap_or(0) as isize;
        self.sel = order[(at + by).rem_euclid(order.len() as isize) as usize];
        self.row = 0;
    }
    /// The deck under the cursor (None on the master).
    fn deck(&self) -> Option<usize> { match self.sel { Sel::Deck(k) => Some(k), Sel::Master => None } }
    /// The parameter name under the cursor.
    fn target(&self) -> String {
        match self.sel {
            Sel::Deck(k) => format!("{} {}", letter(k), STRIP[self.row % STRIP.len()]),
            Sel::Master => MASTER[self.row % MASTER.len()].to_string(),
        }
    }
    fn rows(&self) -> usize { if self.deck().is_some() { STRIP.len() } else { MASTER.len() } }
}

fn send(out: &mut UnixStream, v: serde_json::Value) { let _ = writeln!(out, "{v}"); }

/// Move the parameter `name` by `by` of its range (or to its default).
fn nudge(s: &mut State, out: &mut UnixStream, name: &str, by: Option<f64>) {
    let Some(p) = s.params.iter_mut().find(|p| p.name == name) else { return };
    let v = match by { Some(d) => (p.value + d * (p.max - p.min)).clamp(p.min, p.max), None => p.default };
    p.value = v;   // shown at once; the host's next `values` confirms it
    send(out, serde_json::json!({"set": {"id": p.id, "value": v}}));
}

/// The decks' own screens (the display contract), opened once the host has
/// made them; the latest frame of each, as a texture.
struct DeckScreens {
    template: String,
    open: Vec<Option<overdeck_display::Screen>>,
    seen: Vec<u32>,
    buf: Vec<u8>,
}

impl DeckScreens {
    fn screen(&mut self, i: usize) -> Option<&overdeck_display::Screen> {
        if self.open.len() <= i { self.open.resize_with(i + 1, || None); self.seen.resize(i + 1, u32::MAX); }
        if self.open[i].is_none() {
            self.open[i] = overdeck_display::Screen::open(&overdeck_display::Screen::path_for(&self.template, i as u32 + 1)).ok();
            // Count from the start, so a deck that is never shown (a player
            // not on the network, the mixer view) stops drawing.
            if let Some(s) = &self.open[i] { s.watch(); }
        }
        self.open[i].as_ref()
    }

    /// Open every deck's screen there is (so each knows it is counted).
    fn open_all(&mut self, n: usize) { for i in 0..n { let _ = self.screen(i); } }

    /// Deck `i` is on screen: it should draw.
    fn watch(&mut self, i: usize) { if let Some(s) = self.screen(i) { s.watch(); } }

    /// Copy deck `i`'s frame into `tex` if it has a new one.  Whether the
    /// deck has drawn anything yet.
    fn update<'a>(&mut self, i: usize, tex: &mut Option<(usize, sdl2::render::Texture<'a>)>, tc: &'a sdl2::render::TextureCreator<sdl2::video::WindowContext>) -> bool {
        if self.screen(i).is_none() { return false; }
        let (open, seen, buf) = (&self.open, &mut self.seen, &mut self.buf);
        let Some(scr) = open[i].as_ref() else { return false };
        if !scr.attached() { return false; }
        let (w, h) = scr.size();
        let frame = scr.frame();
        let other = tex.as_ref().is_none_or(|(d, _)| *d != i);
        if (frame != seen[i] || other) && scr.read_frame(buf).is_some() {
            if other || tex.as_ref().is_some_and(|(_, t)| { let q = t.query(); (q.width, q.height) != (w, h) }) {
                *tex = tc.create_texture_streaming(sdl2::pixels::PixelFormatEnum::RGBA32, w, h).ok().map(|t| (i, t));
            }
            if let Some((_, t)) = tex { let _ = t.update(None, buf, w as usize * 4); }
            seen[i] = frame;
        }
        true
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: overdeck-handheld <socket> [--screens template]");
    let args: Vec<String> = std::env::args().collect();
    let template = args.iter().position(|a| a == "--screens").and_then(|i| args.get(i + 1)).cloned();
    let stream = UnixStream::connect(&path).unwrap_or_else(|e| panic!("connect {path}: {e}"));
    let mut out = stream.try_clone().expect("socket");
    let state = Arc::new(Mutex::new(State::default()));
    { let (s, st) = (stream, Arc::clone(&state)); std::thread::spawn(move || read(s, st)); }

    let sdl = sdl2::init().expect("SDL");
    let video = sdl.video().expect("SDL video");
    let pads = sdl.game_controller().ok();
    let sticks = sdl.joystick().ok();
    // The OS's controller database, so the handheld's own pad is known
    // (EmuELEC's play_joystick is in it; SDL doesn't read it by itself).
    if let Some(g) = &pads {
        let files = std::env::var("SDL_GAMECONTROLLERCONFIG_FILE").ok().into_iter().chain([
            "/storage/.config/SDL-GameControllerDB/gamecontrollerdb.txt".to_string(),
            "/usr/config/SDL-GameControllerDB/gamecontrollerdb.txt".to_string(),
            "/opt/inttools/gamecontrollerdb.txt".to_string(),
        ]);
        for f in files {
            if let Ok(n) = g.load_mappings(&f) { eprintln!("handheld: {n} pad mappings from {f}"); break; }
        }
    }
    let mut raw: Vec<sdl2::joystick::Joystick> = Vec::new();
    let mut wb = video.window("Overdeck", W, H);
    if std::env::var_os("OVERDECK_FULLSCREEN").is_some() { wb.fullscreen_desktop(); }
    let window = wb.build().expect("window");
    let mut c = window.into_canvas().accelerated().present_vsync().build()
        .or_else(|_| video.window("Overdeck", W, H).build().expect("window").into_canvas().software().build())
        .expect("renderer");
    let _ = c.set_logical_size(W, H);
    sdl.mouse().show_cursor(false);
    let mut events = sdl.event_pump().expect("events");
    let tc = c.texture_creator();
    let mut screens = template.map(|template| DeckScreens { template, open: Vec::new(), seen: Vec::new(), buf: Vec::new() });
    let mut deck_tex: Option<(usize, sdl2::render::Texture)> = None;
    let mut open: HashMap<u32, GameController> = HashMap::new();

    let shot = std::env::var("OVERDECK_SHOT").ok();
    let shot_at = std::env::var("OVERDECK_SHOT_AT").ok().and_then(|s| s.parse().ok()).unwrap_or(3.0);
    let t0 = Instant::now();
    let first = std::env::var("OVERDECK_VIEW").ok().and_then(|v| View::parse(&v))
        .filter(|v| *v != View::Deck || screens.is_some())
        .unwrap_or(if screens.is_some() { View::Deck } else { View::Mixer });
    let mut ui = Ui { sel: Sel::Deck(0), row: 0, quit: false, view: first };
    let (mut held_y, mut next_repeat) = (0i32, Instant::now());
    let (mut start, mut select) = (false, false);
    let (mut last_frame, mut fading) = (Instant::now(), Instant::now() - Duration::from_secs(1));

    while !ui.quit {
        let mut s = state.lock().unwrap();
        if s.ended { break; }
        let vis = Ui::visible(&s);
        ui.settle(&vis);
        if let Some(d) = screens.as_mut() { d.open_all(s.decks.len()); }
        for e in events.poll_iter() {
            // One vocabulary for the pad and the keyboard.
            enum K { L, R, Up, Down, PrevRow, NextRow, Play, Cue(bool), Reset, View, Start(bool), Select(bool), Quit }
            let k = match e {
                Event::Quit { .. } => Some(K::Quit),
                Event::ControllerDeviceAdded { which, .. } => {
                    if let Some(p) = pads.as_ref().and_then(|g| g.open(which).ok()) {
                        eprintln!("handheld: pad {} ({})", p.name(), p.mapping());
                        open.insert(p.instance_id(), p);
                    }
                    None
                }
                // A joystick SDL has no mapping for: say so, so the log shows what to map.
                Event::JoyDeviceAdded { which, .. } => {
                    let known = pads.as_ref().is_some_and(|g| g.is_game_controller(which));
                    if !known {
                        if let Some(j) = sticks.as_ref().and_then(|s| s.open(which).ok()) {
                            eprintln!("handheld: joystick {} (GUID {}) has no pad mapping", j.name(), j.guid());
                            raw.push(j);
                        }
                    }
                    None
                }
                Event::JoyButtonDown { button_idx, .. } if !raw.is_empty() => { eprintln!("handheld: unmapped button {button_idx}"); None }
                Event::ControllerButtonDown { button, .. } => match { eprintln!("handheld: {button:?}"); button } {
                    Button::DPadLeft => Some(K::L), Button::DPadRight => Some(K::R),
                    Button::DPadUp => Some(K::Up), Button::DPadDown => Some(K::Down),
                    Button::LeftShoulder => Some(K::PrevRow), Button::RightShoulder => Some(K::NextRow),
                    Button::A => Some(K::Play), Button::B => Some(K::Cue(true)), Button::X => Some(K::Reset),
                    Button::Y => Some(K::View),
                    Button::Start => Some(K::Start(true)), Button::Back => Some(K::Select(true)),
                    _ => None,
                },
                Event::ControllerButtonUp { button, .. } => match button {
                    Button::DPadUp | Button::DPadDown => { held_y = 0; None }
                    Button::B => Some(K::Cue(false)),
                    Button::Start => Some(K::Start(false)), Button::Back => Some(K::Select(false)),
                    _ => None,
                },
                Event::KeyDown { keycode: Some(kc), repeat: false, .. } => match kc {
                    Keycode::Left => Some(K::L), Keycode::Right => Some(K::R),
                    Keycode::Up => Some(K::Up), Keycode::Down => Some(K::Down),
                    Keycode::Q => Some(K::PrevRow), Keycode::W => Some(K::NextRow),
                    Keycode::Space => Some(K::Play), Keycode::C => Some(K::Cue(true)), Keycode::R => Some(K::Reset),
                    Keycode::D => Some(K::View),
                    Keycode::Escape => Some(K::Quit),
                    _ => None,
                },
                Event::KeyUp { keycode: Some(kc), .. } => match kc {
                    Keycode::Up | Keycode::Down => { held_y = 0; None }
                    Keycode::C => Some(K::Cue(false)),
                    _ => None,
                },
                _ => None,
            };
            let target = ui.target();
            match k {
                Some(K::L) => ui.step(&vis, -1),
                Some(K::R) => ui.step(&vis, 1),
                Some(K::PrevRow) => { let r = ui.rows(); ui.row = (ui.row + r - 1) % r; }
                Some(K::NextRow) => { let r = ui.rows(); ui.row = (ui.row + 1) % r; }
                Some(K::Up) => { held_y = 1; nudge(&mut s, &mut out, &target, Some(0.02)); next_repeat = Instant::now() + Duration::from_millis(300); }
                Some(K::Down) => { held_y = -1; nudge(&mut s, &mut out, &target, Some(-0.02)); next_repeat = Instant::now() + Duration::from_millis(300); }
                Some(K::Reset) => nudge(&mut s, &mut out, &target, None),
                Some(K::View) => ui.view = ui.view.next(screens.is_some()),
                Some(K::Play) => if let Some(d) = ui.deck() {
                    let playing = s.decks.get(d).is_some_and(|v| v.playing);
                    send(&mut out, serde_json::json!({"deck": {"deck": d, "play": !playing}}));
                },
                Some(K::Cue(on)) => if let Some(d) = ui.deck() { send(&mut out, serde_json::json!({"deck": {"deck": d, "cue": on}})) },
                Some(K::Start(on)) => start = on,
                Some(K::Select(on)) => select = on,
                Some(K::Quit) => ui.quit = true,
                _ => {}
            }
            if start && select { ui.quit = true; }
        }
        // Held ▲▼ repeats; the left stick moves smoothly.
        let target = ui.target();
        if held_y != 0 && Instant::now() >= next_repeat {
            nudge(&mut s, &mut out, &target, Some(0.02 * held_y as f64));
            next_repeat = Instant::now() + Duration::from_millis(50);
        }
        if let Some(p) = open.values().next() {
            let y = -(p.axis(Axis::LeftY) as f64) / 32768.0;
            if y.abs() > 0.25 { nudge(&mut s, &mut out, &target, Some(y * 0.015)); }
        }
        // Either stick, left / right: the crossfader.
        let dt = last_frame.elapsed().as_secs_f64().min(0.1);
        last_frame = Instant::now();
        let x = open.values().flat_map(|p| [p.axis(Axis::LeftX), p.axis(Axis::RightX)])
            .map(|v| v as f64 / 32768.0).fold(0.0f64, |a, v| if v.abs() > a.abs() { v } else { a });
        let rate = xfade_rate(x);
        if rate != 0.0 { nudge(&mut s, &mut out, "Crossfader", Some(rate * dt)); fading = Instant::now(); }
        let moving = fading.elapsed() < Duration::from_millis(400);

        // The deck's own screen: the picked deck's (the first on screen's on MASTER).
        let shown = ui.deck().or_else(|| vis.first().copied());
        let deck_view = ui.view == View::Deck;
        if deck_view { if let (Some(d), Some(i)) = (screens.as_mut(), shown) { d.watch(i); } }
        let drawn = deck_view && shown.is_some_and(|i| screens.as_mut().is_some_and(|d| d.update(i, &mut deck_tex, &tc)));
        match ui.view {
            View::Deck => draw_deck_view(&mut c, &s, &ui, shown, if drawn { deck_tex.as_ref().map(|(_, t)| t) } else { None }, moving),
            View::Waves => draw_waves(&mut c, &s, &ui, &vis, moving),
            View::Meters => draw_meters(&mut c, &s, &ui, &vis, moving),
            View::Mixer => draw(&mut c, &s, &ui, &vis, moving),
        }
        drop(s);
        c.present();

        if let Some(f) = &shot {
            if t0.elapsed().as_secs_f64() >= shot_at {
                let px = c.read_pixels(None, sdl2::pixels::PixelFormatEnum::RGB24).expect("read pixels");
                let (w, h) = c.output_size().unwrap_or((W, H));
                let mut px = px;
                let surf = sdl2::surface::Surface::from_data(&mut px, w, h, w * 3, sdl2::pixels::PixelFormatEnum::RGB24).expect("surface");
                surf.save_bmp(f).expect("save");
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(16));
    }
}

/// The crossfader's position (0 = A, 1 = B), if the mixer has one.
fn xfade_share(s: &State) -> Option<f64> {
    s.params.iter().find(|p| p.name == "Crossfader").map(|p| (p.value - p.min) / (p.max - p.min).max(1e-9))
}

/// The header: name, tempo, the beat in the bar, Link.
fn header(c: &mut Canvas<Window>, s: &State) {
    fill(c, PANEL, Rect::new(0, 0, W, 40));
    text(c, 12, 12, 2, AMBER, "OVERDECK", 8);
    if let Some(k) = &s.clock {
        text(c, 180, 12, 2, TEXT, &format!("{:.1} BPM", k.bpm), 10);
        let bar = k.bar.max(1) as i32;
        let beat = (k.beat.max(0.0) as i64 % bar as i64) as i32;
        for b in 0..bar {
            let col = if b == beat && k.playing { if b == 0 { AMBER } else { GREEN } } else { LINE };
            fill(c, col, Rect::new(370 + b * 22, 14, 14, 14));
        }
        if let Some(p) = k.peers { text(c, 480, 12, 2, CYAN, &format!("LINK {p}"), 7); }
    }
    if !s.connected { text(c, 470, 12, 2, RED, "NO HOST", 7); }
}

fn draw(c: &mut Canvas<Window>, s: &State, ui: &Ui, vis: &[usize], moving: bool) {
    c.set_draw_color(BG);
    c.clear();
    header(c, s);

    // Deck cards: the decks there are.
    if vis.is_empty() {
        let r = Rect::new(8, 48, W - 16, 150);
        fill(c, PANEL, r);
        frame(c, LINE, r);
        text(c, 24, 104, 2, DIM, "NO PLAYERS ON THE NETWORK", 30);
        text(c, 24, 130, 1, DIM, "PLUG ONE IN: ITS CHANNEL COMES UP HERE", 60);
    }
    let decks = vis.len().max(1) as i32;
    let cw = (W as i32 - 8 - 8 * decks) / decks;
    for (slot, &i) in vis.iter().enumerate() {
        let Some(d) = s.decks.get(i) else { continue };
        let x = 8 + slot as i32 * (cw + 8);
        let r = Rect::new(x, 48, cw as u32, 150);
        fill(c, PANEL, r);
        frame(c, if ui.sel == Sel::Deck(i) { AMBER } else { LINE }, r);
        let chars = ((cw - 12) / 8).max(1) as usize;
        text(c, x + 6, 54, 2, AMBER, &letter(i).to_string(), 1);
        text(c, x + 28, 58, 1, DIM, if d.plugin.is_empty() { "deck" } else { &d.plugin }, chars.saturating_sub(3));
        let title = if d.title.is_empty() { d.plugin.as_str() } else { d.title.as_str() };
        text(c, x + 6, 76, 1, TEXT, title, chars);
        text(c, x + 6, 92, 2, if d.playing { GREEN } else { DIM }, if d.playing { "PLAY" } else { "STOP" }, 4);
        if !d.pitch.is_empty() { text(c, x + 80, 96, 1, DIM, &d.pitch.clone(), chars.saturating_sub(10)); }
        let t = d.elapsed.max(0.0) as u64;
        text(c, x + 6, 116, 1, DIM, &format!("{}:{:02}", t / 60, t % 60), 6);
        for (k, (name, val)) in d.params.iter().take(4).enumerate() {
            text(c, x + 6, 134 + k as i32 * 14, 1, DIM, &format!("{name} {val}"), chars);
        }
    }

    // The mixer: a strip per channel on screen, then the master.
    let top = 208;
    let strips = vis.len() as i32 + 1;
    let sw = (W as i32 - 8 - 8 * strips) / strips;
    let cols: Vec<Sel> = vis.iter().map(|&k| Sel::Deck(k)).chain([Sel::Master]).collect();
    for (slot, &which) in cols.iter().enumerate() {
        let x = 8 + slot as i32 * (sw + 8);
        let r = Rect::new(x, top, sw as u32, 204);
        fill(c, PANEL, r);
        let sel = ui.sel == which;
        frame(c, if sel { AMBER } else { LINE }, r);
        let names: Vec<String> = match which {
            Sel::Deck(k) => STRIP.iter().map(|p| format!("{} {p}", letter(k))).collect(),
            Sel::Master => MASTER.iter().map(|p| p.to_string()).collect(),
        };
        text(c, x + 6, top + 6, 2, AMBER, &match which { Sel::Deck(k) => letter(k).to_string(), Sel::Master => "MASTER".into() }, 6);
        // One bar for each control in the strip; the big one is the first.
        let bars = names.len() as i32;
        let bw = ((sw - 16 - 24) / bars).clamp(6, 40);
        for (j, name) in names.iter().enumerate() {
            let Some(p) = s.params.iter().find(|p| &p.name == name) else { continue };
            let share = (p.value - p.min) / (p.max - p.min).max(1e-9);
            let bx = x + 6 + j as i32 * (bw + 2);
            let h = if j == 0 { 146 } else { 100 };
            vbar(c, Rect::new(bx, top + 196 - 14 - h, bw as u32 - 2, h as u32), share, if j == 0 { TEXT } else { CYAN }, sel && ui.row == j);
            let short = LABELS.iter().find(|(l, _)| name.ends_with(l)).map_or("", |(_, s)| s);
            let fit = ((bw - 2) / 8).max(1) as usize;
            text(c, bx, top + 188, 1, if sel && ui.row == j { AMBER } else { DIM }, short, fit);
        }
        // Meters at the strip's right edge.
        if let Sel::Deck(k) = which {
            meter(c, Rect::new(x + sw - 16, top + 36, 10, 154), s.chans.get(k).copied().unwrap_or(0.0));
        } else {
            meter(c, Rect::new(x + sw - 28, top + 36, 10, 154), s.master[0]);
            meter(c, Rect::new(x + sw - 16, top + 36, 10, 154), s.master[1]);
        }
    }

    // The crossfader, across the bottom: the sticks move it.
    if let Some(share) = xfade_share(s) { xfader(c, Rect::new(8, 418, W - 16, 18), share, moving); }

    // Footer: the control under the cursor, and the keys.
    let target = ui.target();
    let val = s.params.iter().find(|p| p.name == target).map(|p| p.text.clone()).unwrap_or_default();
    text(c, 8, 444, 2, AMBER, &format!("{target}: {val}"), 38);
    text(c, 8, 466, 1, DIM, "<> CHAN  L1/R1 CTRL  ^v MOVE  STICK<> FADE  A PLAY  B CUE  Y VIEW  ST+SEL QUIT", 79);
}

/// The deck's own screen across the top (as it draws it, aspect kept), its
/// channel's strip as one line under it, and the keys.
fn draw_deck_view(c: &mut Canvas<Window>, s: &State, ui: &Ui, deck: Option<usize>, tex: Option<&sdl2::render::Texture>, moving: bool) {
    c.set_draw_color(BG);
    c.clear();
    let area = Rect::new(0, 0, W, 400);
    let Some(deck) = deck else {
        fill(c, PANEL, area);
        text(c, 24, 170, 2, DIM, "NO PLAYERS ON THE NETWORK", 30);
        text(c, 24, 200, 1, DIM, "PLUG ONE IN: ITS DECK COMES UP HERE", 60);
        text(c, 8, 466, 1, DIM, "Y VIEW  START+SELECT QUIT", 79);
        return;
    };
    let letter = letter(deck);
    match tex {
        Some(t) => {
            let q = t.query();
            let scale = (area.width() as f32 / q.width as f32).min(area.height() as f32 / q.height as f32);
            let (dw, dh) = ((q.width as f32 * scale) as u32, (q.height as f32 * scale) as u32);
            let _ = c.copy(t, None, Rect::new((W - dw) as i32 / 2, 0, dw, dh));
        }
        None => {
            fill(c, PANEL, area);
            text(c, 24, 180, 2, DIM, &format!("DECK {letter}: WAITING FOR ITS SCREEN"), 36);
        }
    }
    // Under it: the deck's state and the control under the cursor.
    let d = s.decks.get(deck).cloned().unwrap_or_default();
    fill(c, PANEL, Rect::new(0, 404, W, 76));
    text(c, 8, 410, 2, AMBER, &letter.to_string(), 1);
    text(c, 32, 410, 2, if d.playing { GREEN } else { DIM }, if d.playing { "PLAY" } else { "STOP" }, 4);
    let t = d.elapsed.max(0.0) as u64;
    text(c, 112, 410, 2, TEXT, &format!("{}:{:02}", t / 60, t % 60), 6);
    if let Some(k) = &s.clock { text(c, 232, 410, 2, TEXT, &format!("{:.1} BPM", k.bpm), 10); }
    meter(c, Rect::new(W as i32 - 20, 408, 10, 52), s.chans.get(deck).copied().unwrap_or(0.0));
    if let Some(share) = xfade_share(s) { xfader(c, Rect::new(404, 408, 200, 18), share, moving); }
    let target = ui.target();
    let val = s.params.iter().find(|p| p.name == target).map(|p| p.text.clone()).unwrap_or_default();
    text(c, 8, 436, 2, AMBER, &format!("{target}: {val}"), 36);
    text(c, 8, 466, 1, DIM, "<> DECK  L1/R1 CTRL  ^v MOVE  STICK<> FADE  A PLAY  B CUE  Y VIEW  ST+SEL QUIT", 79);
}

/// The control under the cursor and the keys, at the bottom.
fn footer(c: &mut Canvas<Window>, s: &State, ui: &Ui) {
    let target = ui.target();
    let val = s.params.iter().find(|p| p.name == target).map(|p| p.text.clone()).unwrap_or_default();
    text(c, 8, 444, 2, AMBER, &format!("{target}: {val}"), 38);
    text(c, 8, 466, 1, DIM, "<> CHAN  L1/R1 CTRL  ^v MOVE  STICK<> FADE  A PLAY  B CUE  Y VIEW  ST+SEL QUIT", 79);
}

fn no_players(c: &mut Canvas<Window>, r: Rect) {
    fill(c, PANEL, r);
    frame(c, LINE, r);
    text(c, r.x() + 16, r.y() + r.height() as i32 / 2 - 16, 2, DIM, "NO PLAYERS ON THE NETWORK", 30);
    text(c, r.x() + 16, r.y() + r.height() as i32 / 2 + 10, 1, DIM, "PLUG ONE IN: IT COMES UP HERE", 60);
}

/// Waveform colours and gains: the all-in-one screen's PERFORM lanes.
const LOW: Color = Color::RGB(47, 107, 255);
const MID: Color = Color::RGB(255, 159, 28);
const HIGH: Color = Color::RGB(244, 244, 244);

/// A deck's live waveform in `r`, newest at the right edge, a column a pixel.
fn waveform(c: &mut Canvas<Window>, r: Rect, wave: Option<&VecDeque<[f32; 3]>>) {
    fill(c, Color::RGB(15, 19, 24), r);
    let Some(w) = wave else { return };
    let mid = r.y() + r.height() as i32 / 2;
    let half = (r.height() as f32 / 2.0 - 2.0).max(1.0);
    let mut bands: [Vec<Rect>; 3] = Default::default();
    for (k, col) in w.iter().rev().take(r.width() as usize).enumerate() {
        let x = r.right() - 1 - k as i32;
        for (b, (v, gain)) in [(col[0], 3.2f32), (col[1], 5.0), (col[2], 12.0)].into_iter().enumerate() {
            let h = ((v * gain).min(1.0) * half) as i32;
            if h > 0 { bands[b].push(Rect::new(x, mid - h, 1, (2 * h) as u32)); }
        }
    }
    for (rects, col) in bands.iter().zip([LOW, MID, HIGH]) {
        c.set_draw_color(col);
        let _ = c.fill_rects(rects);
    }
}

/// WAVES: a lane per deck there, its live waveform (what it's playing,
/// as the host hears it) with its letter, state and meter; the crossfader.
fn draw_waves(c: &mut Canvas<Window>, s: &State, ui: &Ui, vis: &[usize], moving: bool) {
    c.set_draw_color(BG);
    c.clear();
    header(c, s);
    let (top, bottom) = (46, 412);
    if vis.is_empty() { no_players(c, Rect::new(8, top, W - 16, (bottom - top) as u32)); }
    let n = vis.len().max(1) as i32;
    let lh = (bottom - top - 6 * (n - 1)) / n;
    for (slot, &i) in vis.iter().enumerate() {
        let d = s.decks.get(i).cloned().unwrap_or_default();
        let y = top + slot as i32 * (lh + 6);
        let lane = Rect::new(8, y, W - 16, lh as u32);
        fill(c, PANEL, lane);
        // The chip: letter, PLAY / STOP, time, pitch.
        text(c, 16, y + 8, 3, AMBER, &letter(i).to_string(), 1);
        text(c, 48, y + 12, 2, if d.playing { GREEN } else { DIM }, if d.playing { "PLAY" } else { "STOP" }, 4);
        let t = d.elapsed.max(0.0) as u64;
        text(c, 16, y + 40, 2, TEXT, &format!("{}:{:02}", t / 60, t % 60), 6);
        if !d.pitch.is_empty() { text(c, 16, y + 62, 1, DIM, &d.pitch.clone(), 12); }
        // The title over the waveform; the meter at the right.
        let wx = 128;
        let title = if d.title.is_empty() { d.plugin.as_str() } else { d.title.as_str() };
        text(c, wx, y + 6, 1, TEXT, title, ((W as i32 - wx - 40) / 8) as usize);
        waveform(c, Rect::new(wx, y + 18, (W as i32 - wx - 36) as u32, (lh - 24).max(8) as u32), s.waves.get(i));
        meter(c, Rect::new(W as i32 - 26, y + 6, 12, (lh - 12).max(8) as u32), s.chans.get(i).copied().unwrap_or(0.0));
        frame(c, if ui.sel == Sel::Deck(i) { AMBER } else { LINE }, lane);
    }
    if let Some(share) = xfade_share(s) { xfader(c, Rect::new(8, 418, W - 16, 18), share, moving); }
    footer(c, s, ui);
}

/// METERS: the decks there, left to right, each with its meter and fader,
/// then the master's L / R; the crossfader.
fn draw_meters(c: &mut Canvas<Window>, s: &State, ui: &Ui, vis: &[usize], moving: bool) {
    c.set_draw_color(BG);
    c.clear();
    header(c, s);
    let (top, bottom) = (46, 412);
    let cols: Vec<Sel> = vis.iter().map(|&k| Sel::Deck(k)).chain([Sel::Master]).collect();
    let n = cols.len() as i32;
    let cw = (W as i32 - 8 - 8 * n) / n;
    let fader = |name: String| s.params.iter().find(|p| p.name == name).map(|p| ((p.value - p.min) / (p.max - p.min).max(1e-9), p.text.clone()));
    for (slot, &which) in cols.iter().enumerate() {
        let x = 8 + slot as i32 * (cw + 8);
        let r = Rect::new(x, top, cw as u32, (bottom - top) as u32);
        fill(c, PANEL, r);
        let chars = ((cw - 12) / 8).max(1) as usize;
        let mh = bottom - top - 112;
        let my = top + 96;
        let cx = x + cw / 2;
        match which {
            Sel::Deck(k) => {
                let d = s.decks.get(k).cloned().unwrap_or_default();
                text(c, x + 8, top + 8, 3, AMBER, &letter(k).to_string(), 1);
                text(c, x + 40, top + 14, 2, if d.playing { GREEN } else { DIM }, if d.playing { "PLAY" } else { "STOP" }, 4);
                let title = if d.title.is_empty() { d.plugin.as_str() } else { d.title.as_str() };
                text(c, x + 8, top + 42, 1, TEXT, title, chars);
                let t = d.elapsed.max(0.0) as u64;
                text(c, x + 8, top + 58, 1, DIM, &format!("{}:{:02}  {}", t / 60, t % 60, if d.pitch.is_empty() { String::new() } else { d.pitch.clone() }), chars);
                meter(c, Rect::new(cx - 18, my, 24, mh as u32), s.chans.get(k).copied().unwrap_or(0.0));
                if let Some((share, txt)) = fader(format!("{} Fader", letter(k))) {
                    vbar(c, Rect::new(cx + 12, my, 8, mh as u32), share, TEXT, false);
                    text(c, x + 8, top + 76, 1, DIM, &format!("FDR {txt}"), chars);
                }
            }
            Sel::Master => {
                text(c, x + 8, top + 8, 2, AMBER, "MASTER", chars);
                meter(c, Rect::new(cx - 26, my, 20, mh as u32), s.master[0]);
                meter(c, Rect::new(cx + 2, my, 20, mh as u32), s.master[1]);
                text(c, cx - 20, my - 12, 1, DIM, "L", 1);
                text(c, cx + 8, my - 12, 1, DIM, "R", 1);
                if let Some((_, txt)) = fader("Master".into()) { text(c, x + 8, top + 42, 1, DIM, &format!("MST {txt}"), chars); }
            }
        }
        frame(c, if ui.sel == which { AMBER } else { LINE }, r);
    }
    if let Some(share) = xfade_share(s) { xfader(c, Rect::new(8, 418, W - 16, 18), share, moving); }
    footer(c, s, ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(present: &[bool]) -> State {
        let mut s = State::default();
        for (k, &p) in present.iter().enumerate() {
            s.params.push(Param { id: k as u32, name: format!("{} Fader", letter(k)), value: 1.0, text: String::new(), default: 1.0, min: 0.0, max: 1.0 });
            s.decks.push(DeckView { present: p, ..Default::default() });
        }
        s
    }

    #[test]
    fn a_stick_at_rest_leaves_the_crossfader_and_full_tilt_cuts_across_in_a_third_of_a_second() {
        assert_eq!(xfade_rate(0.0), 0.0);
        assert_eq!(xfade_rate(0.15), 0.0, "a stick at rest reads a little off the middle");
        assert!(xfade_rate(0.4) > 0.0 && xfade_rate(0.4) < 0.3, "a little way out: a slow blend");
        assert!((xfade_rate(1.0) - 3.0).abs() < 1e-9);
        assert_eq!(xfade_rate(-1.0), -3.0, "left: towards A");
    }

    #[test]
    fn y_walks_the_views_and_deck_only_with_the_decks_screens() {
        assert_eq!(View::Mixer.next(false), View::Waves);
        assert_eq!(View::Waves.next(false), View::Meters);
        assert_eq!(View::Meters.next(false), View::Mixer, "no deck screens: no DECK view");
        assert_eq!(View::Meters.next(true), View::Deck);
        assert_eq!(View::Deck.next(true), View::Mixer);
        assert_eq!(View::parse("waves"), Some(View::Waves));
        assert_eq!(View::parse("nope"), None);
    }

    #[test]
    fn only_the_channels_whose_deck_is_there_show() {
        assert_eq!(Ui::visible(&state(&[true, true])), [0, 1]);
        assert_eq!(Ui::visible(&state(&[false, true])), [1], "player 1 not on the network: only B");
        assert!(Ui::visible(&state(&[false, false])).is_empty());
    }

    #[test]
    fn the_cursor_walks_the_channels_there_and_leaves_one_that_goes() {
        let mut ui = Ui { sel: Sel::Deck(0), row: 2, quit: false, view: View::Deck };
        let vis = Ui::visible(&state(&[false, true]));
        ui.settle(&vis);
        assert_eq!((ui.sel, ui.row), (Sel::Deck(1), 0), "A went: the cursor goes to B");
        ui.step(&vis, 1);
        assert_eq!(ui.sel, Sel::Master);
        ui.step(&vis, 1);
        assert_eq!(ui.sel, Sel::Deck(1), "round again, skipping A");
        assert_eq!(ui.target(), "B Fader", "B keeps its letter");
        ui.settle(&[]);
        assert_eq!(ui.sel, Sel::Master, "nobody there: the master");
    }
}

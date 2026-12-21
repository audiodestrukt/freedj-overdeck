//! overdeck: a plugin host for decks.
//!
//!   overdeck list   <bundle.clap>                 what a bundle offers, and its parameters
//!   overdeck run    <overdeck.toml> [--seconds N] [--aio] [--block N]  decks to the sound card
//!                                                 (--aio: an all-in-one unit's screen)
//!   overdeck render <overdeck.toml> --seconds N --out DIR
//!                                                 decks to WAV (mix + one stem a deck),
//!                                                 paced at real time, as the decks expect
//!
//! The main thread owns the plugins (CLAP's main thread) and the hardware:
//! it polls the surface drivers, maps ODP to each deck, and runs the
//! plugins' main-thread callbacks.  The audio thread owns the processors.

mod beats;
mod clock;
mod config;
mod control;
mod remote;
mod deck;
mod engine;
mod input;
mod net_in;
mod panel;
mod presence;
mod stream_req;
mod levels;
mod stats;

use anyhow::{bail, Context, Result};
use config::{Config, Target};
use deck::{Bundles, Deck};
use engine::{Engine, Insert, MixerStage, Route, Sender};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use surface::Driver;

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,wgpu=warn,wgpu_core=warn,wgpu_hal=warn,naga=warn")).init();
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    match args.get(1).map(String::as_str) {
        Some("list") => list(Path::new(args.get(2).context("list <bundle.clap>")?)),
        Some("run") => {
            let secs = flag("--seconds").map(|s| s.parse::<f64>()).transpose()?;
            let mut cfg = Config::load(Path::new(args.get(2).context("run <overdeck.toml>")?))?;
            if args.iter().any(|a| a == "--aio") { cfg.panel = true; cfg.screen = Some("aio".into()); cfg.display = true; }
            if args.iter().any(|a| a == "--windows") { cfg.display = false; }
            if let Some(b) = flag("--block") { cfg.block = b.parse().context("--block N: frames a block")?; }
            run(&cfg, secs)
        }
        Some("render") => {
            let secs: f64 = flag("--seconds").context("render needs --seconds")?.parse()?;
            let out = PathBuf::from(flag("--out").context("render needs --out DIR")?);
            render(&Config::load(Path::new(args.get(2).context("render <overdeck.toml>")?))?, secs, &out)
        }
        _ => { eprintln!("{}", include_str!("main.rs").lines().skip(2).take(6).map(|l| l.trim_start_matches("//!")).collect::<Vec<_>>().join("\n")); bail!("no command") }
    }
}

fn list(path: &Path) -> Result<()> {
    let b = Arc::new(clap_host::Bundle::load(path)?);
    for d in b.descriptors() {
        println!("{}  {}  {}", d.id, d.name, d.version);
        let inst = b.instantiate(Some(&d.id))?;
        for p in inst.params() {
            println!("    param {:>10}  {:<16} {} .. {} (default {})", p.id, p.name, p.min, p.max, p.default);
        }
    }
    Ok(())
}

/// Make every deck and its inserts (on this thread, the plugins' main thread).
fn decks(cfg: &Config) -> Result<(Vec<Deck>, Vec<Vec<clap_host::Instance>>)> {
    let mut bundles = Bundles::default();
    let mut decks = Vec::new();
    let mut fx = Vec::new();
    for (i, d) in cfg.decks.iter().enumerate() {
        let deck = Deck::new(&mut bundles, d.clone(), cfg.sample_rate, cfg.block).with_context(|| format!("deck {i}"))?;
        log::info!("overdeck: deck {i} up ({}{})", d.plugin, d.track.as_deref().map(|t| format!(", {t}")).unwrap_or_default());
        decks.push(deck);
        let chain = d.fx.iter().enumerate().map(|(k, f)| {
            let mut inst = bundles.get(f.plugin())?.instantiate(f.id())?;
            inst.activate(f64::from(cfg.sample_rate), 1, cfg.block.max(4096))?;
            if inst.input_ports() == 0 { bail!("{} has no audio input: not an effect", f.plugin()); }
            log::info!("overdeck: deck {i} fx {k} up ({})", f.plugin());
            Ok(inst)
        }).collect::<Result<Vec<_>>>().with_context(|| format!("deck {i}'s fx"))?;
        fx.push(chain);
    }
    Ok((decks, fx))
}

/// The decks and the mixer: every plugin instance, on the main thread.
struct Host {
    decks: Vec<Deck>,
    /// Each deck's inserts, in order.
    fx: Vec<Vec<clap_host::Instance>>,
    mixer: Option<clap_host::Instance>,
    panel: bool,
    screen: Option<String>,
    /// The decks' screens (the display contract), when they draw into the unit's.
    screens: Option<Screens>,
    /// The clock, as the main thread sees it (set when the engine is made).
    clock: Option<Arc<clock::Shared>>,
    /// The Pro DJ Link players' beats (with a FOLLOW deck or the clock
    /// following them).
    beats: Option<Arc<beats::Latest>>,
    /// The meters (set when the engine is made).
    levels: Option<Arc<levels::Levels>>,
}

/// One shared-memory screen per deck, made before the decks start; the
/// decks find theirs through `OVERDECK_DISPLAY`, the unit's screen through
/// `--screens`.  Removed when the run ends.
struct Screens {
    template: String,
    made: Vec<display::Screen>,
}

impl Drop for Screens {
    fn drop(&mut self) { for s in &self.made { let _ = std::fs::remove_file(&s.path); } }
}

/// The size each deck's screen is drawn at: its tile of the unit's 1024×600
/// screen, at the deck's own shape (1024:600).  Two decks side by side with
/// the mixer under them; four in a grid.
pub fn deck_screen_size(decks: usize) -> (u32, u32) {
    if decks <= 2 { (496, 291) } else { (457, 268) }
}

/// On a handheld (640×480) each deck's screen is shown one at a time, the
/// full width across: the deck's own shape (1024:600) at 640 wide.
pub const HANDHELD_DECK_SCREEN: (u32, u32) = (640, 375);

fn make_screens(n: usize, (w, h): (u32, u32)) -> Result<Screens> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    // A run that was killed leaves its screens behind: clear any whose Overdeck is gone
    // (Linux: /proc says which processes live).
    #[cfg(target_os = "linux")]
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let pid = name.strip_prefix("overdeck-").and_then(|r| r.split_once("-deck")).map(|(p, _)| p.to_owned());
            if let (true, Some(pid)) = (name.ends_with(".screen"), pid) {
                if !Path::new("/proc").join(&pid).exists() { let _ = std::fs::remove_file(e.path()); }
            }
        }
    }
    let template = dir.join(format!("overdeck-{}-deck{{n}}.screen", std::process::id())).to_string_lossy().into_owned();
    let made = (1..=n as u32).map(|i| display::Screen::create(&display::Screen::path_for(&template, i), w, h)).collect::<Result<Vec<_>, _>>()?;
    log::info!("overdeck: {n} deck screen(s) of {w}x{h} ({template})");
    Ok(Screens { template, made })
}

fn host(cfg: &Config) -> Result<Host> {
    // The decks draw into the unit's screen: make theirs before they start.
    let size = if cfg.screen.as_deref() == Some("handheld") { HANDHELD_DECK_SCREEN } else { deck_screen_size(cfg.decks.len()) };
    let screens = if cfg.display { Some(make_screens(cfg.decks.len(), size)?) } else { None };
    match &screens {
        Some(s) => std::env::set_var("OVERDECK_DISPLAY", &s.template),
        None => std::env::remove_var("OVERDECK_DISPLAY"),
    }
    if cfg.dock && screens.is_none() {
        // Before any deck starts its window system connection.
        std::env::set_var("OPENDECK_TILE", cfg.decks.len().to_string());
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && std::env::var_os("DISPLAY").is_some() {
            log::info!("overdeck: dock: the decks use XWayland, so their windows can be placed");
            if let Some(w) = std::env::var_os("WAYLAND_DISPLAY") { std::env::set_var("OVERDECK_WAYLAND_DISPLAY", w); }
            std::env::remove_var("WAYLAND_DISPLAY");
        }
    }
    let (decks, fx) = decks(cfg)?;
    let mixer = match &cfg.mixer {
        Some(m) => {
            let b = Arc::new(clap_host::Bundle::load(&config::expand(&m.plugin))?);
            let mut inst = b.instantiate(m.id.as_deref())?;
            inst.activate(f64::from(cfg.sample_rate), 1, cfg.block.max(4096))?;
            log::info!("overdeck: mixer up ({}), decks {:?} into its inputs", m.plugin, m.inputs);
            Some(inst)
        }
        None => None,
    };
    Ok(Host { decks, fx, mixer, panel: cfg.panel, screen: cfg.screen.clone(), screens, clock: None, beats: None, levels: None })
}

impl Host {
    /// A plugin by what an `[[automate]]` names, and its event ring.
    fn target(&self, t: Target) -> Option<(usize, &clap_host::Instance)> {
        match t {
            Target::Mixer => Some((self.decks.len(), self.mixer.as_ref()?)),
            Target::Deck(d) => Some((d, &self.decks.get(d)?.inst)),
            Target::Fx(d, k) => {
                let counts: Vec<usize> = self.fx.iter().map(Vec::len).collect();
                Some((engine::ring_of_insert(&counts, self.mixer.is_some(), d, k), self.fx.get(d)?.get(k)?))
            }
        }
    }
}

fn engine(cfg: &Config, h: &mut Host) -> (Engine, Sender, Vec<rtrb::Consumer<engine::Bands>>) {
    let procs = h.decks.iter().map(|d| d.inst.processor()).collect();
    let inserts = h.fx.iter().map(|c| c.iter().map(|i| Insert { proc: i.processor(), ports: i.input_ports() }).collect()).collect();
    let routes = h.decks.iter().map(|d| cfg.deck_out(&d.cfg).map(|out| Route { out, gain: d.cfg.gain })).collect();
    let mixer = h.mixer.as_ref().zip(cfg.mixer.as_ref()).map(|(inst, m)| MixerStage {
        proc: inst.processor(), inputs: m.inputs.clone(), ports: inst.input_ports(), route: Route { out: m.out, gain: 1.0 },
        phones: m.phones.map(|out| Route { out, gain: 1.0 }),
    });
    let (mut clock, shared) = clock::Clock::new(&cfg.clock, cfg.sample_rate);
    // The players' beats: for the clock to follow, and for whether each
    // FOLLOW deck's player is playing (its channel's PLAY / STOP).
    if cfg.follows_prodj() || h.decks.iter().any(|d| d.cfg.follow.is_some()) {
        h.beats = beats::start();
    }
    if let (true, Some(b)) = (cfg.follows_prodj(), &h.beats) {
        // The players' audio comes the network input's queue late.
        let delay = if cfg.net_input.is_empty() { 0.0 } else { cfg.net_latency_ms };
        clock.follow_prodj(Arc::clone(b), std::time::Duration::from_secs_f64(delay.max(0.0) / 1000.0));
        log::info!("clock: following the players' beats");
    }
    h.clock = Some(shared);
    let (mut eng, tx, bands) = Engine::new(clock, procs, inserts, routes, mixer, cfg.channels(), cfg.block as usize * 4, cfg.sample_rate);
    eng.set_deck_inputs(input::deck_inputs(cfg, h.decks.iter().map(|d| d.inst.input_ports())));
    h.levels = Some(eng.levels());
    (eng, tx, bands)
}

/// One `[[automate]]`, resolved to a plugin and a parameter.
struct Auto {
    cfg: config::Automate,
    /// The plugin's event ring (decks, the mixer, then the inserts).
    ring: usize,
    who: Target,
    id: u32,
    done: bool,
}

/// The effects' starting values (`set = { … }`), as `[[automate]]`s at 0 s.
fn fx_settings(cfg: &Config) -> Vec<config::Automate> {
    cfg.decks.iter().enumerate().flat_map(|(d, deck)| deck.fx.iter().enumerate().flat_map(move |(k, f)| {
        f.set().into_iter().map(move |(param, value)| config::Automate { at: 0.0, to: None, target: format!("{d}.fx{k}"), param, from: None, value })
    })).collect()
}

fn automation(cfg: &Config, h: &Host) -> Result<Vec<Auto>> {
    fx_settings(cfg).iter().chain(&cfg.automation).map(|a| {
        let who = Target::parse(&a.target).with_context(|| format!("[[automate]] target {:?}", a.target))?;
        let (ring, inst) = h.target(who).with_context(|| format!("nothing at {:?}", a.target))?;
        let p = inst.param(&a.param).with_context(|| format!("{} has no parameter {:?} (it has {:?})", a.target, a.param,
            inst.params().iter().map(|p| &p.name).collect::<Vec<_>>()))?;
        Ok(Auto { cfg: a.clone(), ring, who, id: p.id, done: false })
    }).collect()
}

fn drivers(cfg: &Config) -> Result<Vec<Box<dyn Driver>>> {
    let steps = cfg.steps.iter().map(|s| s.input()).collect::<Result<Vec<_>>>()?;
    Ok(vec![Box::new(surface::Script::new("script", steps))])
}

/// The main thread's loop until `done`: hardware → ODP → decks, scripted
/// parameter moves, and the plugins' main-thread callbacks.
fn main_loop(h: &mut Host, autos: &mut [Auto], drivers: &mut [Box<dyn Driver>], tx: &mut Sender, bands: &mut [rtrb::Consumer<engine::Bands>], remote: &mut remote::Remote, done: &AtomicBool) {
    let mut panel = start_panel(h);
    let mut cmds = Vec::new();
    let library = library(h);
    let mut views: Vec<panel::DeckView> = h.decks.iter().map(|d| panel::DeckView {
        title: d.cfg.track.as_deref().map(track_title).unwrap_or_else(|| "(no track)".into()),
        plugin: d.inst.name(),
        present: !d.cfg.hotplug,
        ..Default::default()
    }).collect();
    // `[players]`: who is on Link, so their decks come and go.
    let presence = h.decks.iter().any(|d| d.cfg.hotplug).then(presence::Presence::start);
    let mut last_tick = Instant::now();
    let t0 = Instant::now();
    let mut inputs = Vec::new();
    let mut evs = Vec::new();
    let mut last: std::collections::HashMap<(usize, u32), f64> = Default::default();
    let mut outs = Vec::new();
    while !done.load(Ordering::Acquire) {
        let now = t0.elapsed();
        inputs.clear();
        for d in drivers.iter_mut() { d.poll(now, &mut inputs); }
        for i in &inputs {
            let Some(deck) = h.decks.get_mut(i.deck as usize) else { continue };
            log::info!("overdeck: {:6.2} s deck {} {:?}", now.as_secs_f64(), i.deck, i.control);
            evs.clear();
            deck.adapter.map(i.control, &mut evs);
            for e in &evs { tx.send(i.deck as usize, *e); }
        }
        // MIDI and OSC.
        outs.clear();
        remote.poll(h, &mut outs);
        for o in outs.drain(..) {
            let (d, control) = match o {
                control::Out::Param { ring, id, value } => { tx.send(ring, clap_host::ParamEvent { frame: 0, id, value }); continue }
                control::Out::Tempo(bpm) => { if let Some(c) = &h.clock { c.set_tempo(bpm) } continue }
                control::Out::PlayToggle(d) => (d, odp::Control::Play(!views.get(usize::from(d)).is_some_and(|v| v.playing))),
                control::Out::Deck(d, c) => (d, c),
            };
            let Some(deck) = h.decks.get_mut(usize::from(d)) else { continue };
            log::debug!("overdeck: remote: deck {d} {control:?}");
            if let odp::Control::Play(p) = control { views[usize::from(d)].playing = p; }   // a second toggle before the plugin answers
            evs.clear();
            deck.adapter.map(control, &mut evs);
            for e in &evs { tx.send(usize::from(d), *e); }
        }
        // Scripted parameter moves, in the parameter's own units.
        let t = now.as_secs_f64();
        for a in autos.iter_mut().filter(|a| !a.done && t >= a.cfg.at) {
            let c = &a.cfg;
            let plain = match c.to {
                Some(end) if end > c.at && t < end => {
                    let from = c.from.or_else(|| last.get(&(a.ring, a.id)).copied()).unwrap_or(c.value);
                    from + (c.value - from) * (t - c.at) / (end - c.at)
                }
                _ => { a.done = true; c.value }
            };
            if a.done { log::info!("overdeck: {t:6.2} s {} {} = {}", c.target, c.param, c.value); }
            last.insert((a.ring, a.id), plain);
            let inst = match a.who {
                Target::Deck(d) => &h.decks[d].inst,
                Target::Mixer => h.mixer.as_ref().unwrap(),
                Target::Fx(d, k) => &h.fx[d][k],
            };
            // In the parameter's units; a choice (an enum) by its index if it won't parse a number.
            let v = inst.text_to_value(a.id, &format!("{plain}")).or_else(|| {
                let p = inst.params().iter().find(|p| p.id == a.id)?;
                (plain >= p.min && plain <= p.max).then_some(plain.round())
            });
            match v {
                Some(v) => tx.send(a.ring, clap_host::ParamEvent { frame: 0, id: a.id, value: v }),
                None => { log::warn!("overdeck: {} won't take {plain} for {}", c.target, c.param); a.done = true; }
            }
        }
        // What the screen shows of each deck.
        let dt = last_tick.elapsed().as_secs_f64();
        last_tick = Instant::now();
        for (i, v) in views.iter_mut().enumerate() {
            while let Ok(b) = bands[i].pop() { v.cols.push(b); }
            // A FOLLOW deck's word on its player: it hears the player's
            // status, sent straight to it, which Wi-Fi delivers; Overdeck
            // itself hears only broadcasts (keep-alives, beats), which Wi-Fi
            // loses for seconds at a time.  None from a deck that isn't saying.
            let said = h.decks[i].cfg.follow.and_then(|_| h.screens.as_mut()?.made.get_mut(i)?.followed());
            if let (Some(p), Some(n)) = (&presence, h.decks[i].cfg.follow.filter(|_| h.decks[i].cfg.hotplug)) {
                let now = p.present(n) || said.is_some_and(|f| f.present);
                if now != v.present { log::info!("overdeck: player {n} {} (deck {i})", if now { "joined: its channel is on the screen" } else { "left: its channel is hidden" }); }
                v.present = now;
            }
            let inst = &h.decks[i].inst;
            // A FOLLOW deck plays nothing itself: its player is playing as
            // the deck hears it, else while it sends beats.  Any other deck: its Play.
            v.playing = match (said, &h.beats, h.decks[i].cfg.follow) {
                (Some(f), _, Some(_)) => f.playing,
                (None, Some(b), Some(n)) => b.playing(n),
                _ => inst.param("Play").and_then(|p| inst.get_value(p.id)).is_some_and(|x| x > 0.5),
            };
            if let Some(p) = inst.param("Pitch") {
                if let Some(x) = inst.get_value(p.id) { v.pitch = inst.value_to_text(p.id, x).unwrap_or_default(); }
            }
            let pct: f64 = v.pitch.trim().trim_end_matches('%').trim().parse().unwrap_or(0.0);
            if v.playing { v.elapsed += dt * (1.0 + pct / 100.0); }
            // A card's parameters: the plugin's first eight.
            v.params.clear();
            v.params.extend(inst.params().iter().take(8).filter_map(|p| Some((p.name.clone(), inst.value_to_text(p.id, inst.get_value(p.id)?)?))));
        }
        if let Some(p) = &mut panel {
            cmds.clear();
            for (id, what) in remote.learned.drain(..) { p.notify(&serde_json::json!({ "kind": "learned", "id": id, "what": what })); }
            p.poll(h.mixer.as_ref(), h.clock.as_deref(), h.levels.as_deref(), &mut views, &library, &mut cmds);
            // The unit's screen is the app: closing it ends the run.
            if p.ended && matches!(h.screen.as_deref(), Some("aio" | "handheld")) { log::info!("overdeck: the screen closed; stopping"); break; }
            for c in cmds.drain(..) {
                match c {
                    panel::Cmd::Tempo(bpm) => if let Some(c) = &h.clock { c.set_tempo(bpm) },
                    panel::Cmd::Learn(id) => {
                        match id { Some(id) => log::info!("midi: learn: move a control for parameter {id}"), None => log::info!("midi: learn cancelled") }
                        remote.learning = id;
                    }
                    panel::Cmd::Set(id, value) => tx.send(h.decks.len(), clap_host::ParamEvent { frame: 0, id, value }),
                    panel::Cmd::Deck(d, control) => if let Some(deck) = h.decks.get_mut(d as usize) {
                        log::info!("overdeck: screen: deck {d} {control:?}");
                        if matches!(control, odp::Control::Cue(true)) { views[d as usize].elapsed = 0.0; }
                        evs.clear();
                        deck.adapter.map(control, &mut evs);
                        for e in &evs { tx.send(d as usize, *e); }
                    },
                    panel::Cmd::Load(d, path) => if let Some(deck) = h.decks.get(d as usize) {
                        match deck::set_track(&deck.inst, &path) {
                            Ok(()) => {
                                log::info!("overdeck: screen: deck {d} loads {}", path.display());
                                let v = &mut views[d as usize];
                                v.title = track_title(&path.to_string_lossy());
                                v.elapsed = 0.0;
                            }
                            Err(e) => log::warn!("overdeck: deck {d} can't load {}: {e:#}", path.display()),
                        }
                    },
                }
            }
        } else {
            for v in views.iter_mut() { v.cols.clear(); }
        }
        remote.send(h);
        for p in h.decks.iter().map(|d| &d.inst).chain(h.mixer.iter()).chain(h.fx.iter().flatten()) { p.idle(); }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The mixer's panel, if asked for: listen, and start `overdeck-panel`.
fn start_panel(h: &Host) -> Option<panel::Panel> {
    let aio = h.screen.as_deref() == Some("aio");
    // A handheld's screen (crates/handheld): SDL straight to the display, no desktop needed.
    let handheld = h.screen.as_deref() == Some("handheld");
    if !h.panel || (h.mixer.is_none() && !aio) { return None; }
    let p = match panel::Panel::listen() {
        Ok(p) => p,
        Err(e) => { log::warn!("panel: can't listen: {e}"); return None; }
    };
    let bin = if handheld { "overdeck-handheld" } else { "overdeck-panel" };
    let exe = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join(bin)));
    let mut args = vec![p.path.to_string_lossy().into_owned()];
    if aio && !handheld { args.extend(["--screen".into(), "aio".into(), "--decks".into(), h.decks.len().to_string()]); }
    if let Some(s) = &h.screens { args.extend(["--screens".into(), s.template.clone()]); }
    let spawn = |e: std::path::PathBuf| {
        let mut c = std::process::Command::new(e);
        c.args(&args);
        // The unit's screen places nothing, so it keeps native Wayland (smoother frame pacing than XWayland).
        if aio { if let Some(w) = std::env::var_os("OVERDECK_WAYLAND_DISPLAY") { c.env("WAYLAND_DISPLAY", w); } }
        c.spawn()
    };
    match exe.map(spawn) {
        Some(Ok(_)) => log::info!("panel: started ({})", p.path.display()),
        _ => log::warn!("panel: couldn't start {bin} (build it: cargo build --release -p {bin}); connect one to {}", p.path.display()),
    }
    Some(p)
}

/// A track's name for the screen: its file name without the extension.
fn track_title(path: &str) -> String {
    let p = config::expand(path);
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_owned())
}

/// The tracks the screen can browse: audio files beside the first deck's
/// track (a stand-in for the library service the host will run).
fn library(h: &Host) -> Vec<(String, String)> {
    let Some(dir) = h.decks.iter().find_map(|d| d.cfg.track.as_deref()).and_then(|t| config::expand(t).parent().map(Path::to_path_buf)) else { return Vec::new() };
    let mut out: Vec<(String, String)> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["mp3", "wav", "flac", "m4a", "aif", "aiff", "ogg"].contains(&e.to_ascii_lowercase().as_str())))
        .map(|p| (p.to_string_lossy().into_owned(), track_title(&p.to_string_lossy())))
        .collect();
    out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    out.truncate(300);
    out
}

fn run(cfg: &Config, secs: Option<f64>) -> Result<()> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let mut h = host(cfg)?;
    let mut autos = automation(cfg, &h)?;
    let (mut eng, mut tx, mut bands) = engine(cfg, &mut h);
    let _input = input::open_live(cfg, &mut eng)?;   // decks with `input`: kept until the output stops
    // `net_input = "auto"`: ask each FOLLOW deck's player to send its audio
    // here, on its port, for as long as this runs (stream_req.rs).
    let wanted: Vec<(u8, u16)> = cfg.decks.iter().filter_map(|d| d.follow)
        .map(|n| (n, config::player_port(n)))
        .filter(|(_, port)| cfg.net_input.iter().any(|a| a.ends_with(&format!(":{port}")))).collect();
    let _streams = stream_req::Requests::start(wanted);
    let device = cpal::default_host().default_output_device().context("no audio output device")?;
    let mut sc = cpal::StreamConfig {
        channels: eng.channels() as u16,
        sample_rate: cpal::SampleRate(cfg.sample_rate),
        buffer_size: cpal::BufferSize::Fixed(cfg.buffer.unwrap_or(cfg.block)),
    };
    let want = cfg.buffer.unwrap_or(cfg.block);
    log::info!("overdeck: {} channels at {} Hz, {}-frame blocks in {want}-frame buffers on {}", sc.channels, cfg.sample_rate, cfg.block, device.name().unwrap_or_default());
    // A device that won't take the block (ALSA on an R36S handheld refuses
    // a fixed 256) runs at its own buffer size; the callback then renders
    // in pieces of at most `block`, the most the plugins were started for.
    let fixed_ok = match device.supported_output_configs() {
        Ok(mut cs) => cs.any(|c| c.channels() == sc.channels && matches!(c.buffer_size(), cpal::SupportedBufferSize::Range { min, max } if (*min..=*max).contains(&want))),
        Err(_) => true,
    };
    if !fixed_ok {
        log::warn!("overdeck: the device won't take {want}-frame buffers; using its own size");
        sc.buffer_size = cpal::BufferSize::Default;
    }
    let stats = Arc::new(stats::Stats::new(cfg.block, cfg.sample_rate));
    let (block, rate) = (cfg.block, cfg.sample_rate);
    let channels = eng.channels();
    // The engine waits here until a stream's first callback takes it, so a
    // stream the device refuses can be built again without losing it.
    let slot = Arc::new(std::sync::Mutex::new(Some(eng)));
    let callback = || {
        let (st, slot, clock_cfg) = (Arc::clone(&stats), Arc::clone(&slot), cfg.clock.clone());
        let (mut timer, mut said, mut eng) = (stats::Stats::timer(), None, None);
        move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
            if eng.is_none() { eng = slot.try_lock().ok().and_then(|mut e| e.take()); }
            let Some(eng) = eng.as_mut() else { out.fill(0.0); return };
            // How long until this block is heard: the clock's beat is for then.
            let ts = info.timestamp();
            let reported = ts.playback.duration_since(&ts.callback).map_or(0, |d| d.as_micros() as i64);
            let (latency, from) = clock::output_latency(&clock_cfg, reported, block, rate);
            if said != Some(from) {
                // Once, and again if it changes (a log line from the audio thread, rarely).
                log::info!("audio: output latency {:.1} ms ({from:?}; the device reports {:.1} ms)", latency as f64 / 1000.0, reported as f64 / 1000.0);
                said = Some(from);
            }
            let t0 = st.begin(&mut timer, latency, out.len() / channels);
            let mut ahead = 0i64;   // a later piece of this buffer is heard later
            for piece in out.chunks_mut(block as usize * channels) {
                eng.render(piece, latency + ahead);
                ahead += (piece.len() / channels) as i64 * 1_000_000 / i64::from(rate);
            }
            st.end(t0);
        }
    };
    let on_err = || { let st = Arc::clone(&stats); move |e: cpal::StreamError| { st.error(); log::error!("audio: {e}") } };
    let stream = match device.build_output_stream(&sc, callback(), on_err(), None) {
        // Some devices list a range and still refuse the size: once more at theirs.
        Err(e) if !matches!(sc.buffer_size, cpal::BufferSize::Default) => {
            log::warn!("overdeck: {want}-frame buffers refused ({e}); using the device's own size (set `buffer` if it fails)");
            sc.buffer_size = cpal::BufferSize::Default;
            device.build_output_stream(&sc, callback(), on_err(), None)?
        }
        r => r?,
    };
    stream.play()?;
    // The latency bench (docs/plans/11-real-deck-tests.md): every 10 s, and at the end.
    let reporting = Arc::new(AtomicBool::new(true));
    let reporter = {
        let (s, on) = (Arc::clone(&stats), Arc::clone(&reporting));
        std::thread::spawn(move || {
            let mut next = Instant::now() + Duration::from_secs(10);
            while on.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(100));
                if Instant::now() >= next { log::info!("audio: {}", s.read()); next += Duration::from_secs(10); }
            }
        })
    };
    let done = Arc::new(AtomicBool::new(false));
    if let Some(s) = secs {
        let d = Arc::clone(&done);
        std::thread::spawn(move || { std::thread::sleep(Duration::from_secs_f64(s)); d.store(true, Ordering::Release) });
    }
    let mut remote = remote::Remote::new(cfg, &h);
    main_loop(&mut h, &mut autos, &mut drivers(cfg)?, &mut tx, &mut bands, &mut remote, &done);
    drop(stream);   // the processors go with the stream, before the instances
    drop(slot);     // or with this, if no stream ever took them
    reporting.store(false, Ordering::Release);
    let _ = reporter.join();
    let r = stats.read();
    log::info!("audio: {} at {} frames: {r}", if r.clean() { "CLEAN" } else { "NOT CLEAN" }, cfg.block);
    Ok(())
}

fn render(cfg: &Config, secs: f64, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut h = host(cfg)?;
    let mut autos = automation(cfg, &h)?;
    let (mut eng, mut tx, mut bands) = engine(cfg, &mut h);
    input::open_file(cfg, &mut eng)?;
    eng.probe = Some(Vec::new());
    let done = Arc::new(AtomicBool::new(false));
    let (rate, block, n) = (cfg.sample_rate, cfg.block as usize, h.decks.len());
    let total = (secs * f64::from(rate)) as usize;
    let dir2 = dir.to_owned();
    let d2 = Arc::clone(&done);
    let audio = std::thread::Builder::new().name("overdeck-audio".into()).spawn(move || -> Result<()> {
        // However this ends, let the main loop go.
        struct Done(Arc<AtomicBool>);
        impl Drop for Done { fn drop(&mut self) { self.0.store(true, Ordering::Release) } }
        let _done = Done(d2);
        let spec = |ch| hound::WavSpec { channels: ch, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut mix = hound::WavWriter::create(dir2.join("mix.wav"), spec(eng.channels() as u16))?;
        let mut stems = (0..n).map(|i| hound::WavWriter::create(dir2.join(format!("deck{i}.wav")), spec(2))).collect::<Result<Vec<_>, _>>()?;
        let mut buf = vec![0.0f32; block * eng.channels()];
        let t0 = Instant::now();
        let mut done_frames = 0;
        while done_frames < total {
            eng.render(&mut buf, 0);
            for s in &buf { mix.write_sample(*s)?; }
            for (i, w) in stems.iter_mut().enumerate() {
                let (l, r) = &eng.last[i];
                for f in 0..block { w.write_sample(l[f])?; w.write_sample(r[f])?; }
            }
            done_frames += block;
            // Real time: the decks' engines fill their output at the speed
            // of sound, not of this loop.
            let due = Duration::from_secs_f64(done_frames as f64 / f64::from(rate));
            if let Some(wait) = due.checked_sub(t0.elapsed()) { std::thread::sleep(wait); }
        }
        mix.finalize()?;
        for w in stems { w.finalize()?; }
        // When each deck took each event: events.csv, for measuring how long a deck takes to answer.
        let mut ev = String::from("deck,frame,param,value\n");
        for (d, f, e) in eng.probe.take().unwrap_or_default() { ev += &format!("{d},{f},{},{}\n", e.id, e.value); }
        std::fs::write(dir2.join("events.csv"), ev)?;
        drop(eng);   // the processors stop on this thread, as CLAP wants
        Ok(())
    })?;
    let mut remote = remote::Remote::new(cfg, &h);
    main_loop(&mut h, &mut autos, &mut drivers(cfg)?, &mut tx, &mut bands, &mut remote, &done);
    audio.join().map_err(|_| anyhow::anyhow!("audio thread panicked"))??;
    log::info!("overdeck: wrote {}", dir.display());
    Ok(())
}

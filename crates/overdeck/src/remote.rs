//! MIDI and OSC, wired to the host: ports opened, mappings bound to the
//! plugins' parameters, messages turned into parameter events and deck
//! controls, changes sent back out over OSC, and MIDI learn.  The mapping
//! logic itself is in [`crate::control`].

use crate::config::{Config, Target};
use crate::control::{self, Act, Binding, DeckCtl, Midi, MidiMap, OscCmd, Out, ParamRef};
use crate::Host;
use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

pub struct Remote {
    /// Each mapping, the [[midi]] block it came from (None: learned, any
    /// port), and whose parameter it moves (for soft takeover).
    bindings: Vec<(Option<usize>, Binding, Option<Target>)>,
    /// Each [[midi]] block's port filter.
    filters: Vec<Option<String>>,
    /// Each open port's name; messages come as (port, bytes).
    ports: Vec<String>,
    rx: Receiver<(usize, Vec<u8>)>,
    _conns: Vec<midir::MidiInputConnection<()>>,
    osc: Option<UdpSocket>,
    osc_to: Option<SocketAddr>,
    /// Mixer parameter values as last sent over OSC.
    osc_sent: HashMap<u32, f64>,
    osc_last: Instant,
    /// A mixer parameter waiting for a MIDI control to be moved (learn).
    pub learning: Option<u32>,
    /// What was learned since the last look: (param id, what it heard), for the screen.
    pub learned: Vec<(u32, String)>,
}

/// Where learned mappings are kept.
fn learned_path() -> Option<PathBuf> {
    let base = std::env::var_os("OVERDECK_CONFIG_DIR").map(PathBuf::from).or_else(|| {
        if cfg!(windows) { std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("overdeck")) }
        else if cfg!(target_os = "macos") { std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/overdeck")) }
        else { std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))).map(|c| c.join("overdeck")) }
    })?;
    Some(base.join("midi-learned.toml"))
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Learned { #[serde(default)] map: Vec<MidiMap> }

fn load_learned() -> Vec<MidiMap> {
    let Some(p) = learned_path() else { return Vec::new() };
    std::fs::read_to_string(&p).ok().and_then(|s| toml::from_str::<Learned>(&s).map_err(|e| log::warn!("midi: {}: {e}", p.display())).ok()).map(|l| l.map).unwrap_or_default()
}

/// `":7000"` / `"7000"` / `"host:port"` → an address to bind.
fn udp_addr(spec: &str) -> std::io::Result<SocketAddr> {
    use std::net::ToSocketAddrs;
    let s = spec.trim();
    let full = if let Some(p) = s.strip_prefix(':') { format!("0.0.0.0:{p}") } else if s.parse::<u16>().is_ok() { format!("0.0.0.0:{s}") } else { s.to_string() };
    full.to_socket_addrs()?.next().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, spec.to_string()))
}

/// The complete MIDI messages in a hub datagram's payload.
fn hub_messages(b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let len = match b[i] {
            0x80..=0xBF | 0xE0..=0xEF | 0xF2 => 3,
            0xC0..=0xDF | 0xF1 | 0xF3 => 2,
            0xF0 => match b[i..].iter().position(|&x| x == 0xF7) { Some(p) => p + 1, None => break },
            0xF4..=0xFF => 1,
            _ => { i += 1; continue; }
        };
        if i + len > b.len() { break; }
        out.push(&b[i..i + len]);
        i += len;
    }
    out
}

/// Listen for opendeck-hub on `spec`; its messages arrive as port `k`.
/// Returns the port's name ("udp 0.0.0.0:7000").
fn hub_listen(spec: &str, k: usize, tx: std::sync::mpsc::Sender<(usize, Vec<u8>)>) -> std::io::Result<String> {
    let sock = UdpSocket::bind(udp_addr(spec)?)?;
    let name = format!("udp {}", sock.local_addr()?);
    std::thread::Builder::new().name("midi-udp".into()).spawn(move || {
        let mut buf = [0u8; 1500];
        let mut hub = None;
        loop {
            let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
            let Some(midi) = buf[..n].strip_prefix(b"ODMI".as_slice()) else { continue };
            if hub != Some(from) { log::info!("midi: opendeck-hub at {from}"); hub = Some(from); }
            for m in hub_messages(midi) { if tx.send((k, m.to_vec())).is_err() { return; } }
        }
    })?;
    Ok(name)
}

/// Bind a mapping to what it moves.
fn bind(h: &Host, m: &MidiMap) -> Option<(Act, Option<Target>)> {
    if let (Some(t), Some(name)) = (&m.target, &m.param) {
        let Some(target) = Target::parse(t) else { log::warn!("midi: no such target {t:?} (mixer, 0, 0.fx1)"); return None };
        let (ring, inst) = h.target(target)?;
        let Some(p) = find_param(inst, name) else { log::warn!("midi: {t} has no parameter {name:?}"); return None };
        return Some((Act::Param(ParamRef { ring, id: p.id, min: p.min, max: p.max }), Some(target)));
    }
    match (m.deck, m.control.as_deref().and_then(DeckCtl::parse)) {
        (Some(d), Some(c)) if usize::from(d) < h.decks.len() => Some((Act::Deck(d, c), None)),
        _ => { log::warn!("midi: a mapping needs target + param, or deck + control (play, cue, touch, jog, pitch): {m:?}"); None }
    }
}

/// A parameter by name, any case, `_` for spaces.
fn find_param<'a>(inst: &'a clap_host::Instance, name: &str) -> Option<&'a clap_host::Param> {
    let want = name.replace('_', " ").to_lowercase();
    inst.params().iter().find(|p| p.name.to_lowercase() == want)
}

impl Remote {
    pub fn new(cfg: &Config, h: &Host) -> Remote {
        let mut bindings = Vec::new();
        for (g, block) in cfg.midi.iter().enumerate() {
            for m in &block.map {
                if let Some((act, t)) = bind(h, m) { bindings.push((Some(g), Binding::new(m.clone(), act), t)); }
            }
        }
        for m in load_learned() {
            if let Some((act, t)) = bind(h, &m) { bindings.push((None, Binding::new(m, act), t)); }
        }
        // Every MIDI input, once each (Windows can't open a port twice):
        // a [[midi]] block's mappings hear only the ports its filter names.
        let (tx, rx) = channel();
        let mut ports = Vec::new();
        let mut conns = Vec::new();
        match midir::MidiInput::new("overdeck-scan") {
            Ok(scan) => for p in scan.ports() {
                let Ok(name) = scan.port_name(&p) else { continue };
                if name.contains("Through") || name.starts_with("overdeck") { continue; }
                let Ok(mut input) = midir::MidiInput::new("overdeck") else { continue };
                input.ignore(midir::Ignore::All);
                let k = ports.len();
                let tx = tx.clone();
                match input.connect(&p, "overdeck-in", move |_, b, _| { let _ = tx.send((k, b.to_vec())); }, ()) {
                    Ok(c) => { log::info!("midi: listening to {name}"); ports.push(name); conns.push(c); }
                    Err(e) => log::warn!("midi: can't open {name}: {e}"),
                }
            },
            Err(e) => log::info!("midi: none ({e})"),
        }
        // [[midi]] blocks with `udp`: the controller is on the machine
        // running opendeck-hub.  Each is a port of its own, and the block
        // hears only it.
        let mut filters: Vec<Option<String>> = cfg.midi.iter().map(|b| b.port.as_ref().map(|p| p.to_lowercase())).collect();
        for (g, block) in cfg.midi.iter().enumerate() {
            let Some(spec) = &block.udp else { continue };
            let k = ports.len();
            match hub_listen(spec, k, tx.clone()) {
                Ok(name) => { log::info!("midi: listening for opendeck-hub on {name}"); filters[g] = Some(name.to_lowercase()); ports.push(name); }
                Err(e) => log::warn!("midi: can't listen on udp {spec}: {e}"),
            }
        }
        if !bindings.is_empty() { log::info!("midi: {} mapping(s)", bindings.len()); }
        let osc = cfg.osc.as_ref().and_then(|o| {
            match UdpSocket::bind(("0.0.0.0", o.listen)).and_then(|s| s.set_nonblocking(true).map(|_| s)) {
                Ok(s) => { log::info!("osc: listening on UDP {}", o.listen); Some(s) }
                Err(e) => { log::warn!("osc: can't listen on {}: {e}", o.listen); None }
            }
        });
        let osc_to = cfg.osc.as_ref().and_then(|o| o.send.as_ref()).and_then(|a| {
            use std::net::ToSocketAddrs;
            a.to_socket_addrs().ok().and_then(|mut i| i.next()).or_else(|| { log::warn!("osc: can't send to {a}"); None })
        });
        Remote {
            bindings, filters,
            ports, rx, _conns: conns, osc, osc_to, osc_sent: HashMap::new(), osc_last: Instant::now(), learning: None, learned: Vec::new(),
        }
    }

    /// What MIDI and OSC asked for since the last call.
    pub fn poll(&mut self, h: &Host, out: &mut Vec<Out>) {
        while let Ok((port, bytes)) = self.rx.try_recv() {
            let Some(m) = Midi::parse(&bytes) else { continue };
            if self.learning.is_some() && matches!(m, Midi::Cc { .. } | Midi::NoteOn { .. }) { self.learn(h, &m); continue; }
            let name = self.ports.get(port).map(|n| n.to_lowercase()).unwrap_or_default();
            for (g, b, t) in &mut self.bindings {
                if let Some(g) = g { if self.filters[*g].as_ref().is_some_and(|f| !name.contains(f.as_str())) { continue; } }
                let current = match (b.act, *t) {
                    (Act::Param(p), Some(t)) => h.target(t).and_then(|(_, inst)| inst.get_value(p.id)),
                    _ => None,
                };
                b.apply(&m, current, out);
            }
        }
        let mut buf = [0u8; 4096];
        while let Some(s) = &self.osc {
            let Ok((n, _from)) = s.recv_from(&mut buf) else { break };
            match rosc::decoder::decode_udp(&buf[..n]) {
                Ok((_, packet)) => self.osc_packet(h, packet, out),
                Err(e) => log::debug!("osc: undecodable packet: {e}"),
            }
        }
    }

    fn osc_packet(&mut self, h: &Host, p: rosc::OscPacket, out: &mut Vec<Out>) {
        match p {
            rosc::OscPacket::Bundle(b) => for p in b.content { self.osc_packet(h, p, out) },
            rosc::OscPacket::Message(m) => {
                if m.addr == "/overdeck/sync" { self.osc_sent.clear(); return; }   // send everything again
                let value = m.args.first().and_then(|a| match a {
                    rosc::OscType::Float(f) => Some(f64::from(*f)),
                    rosc::OscType::Double(d) => Some(*d),
                    rosc::OscType::Int(i) => Some(f64::from(*i)),
                    rosc::OscType::Long(l) => Some(*l as f64),
                    rosc::OscType::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
                    rosc::OscType::String(s) => s.parse().ok(),
                    _ => None,
                }).unwrap_or(1.0);   // a bare address is a press
                match control::osc_parse(&m.addr, value) {
                    Some(OscCmd::Tempo(bpm)) => out.push(Out::Tempo(bpm)),
                    Some(OscCmd::Deck(d, c, v)) if usize::from(d) < h.decks.len() => out.push(Out::Deck(d, match c {
                        DeckCtl::Play => odp::Control::Play(v > 0.5),
                        DeckCtl::Cue => odp::Control::Cue(v > 0.5),
                        DeckCtl::Touch => odp::Control::JogTouch(v > 0.5),
                        DeckCtl::Jog => odp::Control::Jog(v.round() as i32),
                        DeckCtl::Pitch => odp::Control::Pitch(v as f32),
                    })),
                    Some(OscCmd::Param { target, name, value, norm }) => {
                        let Some((ring, inst)) = h.target(target) else { log::debug!("osc: {}: no such plugin", m.addr); return };
                        let Some(p) = find_param(inst, &name) else { log::debug!("osc: {}: no parameter {name:?}", m.addr); return };
                        let v = if norm { Some(p.min + value.clamp(0.0, 1.0) * (p.max - p.min)) } else {
                            inst.text_to_value(p.id, &format!("{value}")).or_else(|| (value >= p.min && value <= p.max).then_some(value.round()))
                        };
                        match v {
                            Some(value) => out.push(Out::Param { ring, id: p.id, value }),
                            None => log::debug!("osc: {}: won't take {value}", m.addr),
                        }
                    }
                    _ => log::debug!("osc: {} not understood", m.addr),
                }
            }
        }
    }

    /// Bind the control just moved to the parameter being learned, and keep it.
    fn learn(&mut self, h: &Host, m: &Midi) {
        let Some(id) = self.learning.take() else { return };
        let Some(inst) = h.mixer.as_ref() else { return };
        let Some(p) = inst.params().iter().find(|p| p.id == id) else { return };
        let Some(map) = control::learn(m, "mixer", &p.name) else { return };
        let what = match (map.cc, map.note) { (Some(c), _) => format!("CC {c}"), (_, Some(n)) => format!("note {n}"), _ => String::new() } + &format!(" ch {}", m.channel());
        log::info!("midi: learned {what} → mixer {}", p.name);
        // One control, one job: a learned control replaces what it did before.
        self.bindings.retain(|(_, b, _)| !(b.map.channel == map.channel && b.map.cc == map.cc && b.map.note == map.note && (b.map.cc.is_some() || b.map.note.is_some())));
        if let Some((act, t)) = bind(h, &map) { self.bindings.push((None, Binding::new(map.clone(), act), t)); }
        self.learned.push((id, what));
        if let Some(path) = learned_path() {
            let mut l = Learned { map: load_learned() };
            l.map.retain(|o| !(o.channel == map.channel && o.cc == map.cc && o.note == map.note));
            l.map.push(map);
            let r = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, toml::to_string(&l).unwrap_or_default()));
            if let Err(e) = r { log::warn!("midi: can't keep it in {}: {e}", path.display()); }
        }
    }

    /// Changes out over OSC, about 30 times a second.
    pub fn send(&mut self, h: &Host) {
        let (Some(s), Some(to)) = (&self.osc, self.osc_to) else { return };
        if self.osc_last.elapsed() < Duration::from_millis(33) { return; }
        self.osc_last = Instant::now();
        let msg = |addr: String, args: Vec<rosc::OscType>| rosc::encoder::encode(&rosc::OscPacket::Message(rosc::OscMessage { addr, args })).ok();
        let mut packets = Vec::new();
        if let Some(m) = &h.mixer {
            for p in m.params() {
                let Some(v) = m.get_value(p.id) else { continue };
                if self.osc_sent.get(&p.id).is_some_and(|o| (o - v).abs() < 1e-6) { continue; }
                self.osc_sent.insert(p.id, v);
                let n = control::osc_name(&p.name);
                let norm = if p.max > p.min { (v - p.min) / (p.max - p.min) } else { v };
                packets.extend(msg(format!("/overdeck/mixer/{n}/norm"), vec![rosc::OscType::Float(norm as f32)]));
                if let Some(t) = m.value_to_text(p.id, v) { packets.extend(msg(format!("/overdeck/mixer/{n}/text"), vec![rosc::OscType::String(t)])); }
            }
        }
        if let Some(c) = &h.clock {
            packets.extend(msg("/overdeck/clock".into(), vec![rosc::OscType::Float(c.bpm() as f32), rosc::OscType::Float(c.beat() as f32), rosc::OscType::Bool(c.playing())]));
        }
        for p in packets { let _ = s.send_to(&p, to); }
    }
}

#[cfg(test)]
mod hub_tests {
    use super::*;

    #[test]
    fn hub_datagrams_arrive_as_midi_messages() {
        let (tx, rx) = channel();
        let name = hub_listen("127.0.0.1:0", 3, tx).unwrap();
        let addr: SocketAddr = name.strip_prefix("udp ").unwrap().parse().unwrap();
        let hub = UdpSocket::bind("127.0.0.1:0").unwrap();
        hub.send_to(b"ODMI", addr).unwrap();                                    // keepalive: nothing
        hub.send_to(b"junk\xB0\x0A\x40", addr).unwrap();                        // not ours: nothing
        hub.send_to(b"ODMI\xB0\x0A\x40\x90\x65\x7F", addr).unwrap();            // crossfader, then PFL A
        let got: Vec<_> = (0..2).map(|_| rx.recv_timeout(Duration::from_secs(2)).unwrap()).collect();
        assert_eq!(got, vec![(3, vec![0xB0, 0x0A, 0x40]), (3, vec![0x90, 0x65, 0x7F])]);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(hub_messages(&[0xB0, 1, 2, 0x42, 0xC0, 5, 0x90, 1]), vec![&[0xB0, 1, 2][..], &[0xC0, 5]]);
    }

    /// The DJ2Go mixer rig's demo parses, listens for the hub and maps the
    /// DJ2Go's mixer half by its real numbers.
    #[test]
    fn the_dj2go_hub_mixer_demo_reads() {
        let c: Config = toml::from_str(include_str!("../../../demos/dj2go-hub-mixer.toml")).unwrap();
        assert_eq!(c.midi.len(), 1);
        assert_eq!(c.midi[0].udp.as_deref(), Some(":7000"));
        assert!(c.midi[0].port.is_none());
        let by = |p: &str| c.midi[0].map.iter().find(|m| m.param.as_deref() == Some(p)).cloned().unwrap();
        assert_eq!(by("Crossfader").cc, Some(0x0A));
        assert_eq!(by("A Fader").cc, Some(0x08));
        assert_eq!(by("B Fader").cc, Some(0x09));
        assert_eq!(by("A Cue").note, Some(0x65));
        assert_eq!(udp_addr(":7000").unwrap(), "0.0.0.0:7000".parse().unwrap());
    }
}

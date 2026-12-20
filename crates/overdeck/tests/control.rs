//! MIDI and OSC move the mixer: Overdeck Click as deck 0 through the mixer,
//! rendered; a few seconds in, the test pulls channel A's fader down over
//! OSC (or over MIDI, from a virtual port), and the click leaves the mix.
//! Needs the click and the mixer built (`cargo build --release`); no decks,
//! no display.  The MIDI test needs a MIDI system that can make a virtual
//! port (ALSA sequencer, CoreMIDI); it skips itself where there is none.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

fn root() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../..") }

fn plugin(name: &str) -> Option<String> {
    let p = root().join(format!("target/release/{}overdeck_{name}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX));
    if !p.is_file() { eprintln!("skipped: cargo build --release (no {})", p.display()); return None; }
    Some(p.display().to_string().replace('\\', "/"))
}

/// Start a render of the click through the mixer, with `extra` config.
fn render(name: &str, extra: &str, secs: u32) -> Option<(Child, PathBuf)> {
    let (click, mixer) = (plugin("click")?, plugin("mixer")?);
    let tmp = root().join("target/tmp").join(format!("control-{name}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let cfg = format!("sample_rate = 48000\nblock = 256\n\n[clock]\nbpm = 240\n\n[[deck]]\nplugin = \"{click}\"\n\n[mixer]\nplugin = \"{mixer}\"\ninputs = [0]\n\n{extra}\n");
    std::fs::write(tmp.join("cfg.toml"), cfg).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_overdeck"))
        .args(["render", tmp.join("cfg.toml").to_str().unwrap(), "--seconds", &secs.to_string(), "--out", tmp.join("out").to_str().unwrap()])
        .env("OVERDECK_CONFIG_DIR", &tmp)   // not the user's learned mappings
        .spawn().unwrap();
    Some((child, tmp))
}

/// The mix's peak over second `sec`.
fn peak(path: &Path, sec: usize) -> f32 {
    let mut r = hound::WavReader::open(path).unwrap();
    let ch = r.spec().channels as usize;
    let s: Vec<f32> = r.samples::<f32>().map(Result::unwrap).step_by(ch).collect();
    s.iter().skip(sec * 48_000).take(48_000).fold(0.0, |m, x| m.max(x.abs()))
}

/// The MIDI tests take turns: the learn test hears every port, so another
/// test's knob must not be what it learns.
static MIDI: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn free_udp_port() -> u16 { std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() }

#[test]
fn osc_pulls_a_fader_down() {
    let port = free_udp_port();
    let Some((mut c, tmp)) = render("osc", &format!("[osc]\nlisten = {port}\n"), 6) else { return };
    std::thread::sleep(Duration::from_secs(3));
    let msg = rosc::encoder::encode(&rosc::OscPacket::Message(rosc::OscMessage { addr: "/overdeck/mixer/A_Fader/norm".into(), args: vec![rosc::OscType::Float(0.0)] })).unwrap();
    let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    for _ in 0..3 { s.send_to(&msg, ("127.0.0.1", port)).unwrap(); std::thread::sleep(Duration::from_millis(50)); }
    assert!(c.wait().unwrap().success(), "overdeck render failed");
    let (before, after) = (peak(&tmp.join("out/mix.wav"), 1), peak(&tmp.join("out/mix.wav"), 5));
    eprintln!("mix peak: 1 s {before:.3}, 5 s (after the OSC fader move) {after:.4}");
    assert!(before > 0.05, "the click is in the mix");
    assert!(after < 0.001, "OSC took channel A's fader down");
}

#[cfg(unix)]
#[test]
fn a_midi_cc_takes_over_a_fader_and_pulls_it_down() {
    let _turn = MIDI.lock().unwrap_or_else(|e| e.into_inner());
    use midir::os::unix::VirtualOutput;
    let Ok(out) = midir::MidiOutput::new("odtest") else { eprintln!("skipped: no MIDI system"); return };
    let name = format!("odtest-{}", std::process::id());
    let Ok(mut port) = out.create_virtual(&name) else { eprintln!("skipped: can't make a virtual MIDI port"); return };
    let extra = format!("[[midi]]\nport = \"{name}\"\nmap = [{{ cc = 7, channel = 1, target = \"mixer\", param = \"A Fader\" }}]\n");
    let Some((mut c, tmp)) = render("midi", &extra, 6) else { return };
    std::thread::sleep(Duration::from_secs(3));
    // From the top (where the fader is: soft takeover grabs it), down to nothing.
    for v in [0u8, 127, 110, 90, 70, 50, 30, 10, 0] {   // the first 0 is ignored: the knob isn't at the fader yet
        port.send(&[0xb0, 7, v]).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(c.wait().unwrap().success(), "overdeck render failed");
    let (before, after) = (peak(&tmp.join("out/mix.wav"), 1), peak(&tmp.join("out/mix.wav"), 5));
    eprintln!("mix peak: 1 s {before:.3}, 5 s (after the MIDI sweep) {after:.4}");
    assert!(before > 0.05, "the click is in the mix");
    assert!(after < 0.001, "MIDI CC 7 took channel A's fader down");
}

/// A DJ2Go on another machine, through freedj's opendeck-hub: its channel A
/// volume (CC 8, the DJ2Go's own number) arrives as hub datagrams ("ODMI" +
/// raw MIDI) on a `[[midi]] udp` block, takes over the fader and pulls it
/// down.  A keepalive (an empty datagram) on the way changes nothing.
#[test]
fn a_dj2go_through_opendeck_hub_pulls_a_fader_down() {
    let port = free_udp_port();
    let extra = format!("[[midi]]\nudp = \"127.0.0.1:{port}\"\nmap = [{{ cc = 8, channel = 1, target = \"mixer\", param = \"A Fader\" }}]\n");
    let Some((mut c, tmp)) = render("hub", &extra, 6) else { return };
    std::thread::sleep(Duration::from_secs(3));
    let hub = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    hub.send_to(b"ODMI", ("127.0.0.1", port)).unwrap();
    for v in [127u8, 110, 90, 70, 50, 30, 10, 0] {
        hub.send_to(&[b'O', b'D', b'M', b'I', 0xB0, 8, v], ("127.0.0.1", port)).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(c.wait().unwrap().success(), "overdeck render failed");
    let (before, after) = (peak(&tmp.join("out/mix.wav"), 1), peak(&tmp.join("out/mix.wav"), 5));
    eprintln!("mix peak: 1 s {before:.3}, 5 s (after the hub's fader sweep) {after:.4}");
    assert!(before > 0.05, "the click is in the mix");
    assert!(after < 0.001, "the DJ2Go's channel A volume, through the hub, took the fader down");
}

/// MIDI learn, end to end, with this test as the screen: the host's panel
/// socket asked to learn "A Fader", a virtual MIDI knob moved, the host
/// says what it learned, and that knob then pulls the fader down.
#[cfg(unix)]
#[test]
fn midi_learn_from_the_screen_binds_the_next_knob_moved() {
    let _turn = MIDI.lock().unwrap_or_else(|e| e.into_inner());
    use midir::os::unix::VirtualOutput;
    use std::io::{BufRead, BufReader, Write};
    let Ok(out) = midir::MidiOutput::new("odtest") else { eprintln!("skipped: no MIDI system"); return };
    let name = format!("odlearn-{}", std::process::id());
    let Ok(mut port) = out.create_virtual(&name) else { eprintln!("skipped: can't make a virtual MIDI port"); return };
    let (Some(click), Some(mixer)) = (plugin("click"), plugin("mixer")) else { return };
    let tmp = root().join("target/tmp/control-learn");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    // The host alone, without overdeck-panel beside it: it listens, and we connect.
    let exe = tmp.join("overdeck");
    std::fs::copy(env!("CARGO_BIN_EXE_overdeck"), &exe).unwrap();
    let cfg = format!("sample_rate = 48000\nblock = 256\npanel = true\n\n[clock]\nbpm = 240\n\n[[deck]]\nplugin = \"{click}\"\n\n[mixer]\nplugin = \"{mixer}\"\ninputs = [0]\n");
    std::fs::write(tmp.join("cfg.toml"), cfg).unwrap();
    let mut c = Command::new(&exe)
        .args(["render", tmp.join("cfg.toml").to_str().unwrap(), "--seconds", "7", "--out", tmp.join("out").to_str().unwrap()])
        .env("OVERDECK_CONFIG_DIR", &tmp).env("RUST_LOG", "info")
        .stderr(std::process::Stdio::piped()).spawn().unwrap();
    // Its socket, from its log.
    let mut log = BufReader::new(c.stderr.take().unwrap());
    let sock = loop {
        let mut l = String::new();
        if log.read_line(&mut l).unwrap() == 0 { panic!("the host ended without a panel socket") }
        if let Some(p) = l.split("connect one to ").nth(1) { break p.trim().to_owned(); }
    };
    std::thread::spawn(move || { let mut l = String::new(); while log.read_line(&mut l).is_ok_and(|n| n > 0) { l.clear(); } });
    let s = std::os::unix::net::UnixStream::connect(&sock).unwrap();
    let mut w = s.try_clone().unwrap();
    let mut r = BufReader::new(s);
    let (tx, rx) = std::sync::mpsc::channel::<serde_json::Value>();
    std::thread::spawn(move || { let mut l = String::new(); while r.read_line(&mut l).is_ok_and(|n| n > 0) { if let Ok(v) = serde_json::from_str(&l) { let _ = tx.send(v); } l.clear(); } });
    let params = rx.iter().find(|v| v["kind"] == "params").unwrap();
    let id = params["params"].as_array().unwrap().iter().find(|p| p["name"] == "A Fader").unwrap()["id"].as_u64().unwrap();
    // Asked, then cancelled (right-click again): a knob moved now isn't learned.
    writeln!(w, "{}", serde_json::json!({ "learn": id })).unwrap();
    writeln!(w, "{}", serde_json::json!({ "unlearn": true })).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    port.send(&[0xb4, 30, 64]).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    writeln!(w, "{}", serde_json::json!({ "learn": id })).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    port.send(&[0xb3, 21, 127]).unwrap();   // CC 21 on channel 4, at the top (where the fader is)
    let learned = rx.iter().find(|v| v["kind"] == "learned").unwrap();
    eprintln!("learned: {learned}");
    assert_eq!(learned["id"].as_u64(), Some(id));
    assert_eq!(learned["what"], "CC 21 ch 4");
    std::thread::sleep(Duration::from_millis(1500));
    for v in [127u8, 100, 70, 40, 10, 0] { port.send(&[0xb3, 21, v]).unwrap(); std::thread::sleep(Duration::from_millis(20)); }
    drop(rx);
    assert!(c.wait().unwrap().success(), "overdeck render failed");
    let after = peak(&tmp.join("out/mix.wav"), 6);
    eprintln!("mix peak at 6 s, after the learned knob went down: {after:.4}");
    assert!(after < 0.001, "the learned knob pulled the fader down");
    let kept = std::fs::read_to_string(tmp.join("midi-learned.toml")).unwrap();
    assert!(kept.contains("cc = 21") && kept.contains("A Fader"), "and it's kept: {kept}");
}

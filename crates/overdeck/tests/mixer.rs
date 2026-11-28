//! End to end: two real freedj decks into the reference mixer, its
//! crossfader and EQ driven by `[[automate]]`, heard in the host's output.
//! OVERDECK_E2E=1 only (needs ~/.clap/OpenDeck.clap, a display, and the
//! mixer built: `cargo build --release -p overdeck-mixer`).

use std::path::{Path, PathBuf};
use std::process::Command;

fn read(path: &Path) -> (usize, Vec<f32>) {
    let mut r = hound::WavReader::open(path).unwrap();
    let ch = r.spec().channels as usize;
    (ch, r.samples::<f32>().map(Result::unwrap).collect())
}

/// Left channel's RMS over second `s`, optionally low-passed (two one-pole
/// stages at ~150 Hz) to measure the bass.
fn rms(ch: usize, s: &[f32], sec: usize, low: bool) -> f32 {
    let k = 1.0 - (-2.0 * std::f32::consts::PI * 150.0 / 48_000.0).exp();
    let (mut y1, mut y2) = (0.0f32, 0.0f32);
    let mut acc = 0.0;
    let mut n = 0;
    for (i, fr) in s.chunks(ch).enumerate().take((sec + 1) * 48_000) {
        let mut x = fr[0];
        if low { y1 += k * (x - y1); y2 += k * (y1 - y2); x = y2; }
        if i >= sec * 48_000 { acc += x * x; n += 1; }
    }
    (acc / n as f32).sqrt()
}

/// The RMS of frame channel `c` over second `sec`.
fn rms_at(ch: usize, s: &[f32], c: usize, sec: usize) -> f32 {
    let fr: Vec<f32> = s.chunks(ch).skip(sec * 48_000).take(48_000).map(|f| f[c]).collect();
    (fr.iter().map(|x| x * x).sum::<f32>() / fr.len().max(1) as f32).sqrt()
}

/// Render a fixture (TRACK_A / TRACK_B / MIXER filled in) for `secs`; its output dir.
fn render(fixture: &str, secs: u32) -> Option<PathBuf> {
    if std::env::var("OVERDECK_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set OVERDECK_E2E=1");
        return None;
    }
    // One render at a time: freedj decks in parallel processes fight over
    // their network ports and a render can fail (seen as a flaky test).
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let freedj = root.join("../freedj-3000");
    let a = std::env::var("TRACK_A").map(PathBuf::from).unwrap_or(freedj.join("techno.mp3"));
    let b = std::env::var("TRACK_B").map(PathBuf::from).unwrap_or(freedj.join("amplificate.mp3"));
    let mixer = root.join(format!("target/release/{}overdeck_{}{}", std::env::consts::DLL_PREFIX, "mixer", std::env::consts::DLL_SUFFIX));
    assert!(mixer.is_file(), "build the mixer first: cargo build --release -p overdeck-mixer");
    let tmp = root.join("target/tmp").join(format!("e2e-{fixture}"));
    std::fs::create_dir_all(&tmp).unwrap();
    let cfg = std::fs::read_to_string(root.join(format!("tests/fixtures/{fixture}.toml"))).unwrap()
        // TOML strings take \ as an escape: Windows paths go with /.
        .replace("TRACK_A", &a.to_string_lossy().replace('\\', "/")).replace("TRACK_B", &b.to_string_lossy().replace('\\', "/"))
        .replace("MIXER", &mixer.to_string_lossy().replace('\\', "/"));
    std::fs::write(tmp.join("cfg.toml"), cfg).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_overdeck"))
        .args(["render", tmp.join("cfg.toml").to_str().unwrap(), "--seconds", &secs.to_string(), "--out", tmp.join("out").to_str().unwrap()])
        .status().unwrap();
    assert!(st.success(), "overdeck render failed");
    Some(tmp)
}

#[test]
fn four_channels_thru_filter_assign_and_an_insert() {
    let Some(tmp) = render("four-channel", 9) else { return };
    let (cm, m) = read(&tmp.join("out/mix.wav"));
    let (_, c) = read(&tmp.join("out/deck2.wav"));
    let (_, d) = read(&tmp.join("out/deck3.wav"));
    // Before 5 s: the mix is C alone (B and D faders down, A off the crossfader).
    let (c3, m3) = (rms(2, &c, 3, false), rms(cm, &m, 3, false));
    eprintln!("3 s: C {c3:.3} mix {m3:.3}");
    assert!(c3 > 0.05, "deck C is playing");
    assert!((m3 / c3 - 1.0).abs() < 0.1, "THRU: C is in the mix with the crossfader on B ({m3} vs {c3})");
    // The insert on deck 3 (same track as C) killed its lows; its stem is post-insert.
    let (cl, dl, d3) = (rms(2, &c, 3, true), rms(2, &d, 3, true), rms(2, &d, 3, false));
    eprintln!("3 s bass: C {cl:.3}, D (insert, lows killed) {dl:.3}; D {d3:.3}");
    assert!(dl < cl * 0.25, "the insert took out deck D's bass");
    assert!(d3 > 0.03, "and left the rest of it");
    // 6 s: C's filter high-passes: the bass leaves the mix.
    let (ml3, ml6, m6) = (rms(cm, &m, 3, true), rms(cm, &m, 6, true), rms(cm, &m, 6, false));
    eprintln!("mix bass: 3 s {ml3:.3}, 6 s (C filter HP) {ml6:.3}; mix at 6 s {m6:.3}");
    assert!(ml6 < ml3 * 0.2, "C's high-pass takes the bass out");
    assert!(m6 > 0.003, "and leaves some top");
    // 8 s: C assigned to A, the crossfader on B: silence.
    let m8 = rms(cm, &m, 8, false);
    eprintln!("8 s (C on A, crossfader on B): mix {m8:.4}");
    assert!(m8 < 0.005, "assigning C to A puts it under the crossfader");
}

#[test]
fn the_mixer_crossfades_and_kills_bass_on_cue() {
    let Some(tmp) = render("mixer", 11) else { return };

    let (cm, m) = read(&tmp.join("out/mix.wav"));
    let (_, da) = read(&tmp.join("out/deck0.wav"));
    let (_, db) = read(&tmp.join("out/deck1.wav"));
    let (a3, b3, m3) = (rms(2, &da, 3, false), rms(2, &db, 3, false), rms(cm, &m, 3, false));
    eprintln!("3 s: A {a3:.3} B {b3:.3} mix {m3:.3}");
    assert!(b3 > 0.05, "deck B is playing at 3 s");
    assert!((m3 / a3 - 1.0).abs() < 0.1, "crossfader on A: the mix is deck A ({m3} vs {a3})");

    let (low3, low6, m6) = (rms(cm, &m, 3, true), rms(cm, &m, 6, true), rms(cm, &m, 6, false));
    eprintln!("bass: 3 s {low3:.3}, 6 s (A Low killed) {low6:.3}; mix at 6 s {m6:.3}");
    assert!(low6 < low3 * 0.25, "A Low kill takes out the bass");
    assert!(m6 > 0.05, "and leaves the rest of deck A");

    let (b10, m10) = (rms(2, &db, 10, false), rms(cm, &m, 10, false));
    eprintln!("10 s: B {b10:.3} mix {m10:.3}");
    assert!((m10 / b10 - 1.0).abs() < 0.1, "crossfader on B: the mix is deck B ({m10} vs {b10})");
}

#[test]
fn headphone_cue_hears_a_channel_before_its_fader() {
    let Some(tmp) = render("cue", 8) else { return };
    let (cm, m) = read(&tmp.join("out/mix.wav"));
    assert_eq!(cm, 4, "master on 1-2, phones on 3-4");
    let (master3, phones3) = (rms_at(cm, &m, 0, 3), rms_at(cm, &m, 2, 3));
    let (master7, phones7) = (rms_at(cm, &m, 0, 7), rms_at(cm, &m, 2, 7));
    eprintln!("3 s (fader down, cued): master {master3:.4} phones {phones3:.4}; 7 s (fader up, no cue): master {master7:.4} phones {phones7:.4}");
    assert!(phones3 > 0.05, "the cued deck is in the phones");
    assert!(master3 < 0.001, "and not in the master: its fader is down");
    assert!(master7 > 0.05, "fader up: the master hears it");
    assert!((phones7 / master7 - 1.0).abs() < 0.05, "nothing cued: the phones hear the master");
}

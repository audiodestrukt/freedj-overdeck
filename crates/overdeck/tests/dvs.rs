//! End to end: a deck's `input = [a, b]` reaches the freedj plugin's audio
//! input, and its DVS plays from the timecode on it: the way a CDJ-1000
//! with a control CD, or a turntable, drives a deck in Overdeck.
//! OVERDECK_E2E=1 only (needs ~/.clap/OpenDeck.clap, built from freedj-3000
//! 0fb18e8 or later, and a display).

use std::path::{Path, PathBuf};
use std::process::Command;

fn rms(path: &Path, from_s: f64, to_s: f64) -> f32 {
    let mut r = hound::WavReader::open(path).unwrap();
    let ch = r.spec().channels as usize;
    let s: Vec<f32> = r.samples::<f32>().map(Result::unwrap).collect();
    let (a, b) = ((from_s * 48_000.0) as usize, (to_s * 48_000.0) as usize);
    let f: Vec<f32> = s.chunks(ch).skip(a).take(b - a).map(|f| f[0]).collect();
    (f.iter().map(|x| x * x).sum::<f32>() / f.len().max(1) as f32).sqrt()
}

#[test]
fn a_timecode_on_a_decks_input_plays_that_deck_and_no_other() {
    if std::env::var("OVERDECK_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set OVERDECK_E2E=1");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let freedj = root.join("../freedj-3000");
    let a = std::env::var("TRACK_A").map(PathBuf::from).unwrap_or(freedj.join("techno.mp3"));
    let tmp = root.join("target/tmp/e2e-dvs-input");
    std::fs::create_dir_all(&tmp).unwrap();
    // A synthetic record (freedj's own synthesis of the format), 33 forward.
    let tc = tmp.join("timecode.wav");
    let st = Command::new("cargo").current_dir(&freedj)
        .args(["run", "-q", "-p", "opendeck-timecode", "--example", "tc_synth", "--", tc.to_str().unwrap(), "12", "1.0", "48000"])
        .status().unwrap();
    assert!(st.success(), "tc_synth failed");
    let cfg = std::fs::read_to_string(root.join("tests/fixtures/dvs-input.toml")).unwrap()
        .replace("TRACK_A", &a.to_string_lossy()).replace("TIMECODE", &tc.to_string_lossy());
    std::fs::write(tmp.join("cfg.toml"), cfg).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_overdeck")).env("OPENDECK_DVS", "rel")
        .args(["render", tmp.join("cfg.toml").to_str().unwrap(), "--seconds", "8", "--out", tmp.join("out").to_str().unwrap()])
        .status().unwrap();
    assert!(st.success(), "overdeck render failed");
    let (a_late, b_late) = (rms(&tmp.join("out/deck0.wav"), 4.0, 7.5), rms(&tmp.join("out/deck1.wav"), 4.0, 7.5));
    eprintln!("4–7.5 s: deck A (timecode on its input) {a_late:.4}, deck B (no input) {b_late:.6}");
    assert!(a_late > 0.02, "the record on inputs 1/2 plays deck A ({a_late})");
    assert!(b_late < 1e-4, "deck B, with no input, stays still and silent ({b_late})");
}

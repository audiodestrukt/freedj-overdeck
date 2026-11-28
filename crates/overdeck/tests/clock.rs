//! The host's clock reaches plugins: Overdeck Click (a click on the host's
//! beat) as a deck, rendered, its clicks found and measured.
//! Needs the click built: `cargo build --release -p overdeck-click`.
//! The Ableton Link test also needs OVERDECK_E2E=1 (it joins Link on the LAN).

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

const RATE: f64 = 48_000.0;

fn root() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../..") }

fn click_plugin() -> Option<PathBuf> {
    let p = root().join(format!("target/release/{}overdeck_{}{}", std::env::consts::DLL_PREFIX, "click", std::env::consts::DLL_SUFFIX));
    if !p.is_file() { eprintln!("skipped: cargo build --release -p overdeck-click"); return None; }
    Some(p)
}

/// Start `overdeck render` of one click deck with this `[clock]`.
fn render(name: &str, clock: &str, secs: u32) -> (Child, PathBuf) {
    let tmp = root().join("target/tmp").join(format!("clock-{name}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let cfg = format!("sample_rate = 48000\nblock = 256\n\n[clock]\n{clock}\n\n[[deck]]\nplugin = \"{}\"\n", click_plugin().unwrap().display().to_string().replace('\\', "/"));   // TOML strings take \ as an escape: Windows paths go with /
    std::fs::write(tmp.join("cfg.toml"), cfg).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_overdeck"))
        .args(["render", tmp.join("cfg.toml").to_str().unwrap(), "--seconds", &secs.to_string(), "--out", tmp.join("out").to_str().unwrap()])
        .spawn().unwrap();
    (child, tmp)
}

/// Each click's first frame, and its pitch (Hz, from zero crossings in its first 5 ms).
fn clicks(path: &Path) -> Vec<(usize, f64)> {
    let mut r = hound::WavReader::open(path).unwrap();
    let ch = r.spec().channels as usize;
    let s: Vec<f32> = r.samples::<f32>().map(Result::unwrap).step_by(ch).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        if s[i].abs() > 1e-6 || (i + 1 < s.len() && s[i + 1].abs() > 1e-4) {
            let n = (0.005 * RATE) as usize;
            let w = &s[i..(i + n).min(s.len())];
            let zc = w.windows(2).filter(|p| (p[0] <= 0.0) != (p[1] <= 0.0)).count();
            out.push((i, zc as f64 / 2.0 / 0.005));
            i += (0.1 * RATE) as usize;   // past this click
        } else {
            i += 1;
        }
    }
    out
}

#[test]
fn a_plugin_clicks_on_the_hosts_beat() {
    if click_plugin().is_none() { return; }
    let (mut c, tmp) = render("free", "bpm = 126", 5);
    assert!(c.wait().unwrap().success(), "overdeck render failed");
    let found = clicks(&tmp.join("out/deck0.wav"));
    let per = 60.0 / 126.0 * RATE;   // 22 857.14 frames a beat
    eprintln!("{} clicks at {:?}", found.len(), found.iter().map(|c| c.0).collect::<Vec<_>>());
    assert!(found.len() >= 10, "about 10 beats in 5 s at 126 BPM");
    for (k, &(at, hz)) in found.iter().enumerate() {
        let want = (k as f64 * per).ceil() as usize;
        assert!(at.abs_diff(want) <= 1, "beat {k} at frame {at}, the clock says {want}");
        let accent = k % 4 == 0;
        assert!(if accent { hz > 1500.0 } else { hz < 1500.0 }, "beat {k}: {hz:.0} Hz; the bar's downbeat is the high click");
    }
}

#[test]
fn ableton_link_gives_a_second_overdeck_the_first_ones_tempo() {
    if std::env::var("OVERDECK_E2E").as_deref() != Ok("1") { eprintln!("skipped: set OVERDECK_E2E=1"); return; }
    if click_plugin().is_none() { return; }
    // The first leads at 126; the second, set to 100, joins its session.
    let (mut a, _) = render("link-a", "bpm = 126\nlink = true", 9);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let (mut b, tmp_b) = render("link-b", "bpm = 100\nlink = true", 5);
    assert!(b.wait().unwrap().success() && a.wait().unwrap().success(), "a render failed");
    let found = clicks(&tmp_b.join("out/deck0.wav"));
    // Skip the first second: discovery takes a moment.
    let later: Vec<usize> = found.iter().map(|c| c.0).filter(|&f| f > RATE as usize).collect();
    assert!(later.len() >= 6, "clicks: {found:?}");
    let gaps: Vec<f64> = later.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
    let bpm = 60.0 * RATE / mean;
    eprintln!("second Overdeck: {:.2} BPM over {} gaps (gaps {:?})", bpm, gaps.len(), gaps);
    assert!((bpm - 126.0).abs() < 0.5, "it took the session's tempo ({bpm:.2}), not its own 100");
}

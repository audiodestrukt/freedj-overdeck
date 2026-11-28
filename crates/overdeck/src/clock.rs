//! The host's clock: one tempo and beat for the whole box, given to every
//! plugin each block as its CLAP transport.  A drum machine, a sequencer or
//! a tempo-synced effect follows it with nothing written for Overdeck.
//!
//! ```toml
//! [clock]
//! bpm  = 124          # the tempo (with Link: until a session says otherwise)
//! bar  = 4            # beats a bar (Link's quantum: bars line up across apps)
//! link = true         # join Ableton Link
//! start_stop = false  # follow Link's start / stop (otherwise always running)
//! latency_ms = 12     # the output's latency, measured (otherwise the device's
//!                     # report; two blocks when it reports none, as PipeWire's
//!                     # ALSA plugin does)
//! ```
//!
//! Free-running, the clock counts frames.  On Ableton Link it asks the
//! session for the beat at the moment the block will be *heard*: the
//! block's host time (filtered against the sample clock, as the Link SDK
//! recommends) plus the device's output latency.  Getting that wrong puts
//! everything a few ms off against the other apps.
//!
//! Ableton Link is the host's, not each deck's: one peer per box, so four
//! decks can't fight over the tempo, and plugins that can't join Link
//! (all of them, in a host) get it through the transport.

use clap_host::Transport;
use rusty_link::{AblLink, HostTimeFilter, SessionState};
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ClockCfg {
    #[serde(default = "default_bpm")]
    pub bpm: f64,
    #[serde(default = "four")]
    pub bar: u16,
    #[serde(default)]
    pub link: bool,
    #[serde(default)]
    pub start_stop: bool,
    #[serde(default)]
    pub latency_ms: Option<f64>,
}

fn default_bpm() -> f64 { 120.0 }
fn four() -> u16 { 4 }

impl Default for ClockCfg {
    fn default() -> Self { ClockCfg { bpm: default_bpm(), bar: 4, link: false, start_stop: false, latency_ms: None } }
}

/// What the main thread (and the screen) sees of the clock.
pub struct Shared {
    /// The tempo asked for from the main thread (free-running; on Link the
    /// main thread commits it to the session instead).
    want: AtomicU64,
    bars: u16,
    bpm: AtomicU64,
    beat: AtomicU64,
    playing: AtomicBool,
    pub link: Option<Arc<AblLink>>,
}

impl Shared {
    pub fn bpm(&self) -> f64 { f64::from_bits(self.bpm.load(Ordering::Relaxed)) }
    pub fn beat(&self) -> f64 { f64::from_bits(self.beat.load(Ordering::Relaxed)) }
    pub fn playing(&self) -> bool { self.playing.load(Ordering::Relaxed) }
    pub fn beats_per_bar(&self) -> u16 { self.bars }

    /// Change the tempo: on Link, for everyone in the session.  Main thread.
    pub fn set_tempo(&self, bpm: f64) {
        let bpm = bpm.clamp(20.0, 999.0);
        match &self.link {
            Some(l) => {
                let mut st = SessionState::new();
                l.capture_app_session_state(&mut st);
                st.set_tempo(bpm, l.clock_micros());
                l.commit_app_session_state(&st);
            }
            None => self.want.store(bpm.to_bits(), Ordering::Relaxed),
        }
        log::info!("clock: tempo {bpm:.2}");
    }
    /// Other Link peers (None: not on Link).  Main thread.
    pub fn peers(&self) -> Option<u64> { self.link.as_ref().map(|l| l.num_peers()) }
}

struct Link {
    link: Arc<AblLink>,
    state: SessionState,
    filter: HostTimeFilter,
}

/// The audio thread's half.
pub struct Clock {
    cfg: ClockCfg,
    rate: f64,
    /// Frames since the start (the sample clock).
    frames: u64,
    /// Free-running: the beat at the next block.
    beat: f64,
    link: Option<Link>,
    shared: Arc<Shared>,
}

impl Clock {
    pub fn new(cfg: &ClockCfg, rate: u32) -> (Clock, Arc<Shared>) {
        let link = cfg.link.then(|| {
            let l = Arc::new(AblLink::new(cfg.bpm));
            l.enable_start_stop_sync(cfg.start_stop);
            l.enable(true);
            log::info!("clock: on Ableton Link ({} BPM until a session says otherwise; {} beats a bar)", cfg.bpm, cfg.bar);
            l
        });
        let shared = Arc::new(Shared {
            want: AtomicU64::new(cfg.bpm.to_bits()),
            bars: cfg.bar.max(1),
            bpm: AtomicU64::new(cfg.bpm.to_bits()),
            beat: AtomicU64::new(0f64.to_bits()),
            playing: AtomicBool::new(true),
            link: link.clone(),
        });
        let link = link.map(|link| Link { link, state: SessionState::new(), filter: HostTimeFilter::new() });
        (Clock { cfg: cfg.clone(), rate: f64::from(rate), frames: 0, beat: 0.0, link, shared: Arc::clone(&shared) }, shared)
    }

    /// The transport for the block about to be made, `latency_us` before
    /// it's heard; then the clock moves on by `frames`.  Audio thread: no
    /// allocation, no locks (Link's audio-thread capture is realtime-safe).
    pub fn tick(&mut self, frames: usize, latency_us: i64) -> Transport {
        let bar = f64::from(self.cfg.bar.max(1));
        let (tempo, beat, playing) = match &mut self.link {
            Some(l) => {
                let now = l.filter.sample_time_to_host_time(l.link.clock_micros(), self.frames);
                l.link.capture_audio_session_state(&mut l.state);
                let heard = now + latency_us;
                let playing = !self.cfg.start_stop || l.state.is_playing();
                (l.state.tempo(), l.state.beat_at_time(heard, bar), playing)
            }
            None => {
                let bpm = f64::from_bits(self.shared.want.load(Ordering::Relaxed));
                let b = self.beat;
                self.beat += frames as f64 * bpm / 60.0 / self.rate;
                (bpm, b, true)
            }
        };
        self.frames += frames as u64;
        self.shared.bpm.store(tempo.to_bits(), Ordering::Relaxed);
        self.shared.beat.store(beat.to_bits(), Ordering::Relaxed);
        self.shared.playing.store(playing, Ordering::Relaxed);
        Transport { tempo, beat, beats_per_bar: self.cfg.bar, playing }
    }
}

/// Where the output latency comes from: the config's measurement, else
/// the device's report, else two blocks (a device that reports nothing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatencyFrom { Config, Device, Guess }

/// The output latency to use, in µs, and where it came from.
pub fn output_latency(cfg: &ClockCfg, reported_us: i64, block: u32, rate: u32) -> (i64, LatencyFrom) {
    match cfg.latency_ms {
        Some(ms) => ((ms * 1000.0) as i64, LatencyFrom::Config),
        None if reported_us > 0 => (reported_us, LatencyFrom::Device),
        None => (2 * i64::from(block) * 1_000_000 / i64::from(rate), LatencyFrom::Guess),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_latency_falls_back_to_two_blocks_when_the_device_says_nothing() {
        let c = ClockCfg::default();
        assert_eq!(output_latency(&c, 0, 256, 48_000), (10_666, LatencyFrom::Guess));
        assert_eq!(output_latency(&c, 7_000, 256, 48_000), (7_000, LatencyFrom::Device));
        let m = ClockCfg { latency_ms: Some(12.5), ..Default::default() };
        assert_eq!(output_latency(&m, 7_000, 256, 48_000), (12_500, LatencyFrom::Config));
    }

    #[test]
    fn free_running_counts_beats_by_the_frame() {
        let (mut c, shared) = Clock::new(&ClockCfg { bpm: 120.0, ..Default::default() }, 48_000);
        // 120 BPM = 2 beats a second = a beat every 24 000 frames.
        let t0 = c.tick(512, 0);
        assert_eq!(t0.beat, 0.0);
        for _ in 0..92 { c.tick(512, 0); }
        let t = c.tick(512, 0);
        assert!((t.beat - 93.0 * 512.0 / 24_000.0).abs() < 1e-9, "{}", t.beat);
        assert_eq!(t.tempo, 120.0);
        assert!((shared.beat() - t.beat).abs() < 1e-12);
    }
}

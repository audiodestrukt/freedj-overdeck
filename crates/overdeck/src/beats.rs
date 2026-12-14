//! The players' beats, for `[clock] follow = "prodj"`: the host's clock
//! takes its tempo and beat from the Pro DJ Link players instead of
//! running free.
//!
//! A player broadcasts a beat packet on UDP 50001 at every beat while it
//! plays (type 0x28: its number at 0x21, its pitch at 0x55, the track's
//! BPM ×100 at 0x5a, the beat in the bar at 0x5c), and none while paused.
//! Broadcasts reach every socket on the port, so this listens beside the
//! decks (which bind it too) without taking anything from them.
//!
//! Which player is the tempo master is said only in status packets, which
//! a player sends straight to each device (one socket gets them, and that
//! is the decks').  So the clock follows a player whose beats it hears:
//! the one it has, for as long as it keeps playing, else the first heard.
//! With one player playing (or the master playing over the others, synced,
//! as a mix usually is) that is the master.  None playing: the clock stops.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PORT: u16 = 50001;
const MAGIC: &[u8; 10] = b"Qspt1WmJOL";

/// One beat: who, the tempo it plays at (BPM × pitch), and which beat of
/// the bar (1–4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beat {
    pub player: u8,
    pub bpm: f64,
    pub in_bar: u8,
}

/// A beat packet's beat, if `d` is one from a player.
pub fn parse(d: &[u8]) -> Option<Beat> {
    if d.len() < 0x5d || &d[..10] != MAGIC || d[0x0a] != 0x28 { return None; }
    let player = d[0x21];
    if !(1..=6).contains(&player) { return None; }
    let pitch = u32::from_be_bytes([0, d[0x55], d[0x56], d[0x57]]) as f64 / 0x10_0000 as f64;
    let bpm = u16::from_be_bytes([d[0x5a], d[0x5b]]) as f64 / 100.0 * pitch;
    let in_bar = d[0x5c];
    (bpm > 0.0 && (1..=4).contains(&in_bar)).then_some(Beat { player, bpm, in_bar })
}

/// The latest beat of the player followed, for the audio thread: packed in
/// atomics (no locks there).  `seq` moves on at every beat.
#[derive(Default)]
pub struct Latest {
    /// Bumped by the listener after each beat is stored (0: none yet).
    seq: AtomicU64,
    /// f64 bits.
    bpm: AtomicU64,
    /// Player (bits 8..16) and beat in the bar (bits 0..8).
    who: AtomicU64,
    /// When the beat came, in ns since `epoch`.
    at_ns: AtomicU64,
    epoch: Option<Instant>,
    /// Every player's last beat and its tempo, for the main thread (whether
    /// a player is playing: a FOLLOW deck's channel shows it).
    heard: std::sync::Mutex<std::collections::HashMap<u8, (Instant, f64)>>,
}

impl Latest {
    fn new() -> Latest { Latest { epoch: Some(Instant::now()), ..Default::default() } }

    fn store(&self, b: Beat, at: Instant) {
        let epoch = self.epoch.unwrap_or(at);
        self.bpm.store(b.bpm.to_bits(), Ordering::Relaxed);
        self.who.store(u64::from(b.player) << 8 | u64::from(b.in_bar), Ordering::Relaxed);
        self.at_ns.store(at.saturating_duration_since(epoch).as_nanos() as u64, Ordering::Relaxed);
        self.seq.fetch_add(1, Ordering::Release);
    }

    fn heard(&self, b: Beat, at: Instant) {
        if let Ok(mut h) = self.heard.lock() { h.insert(b.player, (at, b.bpm)); }
    }

    /// Whether player `n` is playing: its next beat isn't overdue (a player
    /// sends none while paused).  Main thread.
    pub fn playing(&self, n: u8) -> bool {
        self.heard.lock().ok().and_then(|h| h.get(&n).copied()).is_some_and(|(at, bpm)| at.elapsed() < gone_after(bpm))
    }

    #[cfg(test)]
    pub fn default_for_test() -> Latest { Latest::new() }
    #[cfg(test)]
    pub fn store_for_test(&self, b: Beat, at: Instant) { self.store(b, at) }

    /// The latest beat and when it came (None before the first).
    pub fn get(&self) -> Option<(u64, Beat, Instant)> {
        let seq = self.seq.load(Ordering::Acquire);
        if seq == 0 { return None; }
        let who = self.who.load(Ordering::Relaxed);
        let b = Beat { player: (who >> 8) as u8, bpm: f64::from_bits(self.bpm.load(Ordering::Relaxed)), in_bar: who as u8 };
        Some((seq, b, self.epoch? + Duration::from_nanos(self.at_ns.load(Ordering::Relaxed))))
    }
}

/// Which player's beats to follow: the one followed, while it keeps
/// beating; another once its next beat is overdue.
#[derive(Default)]
pub struct Pick {
    following: Option<(u8, Instant, f64)>,
}

impl Pick {
    /// Whether the beat `b`, heard at `now`, is from the player to follow.
    pub fn take(&mut self, b: Beat, now: Instant) -> bool {
        match self.following {
            Some((p, _, _)) if p == b.player => {}
            Some((p, last, bpm)) if now.saturating_duration_since(last) < gone_after(bpm) => {
                let _ = p;
                return false;
            }
            _ => log::info!("clock: following player {}'s beats ({:.2} BPM)", b.player, b.bpm),
        }
        self.following = Some((b.player, now, b.bpm));
        true
    }
}

/// A player is no longer playing once its next beat is overdue: a beat at
/// its tempo and a little (a player says nothing on this port when it
/// pauses; it only stops beating).  So a stop shows within a beat and a
/// bit, about half a second at 130.
pub fn gone_after(bpm: f64) -> Duration {
    Duration::from_secs_f64(60.0 / bpm.clamp(20.0, 999.0) + 0.12)
}

/// Listen for the players' beats.  None if the port can't be had (then
/// the clock runs free, and a FOLLOW deck's channel shows its own play
/// state).
pub fn start() -> Option<Arc<Latest>> {
    let sock = match crate::presence::shared_socket(PORT) {
        Ok(s) => s,
        Err(e) => { log::warn!("beats: can't listen on UDP {PORT} ({e})"); return None; }
    };
    let latest = Arc::new(Latest::new());
    let l2 = Arc::clone(&latest);
    std::thread::Builder::new().name("overdeck-beats".into()).spawn(move || {
        let mut buf = [0u8; 512];
        let mut local = std::collections::HashMap::<Ipv4Addr, bool>::new();
        let mut pick = Pick::default();
        loop {
            let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
            let Some(b) = parse(&buf[..n]) else { continue };
            if let IpAddr::V4(ip) = from.ip() { if crate::presence::is_local(ip, &mut local) { continue; } }
            let now = Instant::now();
            l2.heard(b, now);
            if pick.take(b, now) { l2.store(b, now); }
        }
    }).map_err(|e| log::warn!("beats: {e}")).ok()?;
    log::info!("beats: listening for the Pro DJ Link players' beats (UDP {PORT})");
    Some(latest)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn packet(player: u8, bpm100: u16, pitch: u32, in_bar: u8) -> Vec<u8> {
        let mut p = vec![0u8; 0x60];
        p[..10].copy_from_slice(MAGIC);
        p[0x0a] = 0x28;
        p[0x21] = player;
        p[0x54..0x58].copy_from_slice(&pitch.to_be_bytes());
        p[0x5a..0x5c].copy_from_slice(&bpm100.to_be_bytes());
        p[0x5c] = in_bar;
        p
    }

    #[test]
    fn a_beat_packet_gives_the_player_its_tempo_at_pitch_and_the_beat_in_the_bar() {
        let b = parse(&packet(2, 13000, 0x10_0000, 3)).unwrap();
        assert_eq!(b, Beat { player: 2, bpm: 130.0, in_bar: 3 });
        let up = parse(&packet(1, 12000, 0x10_0000 + 0x10_0000 / 50, 1)).unwrap();   // +2 %
        assert!((up.bpm - 122.4).abs() < 1e-3, "{}", up.bpm);   // 2 % of 0x100000 rounds
        assert_eq!(parse(&packet(0x11, 12000, 0x10_0000, 1)), None, "rekordbox is not a player");
        assert_eq!(parse(&packet(2, 12000, 0x10_0000, 1)[..0x50]), None, "short");
        let mut status = packet(2, 12000, 0x10_0000, 1);
        status[0x0a] = 0x0a;
        assert_eq!(parse(&status), None);
    }

    #[test]
    fn the_clock_keeps_its_player_while_it_plays_and_moves_on_when_it_stops() {
        let t0 = Instant::now();
        let beat = |player| Beat { player, bpm: 120.0, in_bar: 1 };
        let mut pick = Pick::default();
        assert!(pick.take(beat(2), t0), "the first heard");
        assert!(!pick.take(beat(1), t0 + Duration::from_millis(250)), "2 is still playing");
        assert!(pick.take(beat(2), t0 + Duration::from_millis(500)));
        // 2 stops: its next beat (at 1 s, 120 BPM) doesn't come, and 1 takes over.
        assert!(!pick.take(beat(1), t0 + Duration::from_millis(1050)), "2's beat isn't overdue yet");
        assert!(pick.take(beat(1), t0 + Duration::from_millis(1200)));
        assert!(!pick.take(beat(2), t0 + Duration::from_millis(1300)), "now 1 has it");
    }

    #[test]
    fn a_player_beating_is_playing_until_its_next_beat_is_overdue() {
        let l = Latest::new();
        assert!(!l.playing(2), "never heard");
        l.heard(Beat { player: 2, bpm: 120.0, in_bar: 1 }, Instant::now());
        assert!(l.playing(2));
        assert!(!l.playing(1));
        l.heard(Beat { player: 1, bpm: 120.0, in_bar: 1 }, Instant::now() - Duration::from_millis(650));
        assert!(!l.playing(1), "stopped: its beat due at 0.5 s didn't come");
    }

    #[test]
    fn the_latest_beat_comes_back_as_stored() {
        let l = Latest::new();
        assert!(l.get().is_none());
        let at = Instant::now();
        l.store(Beat { player: 2, bpm: 128.5, in_bar: 4 }, at);
        let (seq, b, when) = l.get().unwrap();
        assert_eq!((seq, b), (1, Beat { player: 2, bpm: 128.5, in_bar: 4 }));
        assert!(when.saturating_duration_since(at) < Duration::from_micros(1) && at.saturating_duration_since(when) < Duration::from_micros(1));
    }
}

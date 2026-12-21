//! Network audio in (`net_input = "0.0.0.0:5004"`): an RTP L24 stereo
//! stream at `net_rate` (default: the engine's `sample_rate`), as AES67
//! senders send it (48 kHz; freedj-xdj sends its DAC's 44.1 kHz, so set
//! 44100 for it), converted to the engine's rate (a real player's audio over
//! the network; freedj-xdj's `aes67` command on an XDJ-1000MK2).  It feeds
//! the same input channels a sound card's would: `input = [0, 1]`.
//!
//! The sender runs on its own clock (the player's DAC) and its packets
//! arrive in bursts, so a socket thread queues the frames and the audio
//! callback reads them through a small resampler whose ratio follows the
//! queue: a queue above the target means the sender is fast, and the
//! ratio rises a few ppm until it settles.  Cubic (Hermite) interpolation
//! at a ratio within ±0.2 % of 1 is inaudible; from 44.1 kHz to 48 (the
//! ratio 0.919, where a handheld's sound only runs at 48) it is a
//! monitor's quality, not a master's.  A gap in the RTP
//! timestamps (lost packets) is filled with silence so the timing holds;
//! a queue run dry refills to the target before it plays again.
//!
//! Senders come and go while the mixer runs: a player rebooted (or its
//! stream restarted) starts a new stream with a new SSRC and a timestamp
//! anywhere, so a new SSRC, or a timestamp more than 100 ms behind the one
//! expected, is a new stream and is followed from its first packet (only
//! a packet a little late is dropped as late).  A port is held by the
//! first sender heard, but once it has been silent for a second the next
//! sender takes the port (a player back with another address, or another
//! player given that number).

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Counters for the log: packets, frames lost, underruns.
#[derive(Default)]
pub struct Stats {
    pub packets: AtomicU64,
    pub lost: AtomicU64,
    pub underruns: AtomicU64,
}

/// The audio side: frames out at the engine's clock.
pub struct Receiver {
    rx: rtrb::Consumer<f32>,
    target: f64,          // frames queued to aim for
    fill: f64,            // the queue, smoothed
    ratio: f64,           // input frames per output frame
    base: f64,            // the senders' rate over the engine's
    frac: f64,
    hist: [[f32; 2]; 4],  // the last four input frames, oldest first
    playing: bool,
    pub stats: Arc<Stats>,
}

/// L24 big-endian to f32.
fn l24(b: &[u8]) -> f32 {
    let v = ((b[0] as i32) << 24 | (b[1] as i32) << 16 | (b[2] as i32) << 8) >> 8;
    v as f32 / 8_388_608.0
}

/// Where a stream is: the timestamp expected next and its SSRC (None
/// before the first packet).
#[derive(Default)]
pub struct Stream {
    next_ts: Option<u32>,
    ssrc: Option<u32>,
}

/// Up to this many frames behind the expected timestamp a packet is late
/// (dropped); further back, the sender restarted.  Also the longest gap
/// filled with silence.
const LATE_FRAMES: i32 = 4800;

/// One RTP packet's payload into the queue.  Gaps up to 100 ms are filled
/// with silence; packets a little before the expected timestamp (late or
/// repeated) are skipped.  True when the packet started a new stream (the
/// sender restarted: a new SSRC, or its timestamps went back).
pub fn push_packet(p: &[u8], st: &mut Stream, tx: &mut rtrb::Producer<f32>, stats: &Stats) -> bool {
    if p.len() < 12 || p[0] >> 6 != 2 { return false; }
    let cc = (p[0] & 0x0F) as usize;
    let mut off = 12 + 4 * cc;
    if p[0] & 0x10 != 0 {                                    // a header extension
        if p.len() < off + 4 { return false; }
        off += 4 + 4 * u16::from_be_bytes([p[off + 2], p[off + 3]]) as usize;
    }
    let mut end = p.len();
    if p[0] & 0x20 != 0 { end = end.saturating_sub(*p.last().unwrap() as usize); }   // padding
    if end <= off { return false; }
    let pay = &p[off..end];
    let frames = pay.len() / 6;
    let ts = u32::from_be_bytes([p[4], p[5], p[6], p[7]]);
    let ssrc = u32::from_be_bytes([p[8], p[9], p[10], p[11]]);
    let mut restarted = false;
    if st.ssrc.is_some_and(|s| s != ssrc) { st.next_ts = None; restarted = true; }
    st.ssrc = Some(ssrc);
    if let Some(n) = st.next_ts {
        let d = ts.wrapping_sub(n) as i32;
        if d < -LATE_FRAMES { restarted = true; }            // back further than late: a new stream
        else if d < 0 { return false; }                      // late or repeated
        else if d > 0 && d <= LATE_FRAMES {
            stats.lost.fetch_add(d as u64, Ordering::Relaxed);
            for _ in 0..d * 2 { let _ = tx.push(0.0); }
        }
    }
    st.next_ts = Some(ts.wrapping_add(frames as u32));
    stats.packets.fetch_add(1, Ordering::Relaxed);
    for f in pay.chunks_exact(6) {
        if tx.slots() < 2 { break; }                         // a full queue: the reader is gone or far behind
        let _ = tx.push(l24(&f[0..3]));
        let _ = tx.push(l24(&f[3..6]));
    }
    restarted
}

/// Which sender a port listens to: the first heard, until it has been
/// silent for `SENDER_TIMEOUT`; then whoever sends next.
pub struct SenderGate {
    held: Option<(std::net::IpAddr, std::time::Instant)>,
}

/// A sender silent this long gives up its port.
const SENDER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Debug, PartialEq)]
pub enum Gate { First, Same, Switched(std::net::IpAddr), Other(std::net::IpAddr) }

impl SenderGate {
    pub fn new() -> Self { SenderGate { held: None } }
    pub fn check(&mut self, from: std::net::IpAddr, now: std::time::Instant) -> Gate {
        match self.held {
            None => { self.held = Some((from, now)); Gate::First }
            Some((ip, _)) if ip == from => { self.held = Some((from, now)); Gate::Same }
            Some((ip, last)) if now.duration_since(last) >= SENDER_TIMEOUT => { self.held = Some((from, now)); Gate::Switched(ip) }
            Some((ip, _)) => Gate::Other(ip),
        }
    }
}

impl Receiver {
    /// A receiver of a stream at `in_rate` Hz for an engine at `out_rate`,
    /// aiming for `latency_ms` queued.
    pub fn new(rx: rtrb::Consumer<f32>, in_rate: u32, out_rate: u32, latency_ms: f64, stats: Arc<Stats>) -> Receiver {
        let target = in_rate as f64 * latency_ms / 1000.0;
        let base = in_rate as f64 / out_rate as f64;
        Receiver { rx, target, fill: target, ratio: base, base, frac: 0.0, hist: [[0.0; 2]; 4], playing: false, stats }
    }

    pub fn ratio(&self) -> f64 { self.ratio }

    fn queued(&self) -> usize { self.rx.slots() / 2 }

    fn next_frame(&mut self) -> Option<[f32; 2]> {
        if self.rx.slots() < 2 { return None; }
        Some([self.rx.pop().unwrap(), self.rx.pop().unwrap()])
    }

    /// `frames` stereo frames into `out`, interleaved 2 wide.
    pub fn pull(&mut self, out: &mut [f32], frames: usize) {
        let q = self.queued() as f64;
        if !self.playing {
            if q < self.target { out[..frames * 2].fill(0.0); return; }
            self.playing = true;
            self.fill = q;
            self.ratio = self.base;
        }
        // Far too much queued (the reader stalled): drop to the target.
        if q > self.target * 4.0 + 4800.0 {
            let drop = (q - self.target) as usize * 2;
            if let Ok(c) = self.rx.read_chunk(drop) { c.commit_all(); }
            self.fill = self.target;
        }
        // The ratio: the smoothed queue against the target, ~±1000 ppm at most.
        self.fill += (self.queued() as f64 - self.fill) * 0.02;
        let err = (self.fill - self.target) / self.target;
        self.ratio = self.base * (1.0 + (err * 2e-3).clamp(-2e-3, 2e-3));
        for f in 0..frames {
            while self.frac >= 1.0 {
                match self.next_frame() {
                    Some(x) => { self.hist.rotate_left(1); self.hist[3] = x; self.frac -= 1.0; }
                    None => {
                        self.stats.underruns.fetch_add(1, Ordering::Relaxed);
                        self.playing = false;
                        out[f * 2..frames * 2].fill(0.0);
                        return;
                    }
                }
            }
            let t = self.frac as f32;
            for c in 0..2 {
                // Catmull-Rom between hist[1] and hist[2].
                let (y0, y1, y2, y3) = (self.hist[0][c], self.hist[1][c], self.hist[2][c], self.hist[3][c]);
                let a = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
                let b = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
                let cc = -0.5 * y0 + 0.5 * y2;
                out[f * 2 + c] = ((a * t + b) * t + cc) * t + y1;
            }
            self.frac += self.ratio;
        }
    }
}

/// Bind `addr` ("0.0.0.0:5004", or a multicast group "239.69.0.1:5004")
/// and start the socket thread.  The engine pulls from the result.
pub fn open(addr: &str, rate: u32, out_rate: u32, latency_ms: f64) -> anyhow::Result<Receiver> {
    let a: SocketAddrV4 = addr.parse().map_err(|e| anyhow::anyhow!("net_input {addr:?}: {e}"))?;
    let sock = if a.ip().is_multicast() {
        let s = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, a.port()))?;
        s.join_multicast_v4(a.ip(), &Ipv4Addr::UNSPECIFIED)?;
        s
    } else {
        UdpSocket::bind(a)?
    };
    let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(48_000 * 2);   // a second
    let stats = Arc::new(Stats::default());
    let st = Arc::clone(&stats);
    std::thread::Builder::new().name("overdeck-net-in".into()).spawn(move || {
        let mut buf = [0u8; 2048];
        let mut stream = Stream::default();
        // One sender at a time, so two players sent to one port can't mix
        // into one queue; a silent one gives the port up.
        let mut gate = SenderGate::new();
        let mut others = 0u64;
        let mut last_log = std::time::Instant::now();
        let mut logged = (0u64, 0u64, 0u64);
        loop {
            match sock.recv_from(&mut buf) {
                Ok((n, from)) => {
                    match gate.check(from.ip(), std::time::Instant::now()) {
                        Gate::First => log::info!("net_input {a}: RTP from {from}"),
                        Gate::Switched(was) => {
                            log::info!("net_input {a}: {was} went quiet; now RTP from {from}");
                            stream = Stream::default();
                            others = 0;
                        }
                        Gate::Other(ip) => {
                            if others == 0 { log::warn!("net_input {a}: {from} is sending too; only {ip} is heard (give each player its own port)"); }
                            others += 1;
                            continue;
                        }
                        Gate::Same => {}
                    }
                    if push_packet(&buf[..n], &mut stream, &mut tx, &st) {
                        log::info!("net_input {a}: {from} restarted its stream; following it");
                    }
                }
                Err(e) => { log::error!("net_input: {e}"); return; }
            }
            if last_log.elapsed().as_secs() >= 10 {
                last_log = std::time::Instant::now();
                let now = (st.packets.load(Ordering::Relaxed), st.lost.load(Ordering::Relaxed), st.underruns.load(Ordering::Relaxed));
                if now.1 != logged.1 || now.2 != logged.2 {
                    log::warn!("net_input: {} packets, {} frames lost, {} underruns so far", now.0, now.1, now.2);
                }
                logged = now;
            }
        }
    })?;
    let to = if rate == out_rate { String::new() } else { format!(", converted to {out_rate} Hz") };
    log::info!("overdeck: network input on {addr} (RTP L24/{rate}/2: the sender must send {rate} Hz{to}), {latency_ms} ms queued");
    Ok(Receiver::new(rx, rate, out_rate, latency_ms, stats))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(seq: u16, ts: u32, samples: &[f32]) -> Vec<u8> {
        let mut p = vec![0x80, 96];
        p.extend(seq.to_be_bytes());
        p.extend(ts.to_be_bytes());
        p.extend([0, 0, 0, 1]);
        for &s in samples {
            let v = (s * 8_388_607.0) as i32;
            p.extend([(v >> 16) as u8, (v >> 8) as u8, v as u8]);
        }
        p
    }

    /// A sender `ppm` fast, in 4 ms packets sent in bursts every ~25 ms, a
    /// reader pulling 256-frame blocks at 48 kHz: after it settles, no
    /// underruns, the ratio within a few ppm of the sender's, and a clean sine.
    fn run(ppm: f64, lose_every: usize) -> (Stats, f64, f32, usize) { run_at(48_000, ppm, lose_every) }

    fn run_at(in_rate: u32, ppm: f64, lose_every: usize) -> (Stats, f64, f32, usize) {
        let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(48_000 * 2);
        let stats = Arc::new(Stats::default());
        let mut r = Receiver::new(rx, in_rate, 48_000, 40.0, Arc::clone(&stats));
        let sender_rate = in_rate as f64 * (1.0 + ppm * 1e-6);
        let (mut sent, mut seq, mut next_ts) = (0u32, 0u16, Stream::default());
        let mut out = vec![0.0; 512];
        let mut tail: Vec<f32> = Vec::new();
        let blocks = 48_000 * 60 / 256;                       // a minute
        for b in 0..blocks {
            let t = (b + 1) as f64 * 256.0 / 48_000.0;
            // Sender: whole bursts every 25 ms of its own time.
            let due = ((t * sender_rate / 1200.0).floor() * 1200.0) as u32;
            while sent + 192 <= due {
                let s: Vec<f32> = (0..192).flat_map(|i| { let x = (2.0 * std::f64::consts::PI * 1000.0 * (sent + i) as f64 / in_rate as f64).sin() as f32 * 0.5; [x, x] }).collect();
                if lose_every == 0 || seq as usize % lose_every != 7 {
                    push_packet(&packet(seq, sent, &s), &mut next_ts, &mut tx, &stats);
                }
                sent += 192; seq = seq.wrapping_add(1);
            }
            r.pull(&mut out, 256);
            if b > blocks - 200 { tail.extend(out.iter().step_by(2)); }
        }
        // A click shows as a jump in the sine's second difference (x[n-1] + x[n+1] = 2 cos(w) x[n]).
        let k = (2.0 * std::f32::consts::PI * 1000.0 / 48_000.0).cos();
        let worst = tail.windows(3).map(|w| (w[0] + w[2] - 2.0 * k * w[1]).abs()).fold(0.0f32, f32::max);
        let s = Stats { packets: AtomicU64::new(stats.packets.load(Ordering::Relaxed)), lost: AtomicU64::new(stats.lost.load(Ordering::Relaxed)), underruns: AtomicU64::new(stats.underruns.load(Ordering::Relaxed)) };
        (s, r.ratio(), worst, r.queued())
    }

    #[test]
    fn follows_a_fast_sender_without_underruns() {
        let (s, ratio, worst, q) = run(300.0, 0);
        assert!(s.underruns.load(Ordering::Relaxed) <= 1, "underruns {}", s.underruns.load(Ordering::Relaxed));
        assert!((ratio - 1.0003).abs() < 50e-6, "ratio {ratio}");
        assert!(worst < 0.01, "a click: {worst}");
        assert!(q > 480 && q < 4800, "queue {q}");
    }

    #[test]
    fn follows_a_slow_sender_without_underruns() {
        let (s, ratio, worst, _) = run(-300.0, 0);
        assert!(s.underruns.load(Ordering::Relaxed) <= 1, "underruns {}", s.underruns.load(Ordering::Relaxed));
        assert!((ratio - 0.9997).abs() < 50e-6, "ratio {ratio}");
        assert!(worst < 0.01, "a click: {worst}");
    }

    #[test]
    fn a_44k1_player_plays_into_a_48k_engine_without_underruns() {
        let (s, ratio, worst, _) = run_at(44_100, 100.0, 0);
        assert!(s.underruns.load(Ordering::Relaxed) <= 1, "underruns {}", s.underruns.load(Ordering::Relaxed));
        assert!((ratio - 0.91875 * 1.0001).abs() < 50e-6, "ratio {ratio}");
        assert!(worst < 0.02, "a click: {worst}");
    }

    #[test]
    fn a_lost_packet_is_silence_in_its_place() {
        let (s, _, _, _) = run(0.0, 500);
        assert!(s.lost.load(Ordering::Relaxed) >= 192 * 10, "lost {}", s.lost.load(Ordering::Relaxed));
        assert!(s.underruns.load(Ordering::Relaxed) <= 1);
    }

    /// Frames queued after pushing `packets` 192-frame packets of 0.5 from
    /// timestamp `ts`, SSRC `ssrc`, into `st`.
    fn push_run(st: &mut Stream, tx: &mut rtrb::Producer<f32>, stats: &Stats, ts: u32, ssrc: u32, packets: u32) -> bool {
        let mut restarted = false;
        for i in 0..packets {
            let mut p = packet(i as u16, ts.wrapping_add(i * 192), &[0.5; 384]);
            p[8..12].copy_from_slice(&ssrc.to_be_bytes());
            restarted |= push_packet(&p, st, tx, stats);
        }
        restarted
    }

    #[test]
    fn a_restarted_sender_is_followed_whatever_its_new_timestamp() {
        // A player reboots: a new SSRC and a timestamp far behind the old one.
        let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(48_000 * 4);
        let stats = Stats::default();
        let mut st = Stream::default();
        assert!(!push_run(&mut st, &mut tx, &stats, 3_000_000_000, 7, 10));
        assert!(push_run(&mut st, &mut tx, &stats, 1_000, 8, 10), "a new SSRC is a new stream");
        assert_eq!(rx.slots(), 2 * 192 * 20, "both runs queued");
        // The same SSRC, timestamps a second back (the sender's clock reset): followed too.
        assert!(push_run(&mut st, &mut tx, &stats, (1_000u32 + 10 * 192).wrapping_sub(48_000), 8, 10));
        assert_eq!(rx.slots(), 2 * 192 * 30);
    }

    #[test]
    fn a_packet_a_little_late_is_still_dropped() {
        let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(48_000 * 4);
        let stats = Stats::default();
        let mut st = Stream::default();
        push_run(&mut st, &mut tx, &stats, 10_000, 1, 10);
        assert!(!push_run(&mut st, &mut tx, &stats, 10_000 + 5 * 192, 1, 1), "a repeat is not a restart");
        assert_eq!(rx.slots(), 2 * 192 * 10, "and is not queued");
    }

    #[test]
    fn a_silent_sender_gives_up_its_port() {
        let (a, b): (std::net::IpAddr, std::net::IpAddr) = ("192.168.68.66".parse().unwrap(), "192.168.68.70".parse().unwrap());
        let t0 = std::time::Instant::now();
        let mut g = SenderGate::new();
        assert_eq!(g.check(a, t0), Gate::First);
        assert_eq!(g.check(b, t0 + std::time::Duration::from_millis(100)), Gate::Other(a), "two at once: the first keeps it");
        assert_eq!(g.check(a, t0 + std::time::Duration::from_millis(500)), Gate::Same);
        assert_eq!(g.check(b, t0 + std::time::Duration::from_millis(1600)), Gate::Switched(a), "a quiet for 1.1 s: b takes it");
        assert_eq!(g.check(a, t0 + std::time::Duration::from_millis(1700)), Gate::Other(b));
    }

    #[test]
    fn l24_decodes_full_scale_and_sign() {
        assert_eq!(l24(&[0x80, 0, 0]), -1.0);
        assert!((l24(&[0x7F, 0xFF, 0xFF]) - 1.0).abs() < 1e-6);
        assert_eq!(l24(&[0, 0, 0]), 0.0);
    }
}

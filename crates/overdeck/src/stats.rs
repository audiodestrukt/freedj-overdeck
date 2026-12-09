//! How the audio callback is keeping up: the latency bench's numbers
//! (docs/plans/11-real-deck-tests.md, test 1).
//!
//! Each callback is timed against its budget (its frames / rate: a device
//! that won't take the configured block calls back with its own size).  A
//! callback that takes longer than its budget is a miss even if the backend
//! reports nothing.  A gap is the device running dry: the wall clock getting
//! half a callback ahead of the audio handed over.  Lateness is summed (an
//! early callback pays back a late one), since a device that picks its own
//! sizes calls back unevenly (an underrun the backend may or may not report); backend errors are
//! counted too.  The audio thread only does relaxed atomic adds.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Callback time as a share of the budget, in 1 % buckets up to 255 %.
const BUCKETS: usize = 256;

pub struct Stats {
    rate: u64,
    /// The last callback's budget, for the report.
    budget_ns: AtomicU64,
    callbacks: AtomicU64,
    /// Callbacks that took longer than their budget.
    over: AtomicU64,
    /// The device ran dry: the time between callbacks, summed, outran the audio by half a callback.
    gaps: AtomicU64,
    /// Errors the backend reported.
    errors: AtomicU64,
    worst_ns: AtomicU64,
    latency_us: AtomicU64,
    hist: [AtomicU64; BUCKETS],
}

/// The audio thread's side: when the last callback started, its budget, and
/// how far behind the audio the wall clock has run (ns), leaking away so the
/// two clocks' drift can't add up to a gap.
pub struct Timer { last: Option<(Instant, u64)>, behind: f64, trace: u32, seen: u32 }

impl Stats {
    pub fn new(block: u32, rate: u32) -> Stats {
        Stats {
            rate: u64::from(rate),
            budget_ns: AtomicU64::new(u64::from(block) * 1_000_000_000 / u64::from(rate)),
            callbacks: AtomicU64::new(0), over: AtomicU64::new(0), gaps: AtomicU64::new(0),
            errors: AtomicU64::new(0), worst_ns: AtomicU64::new(0), latency_us: AtomicU64::new(0),
            hist: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    pub fn timer() -> Timer {
        let trace = std::env::var("OVERDECK_TRACE_CALLBACKS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        Timer { last: None, behind: 0.0, trace, seen: 0 }
    }

/// Call at the start of a callback of `frames`; returns what [`Stats::end`] takes.
    pub fn begin(&self, t: &mut Timer, latency_us: i64, frames: usize) -> (Instant, u64) {
        self.begin_at(t, latency_us, frames, Instant::now())
    }

    fn begin_at(&self, t: &mut Timer, latency_us: i64, frames: usize, now: Instant) -> (Instant, u64) {
        let budget = frames as u64 * 1_000_000_000 / self.rate.max(1);
        if let Some((last, last_budget)) = t.last {
            let waited = now.duration_since(last).as_nanos() as f64;
            if t.trace > 0 {   // OVERDECK_TRACE_CALLBACKS=N: the first N, to see how a device calls back
                t.trace -= 1;
                log::info!("callback: {frames} frames ({:.2} ms of audio), {:.2} ms after the last", budget as f64 / 1e6, waited / 1e6);
            }
            // A device that calls back late asks for what it used meanwhile
            // (the R36S: 42.7 ms, then 2048 frames), so the wait is
            // measured against this callback's audio, not the last one's.
            t.behind = (0.98 * t.behind + waited - budget as f64).max(0.0);
            // The first few fill the device's buffer at its own pace (the
            // R36S: ~1600 frames 57 ms in): not a gap.
            t.seen += 1;
            if t.seen <= 4 { t.behind = 0.0; }
            if t.behind > budget.max(last_budget) as f64 / 2.0 { self.gaps.fetch_add(1, Ordering::Relaxed); t.behind = 0.0; }
        }
        t.last = Some((now, budget));
        self.budget_ns.store(budget, Ordering::Relaxed);
        self.latency_us.store(latency_us.max(0) as u64, Ordering::Relaxed);
        (now, budget)
    }

    pub fn end(&self, (start, budget): (Instant, u64)) {
        let ns = start.elapsed().as_nanos() as u64;
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        if ns > budget { self.over.fetch_add(1, Ordering::Relaxed); }
        self.worst_ns.fetch_max(ns, Ordering::Relaxed);
        let b = ((ns * 100) / budget.max(1)).min(BUCKETS as u64 - 1) as usize;
        self.hist[b].fetch_add(1, Ordering::Relaxed);
    }

    pub fn error(&self) { self.errors.fetch_add(1, Ordering::Relaxed); }

    /// A snapshot (main thread).
    pub fn read(&self) -> Snapshot {
        let hist: Vec<u64> = self.hist.iter().map(|h| h.load(Ordering::Relaxed)).collect();
        Snapshot {
            budget_ms: self.budget_ns.load(Ordering::Relaxed) as f64 / 1e6,
            callbacks: self.callbacks.load(Ordering::Relaxed),
            over: self.over.load(Ordering::Relaxed),
            gaps: self.gaps.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
            worst_ms: self.worst_ns.load(Ordering::Relaxed) as f64 / 1e6,
            latency_ms: self.latency_us.load(Ordering::Relaxed) as f64 / 1e3,
            p50: percentile(&hist, 0.50),
            p99: percentile(&hist, 0.99),
        }
    }
}

/// The bucket (a % of the budget) under which `q` of the callbacks fall.
fn percentile(hist: &[u64], q: f64) -> u32 {
    let n: u64 = hist.iter().sum();
    if n == 0 { return 0; }
    let want = (n as f64 * q).ceil() as u64;
    let mut seen = 0;
    for (i, c) in hist.iter().enumerate() {
        seen += c;
        if seen >= want { return i as u32 + 1; }
    }
    hist.len() as u32
}

#[derive(Debug, Clone, Copy)]
pub struct Snapshot {
    pub budget_ms: f64,
    pub callbacks: u64,
    pub over: u64,
    pub gaps: u64,
    pub errors: u64,
    pub worst_ms: f64,
    pub latency_ms: f64,
    /// Callback time, as a % of the budget.
    pub p50: u32,
    pub p99: u32,
}

impl std::fmt::Display for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} callbacks of {:.2} ms: p50 {}%, p99 {}%, worst {:.2} ms; over budget {}, gaps {}, backend errors {}; output latency {:.1} ms",
            self.callbacks, self.budget_ms, self.p50, self.p99, self.worst_ms, self.over, self.gaps, self.errors, self.latency_ms)
    }
}

impl Snapshot {
    /// Clean: nothing late, nothing dropped.
    pub fn clean(&self) -> bool { self.over == 0 && self.gaps == 0 && self.errors == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_callback_counts_as_over_budget_and_lands_in_the_tail() {
        let s = Stats::new(48, 48_000); // a 1 ms budget
        let mut t = Stats::timer();
        for _ in 0..99 { let a = s.begin(&mut t, 0, 48); s.end(a); }
        let a = s.begin(&mut t, 5_000, 48);
        std::thread::sleep(std::time::Duration::from_millis(3));
        s.end(a);
        let r = s.read();
        assert_eq!(r.callbacks, 100);
        assert_eq!(r.over, 1);
        assert!(r.worst_ms >= 3.0);
        assert!(r.p50 <= 10, "{r}");
        assert!((r.latency_ms - 5.0).abs() < 1e-9);
        assert!(!r.clean());
    }

    #[test]
    fn uneven_callbacks_are_not_gaps_but_a_stall_is() {
        // The R36S's ALSA: mostly 1024 frames every 21.3 ms, and now and
        // then a callback 42.7 ms late that asks for 2048, what it used.
        let s = Stats::new(256, 48_000);
        let mut t = Stats::timer();
        let mut now = Instant::now();
        let ms = |m: f64| std::time::Duration::from_secs_f64(m / 1000.0);
        for i in 0..200 {
            let frames = if i % 7 == 3 { 2048 } else { 1024 };
            now += ms(frames as f64 / 48.0 + if i % 2 == 0 { 0.05 } else { -0.05 });
            let a = s.begin_at(&mut t, 0, frames, now); s.end(a);
        }
        assert_eq!(s.read().gaps, 0);
        // Then nothing for 100 ms after a 1024-frame callback: the device ran dry.
        let a = s.begin_at(&mut t, 0, 1024, now); s.end(a);
        now += ms(100.0);
        let a = s.begin_at(&mut t, 0, 1024, now); s.end(a);
        assert_eq!(s.read().gaps, 1);
    }

    #[test]
    fn percentiles_read_the_histogram() {
        let mut h = vec![0u64; BUCKETS];
        h[10] = 90; h[50] = 9; h[200] = 1;
        assert_eq!(percentile(&h, 0.5), 11);
        assert_eq!(percentile(&h, 0.99), 51);
        assert_eq!(percentile(&h, 1.0), 201);
    }
}

//! How the audio callback is keeping up: the latency bench's numbers
//! (docs/plans/11-real-deck-tests.md, test 1).
//!
//! Each callback is timed against its budget (block / rate).  A callback
//! that takes longer than its budget is a miss even if the backend reports
//! nothing; a gap between callbacks well over a block means the device ran
//! dry (an underrun the backend may or may not report); backend errors are
//! counted too.  The audio thread only does relaxed atomic adds.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Callback time as a share of the budget, in 1 % buckets up to 255 %.
const BUCKETS: usize = 256;

pub struct Stats {
    budget_ns: u64,
    callbacks: AtomicU64,
    /// Callbacks that took longer than their budget.
    over: AtomicU64,
    /// Gaps between callbacks over 1.5 blocks: the device ran dry.
    gaps: AtomicU64,
    /// Errors the backend reported.
    errors: AtomicU64,
    worst_ns: AtomicU64,
    latency_us: AtomicU64,
    hist: [AtomicU64; BUCKETS],
}

/// The audio thread's side: when the last callback started.
pub struct Timer { last: Option<Instant> }

impl Stats {
    pub fn new(block: u32, rate: u32) -> Stats {
        Stats {
            budget_ns: u64::from(block) * 1_000_000_000 / u64::from(rate),
            callbacks: AtomicU64::new(0), over: AtomicU64::new(0), gaps: AtomicU64::new(0),
            errors: AtomicU64::new(0), worst_ns: AtomicU64::new(0), latency_us: AtomicU64::new(0),
            hist: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    pub fn timer() -> Timer { Timer { last: None } }

    /// Call at the start of a callback; returns its start for [`Stats::end`].
    pub fn begin(&self, t: &mut Timer, latency_us: i64) -> Instant {
        let now = Instant::now();
        if let Some(last) = t.last {
            if now.duration_since(last).as_nanos() as u64 > self.budget_ns * 3 / 2 { self.gaps.fetch_add(1, Ordering::Relaxed); }
        }
        t.last = Some(now);
        self.latency_us.store(latency_us.max(0) as u64, Ordering::Relaxed);
        now
    }

    pub fn end(&self, start: Instant) {
        let ns = start.elapsed().as_nanos() as u64;
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        if ns > self.budget_ns { self.over.fetch_add(1, Ordering::Relaxed); }
        self.worst_ns.fetch_max(ns, Ordering::Relaxed);
        let b = ((ns * 100) / self.budget_ns.max(1)).min(BUCKETS as u64 - 1) as usize;
        self.hist[b].fetch_add(1, Ordering::Relaxed);
    }

    pub fn error(&self) { self.errors.fetch_add(1, Ordering::Relaxed); }

    /// A snapshot (main thread).
    pub fn read(&self) -> Snapshot {
        let hist: Vec<u64> = self.hist.iter().map(|h| h.load(Ordering::Relaxed)).collect();
        Snapshot {
            budget_ms: self.budget_ns as f64 / 1e6,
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
        for _ in 0..99 { let a = s.begin(&mut t, 0); s.end(a); }
        let a = s.begin(&mut t, 5_000);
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
    fn percentiles_read_the_histogram() {
        let mut h = vec![0u64; BUCKETS];
        h[10] = 90; h[50] = 9; h[200] = 1;
        assert_eq!(percentile(&h, 0.5), 11);
        assert_eq!(percentile(&h, 0.99), 51);
        assert_eq!(percentile(&h, 1.0), 201);
    }
}

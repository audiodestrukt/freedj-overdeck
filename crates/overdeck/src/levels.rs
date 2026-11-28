//! Meters: the peak of every deck (after its inserts, as the mixer gets
//! it), the master and the phones, since the screen last looked.
//!
//! Measured by the host, not the mixer plugin, so they work with any mixer
//! (docs/plans/02-mixer.md step 2).  The audio thread keeps the largest
//! peak it has seen in an atomic; the main thread takes it and resets it.
//! A non-negative f32's bits order as its value does, so `fetch_max` on the
//! bits is a max of the levels.

use std::sync::atomic::{AtomicU32, Ordering};

pub struct Levels {
    decks: Vec<AtomicU32>,
    /// Master L, R, then phones L, R.
    bus: [AtomicU32; 4],
}

/// One look at the meters (main thread).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Reading {
    /// Each deck's channel, in deck order.
    #[serde(rename = "chans")]
    pub decks: Vec<f32>,
    pub master: [f32; 2],
    pub phones: [f32; 2],
}

fn peak(x: &[f32]) -> f32 { x.iter().fold(0.0f32, |m, v| m.max(v.abs())) }

impl Levels {
    pub fn new(decks: usize) -> Levels {
        Levels { decks: (0..decks).map(|_| AtomicU32::new(0)).collect(), bus: Default::default() }
    }

    fn put(a: &AtomicU32, l: &[f32], r: &[f32]) {
        let p = peak(l).max(peak(r));
        if p.is_finite() { a.fetch_max(p.to_bits(), Ordering::Relaxed); }
    }

    /// Audio thread.
    pub fn deck(&self, i: usize, l: &[f32], r: &[f32]) {
        if let Some(a) = self.decks.get(i) { Self::put(a, l, r); }
    }
    pub fn master(&self, l: &[f32], r: &[f32]) { Self::put(&self.bus[0], l, l); Self::put(&self.bus[1], r, r); }
    pub fn phones(&self, l: &[f32], r: &[f32]) { Self::put(&self.bus[2], l, l); Self::put(&self.bus[3], r, r); }

    /// The peaks since the last call, and reset them (main thread).
    pub fn take(&self) -> Reading {
        let t = |a: &AtomicU32| f32::from_bits(a.swap(0, Ordering::Relaxed));
        Reading {
            decks: self.decks.iter().map(t).collect(),
            master: [t(&self.bus[0]), t(&self.bus[1])],
            phones: [t(&self.bus[2]), t(&self.bus[3])],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meter_holds_the_loudest_peak_until_read() {
        let m = Levels::new(2);
        m.deck(1, &[0.2, -0.7], &[0.1, 0.3]);
        m.deck(1, &[0.4], &[0.5]);
        m.master(&[0.9], &[-0.25]);
        let r = m.take();
        assert_eq!(r.decks, vec![0.0, 0.7]);
        assert_eq!(r.master, [0.9, 0.25]);
        assert_eq!(m.take().decks, vec![0.0, 0.0], "reading resets it");
    }
}

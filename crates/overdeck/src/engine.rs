//! The audio side: every deck's processor, run block by block, then its
//! inserts (effect plugins, in order), then the mixer (if there is one) fed
//! with the decks' outputs, all routed to device channels.  Runs on the audio thread (a cpal callback, or the render
//! loop); takes parameter events from the main thread through one lock-free
//! ring per plugin, so it never waits on anything.

use clap_host::{ParamEvent, Processor};

pub struct Route {
    pub out: [usize; 2],
    pub gain: f32,
}

/// The mixer stage: its processor, which deck feeds each of its input
/// ports, and where its output goes.
pub struct MixerStage {
    pub proc: Processor,
    pub inputs: Vec<usize>,
    /// The mixer's input ports: it gets exactly this many, the ones no deck
    /// feeds silent (some plugins read every port they declare).
    pub ports: usize,
    pub route: Route,
    /// Where its second output (Phones) goes, if anywhere.
    pub phones: Option<Route>,
}

/// An effect after a deck: its processor and how many input ports it has
/// (the deck's signal on the first, silence on the rest).
pub struct Insert {
    pub proc: Processor,
    pub ports: usize,
}

/// Where the device's input comes from, interleaved, `channels` wide.
pub enum Input {
    /// A live input stream's callback pushes into the ring (`input.rs`).
    Live { rx: rtrb::Consumer<f32>, channels: usize },
    /// `overdeck render`: a file, looped.
    File { samples: Vec<f32>, channels: usize, pos: usize },
    /// `net_input`: RTP streams, each resampled to this clock
    /// (`net_in.rs`); stream k is channels 2k, 2k+1.  `scratch`: one
    /// stream's block, before it is spread into place.
    Net { rx: Vec<crate::net_in::Receiver>, scratch: Vec<f32> },
}

impl Input {
    /// Interleaved channels.
    pub fn channels(&self) -> usize {
        match self { Input::Live { channels, .. } | Input::File { channels, .. } => *channels, Input::Net { rx, .. } => 2 * rx.len() }
    }
}

/// A deck's audio input ports: how many it declares (it gets exactly that
/// many, silent unless fed) and the device input channels on the first.
#[derive(Clone, Copy, Default)]
pub struct DeckInput {
    pub ports: usize,
    pub from: Option<[usize; 2]>,
    /// Heard on the deck's channel too: a FOLLOW deck's input is the real
    /// player it mirrors (the deck itself plays nothing).
    pub play: bool,
}

/// Each deck's low / mid / high level, a column per ~10 ms: the screen's
/// scrolling waveforms are drawn from what the decks actually play.
pub type Bands = [f32; 3];

/// Splits a deck's output into three bands (one-pole filters: a picture,
/// not a crossover) and sums each band's level over a column.
struct BandMeter { lp: f32, lp2: f32, hp_x: f32, hp_y: f32, acc: [f32; 3], n: u32, k_lo: f32, k_hi: f32, per: u32 }

impl BandMeter {
    fn new(rate: f32) -> BandMeter {
        let k = |hz: f32| 1.0 - (-2.0 * std::f32::consts::PI * hz / rate).exp();
        BandMeter { lp: 0.0, lp2: 0.0, hp_x: 0.0, hp_y: 0.0, acc: [0.0; 3], n: 0, k_lo: k(200.0), k_hi: (-2.0 * std::f32::consts::PI * 2500.0 / rate).exp(), per: (rate / 100.0) as u32 }
    }
    fn run(&mut self, l: &[f32], r: &[f32], tx: &mut rtrb::Producer<Bands>) {
        for (a, b) in l.iter().zip(r) {
            let x = 0.5 * (a + b);
            self.lp += self.k_lo * (x - self.lp);
            self.lp2 += self.k_lo * (self.lp - self.lp2);
            let hy = self.k_hi * (self.hp_y + x - self.hp_x);   // one-pole high-pass
            self.hp_x = x;
            self.hp_y = hy;
            let mid = x - self.lp2 - hy;
            self.acc[0] += self.lp2.abs();
            self.acc[1] += mid.abs();
            self.acc[2] += hy.abs();
            self.n += 1;
            if self.n >= self.per {
                let n = self.n as f32;
                let _ = tx.push([self.acc[0] / n, self.acc[1] / n, self.acc[2] / n]);   // full: the screen is behind; drop
                self.acc = [0.0; 3];
                self.n = 0;
            }
        }
    }
}

pub struct Engine {
    /// The host's clock: every plugin's transport, each block.
    clock: crate::clock::Clock,
    procs: Vec<Processor>,
    /// Each deck's inserts, and the event ring of each.
    inserts: Vec<Vec<(Insert, usize)>>,
    silence: Vec<f32>,
    scratch: (Vec<f32>, Vec<f32>),
    meters: Vec<(BandMeter, rtrb::Producer<Bands>)>,
    /// A deck's own route to the device (None: it only feeds the mixer).
    routes: Vec<Option<Route>>,
    mixer: Option<MixerStage>,
    /// One ring per deck, then the mixer's, then each insert's (deck by deck).
    rx: Vec<rtrb::Consumer<ParamEvent>>,
    channels: usize,
    ev: Vec<ParamEvent>,
    /// Each deck's last block (stems, meters, the mixer's inputs).
    pub last: Vec<(Vec<f32>, Vec<f32>)>,
    /// The mixer's last block.
    pub mix: (Vec<f32>, Vec<f32>),
    /// Each deck's input ports, and the block of input each one reads.
    deck_in: Vec<DeckInput>,
    in_bufs: Vec<(Vec<f32>, Vec<f32>)>,
    input: Option<Input>,
    /// One block of the device's input, interleaved.
    in_block: Vec<f32>,
    /// Frames rendered so far.
    frame: u64,
    /// `render` only (it allocates): every event a deck took, and the frame
    /// it took it at, for measuring how long a deck takes to answer.
    pub probe: Option<Vec<(usize, u64, ParamEvent)>>,
    /// Peaks for the meters (the main thread reads them).
    levels: std::sync::Arc<crate::levels::Levels>,
}

/// The main thread's end: push events to a plugin (decks 0.., then the
/// mixer, then the inserts: see [`ring_of_insert`]).
pub struct Sender(pub Vec<rtrb::Producer<ParamEvent>>);

impl Sender {
    pub fn send(&mut self, target: usize, e: ParamEvent) {
        if let Some(tx) = self.0.get_mut(target) {
            if tx.push(e).is_err() { log::warn!("engine: plugin {target}'s event ring is full; dropped an event"); }
        }
    }
}

/// The event ring of deck `d`'s insert `k`, given how many inserts each deck has.
pub fn ring_of_insert(counts: &[usize], has_mixer: bool, d: usize, k: usize) -> usize {
    counts.len() + usize::from(has_mixer) + counts[..d].iter().sum::<usize>() + k
}

impl Engine {
    /// The engine, the main thread's sender, and each deck's band columns.
    pub fn new(clock: crate::clock::Clock, procs: Vec<Processor>, inserts: Vec<Vec<Insert>>, routes: Vec<Option<Route>>, mixer: Option<MixerStage>, channels: usize, max_block: usize, rate: u32) -> (Engine, Sender, Vec<rtrb::Consumer<Bands>>) {
        let n = procs.len();
        let counts: Vec<usize> = inserts.iter().map(Vec::len).collect();
        let has_mixer = mixer.is_some();
        let inserts: Vec<Vec<(Insert, usize)>> = inserts.into_iter().enumerate()
            .map(|(d, v)| v.into_iter().enumerate().map(|(k, ins)| (ins, ring_of_insert(&counts, has_mixer, d, k))).collect())
            .collect();
        let (meters, bands): (Vec<_>, Vec<_>) = (0..n).map(|_| {
            let (tx, rx) = rtrb::RingBuffer::new(512);
            ((BandMeter::new(rate as f32), tx), rx)
        }).unzip();
        let rings = n + usize::from(has_mixer) + counts.iter().sum::<usize>();
        let (tx, rx): (Vec<_>, Vec<_>) = (0..rings).map(|_| rtrb::RingBuffer::new(1024)).unzip();
        (Engine {
            clock, procs, inserts, meters, routes, mixer, rx, channels,
            silence: vec![0.0; max_block],
            scratch: (vec![0.0; max_block], vec![0.0; max_block]),
            ev: Vec::with_capacity(256),
            last: (0..n).map(|_| (vec![0.0; max_block], vec![0.0; max_block])).collect(),
            mix: (vec![0.0; max_block], vec![0.0; max_block]),
            deck_in: vec![DeckInput::default(); n],
            in_bufs: (0..n).map(|_| (vec![0.0; max_block], vec![0.0; max_block])).collect(),
            input: None,
            in_block: Vec::new(),
            frame: 0,
            probe: None,
            levels: std::sync::Arc::new(crate::levels::Levels::new(n)),
        }, Sender(tx), bands)
    }

    pub fn channels(&self) -> usize { self.channels }

    /// The meters, for the main thread.
    pub fn levels(&self) -> std::sync::Arc<crate::levels::Levels> { std::sync::Arc::clone(&self.levels) }

    /// Each deck's input ports and what feeds them (main thread, before the
    /// engine starts).
    pub fn set_deck_inputs(&mut self, v: Vec<DeckInput>) {
        for (d, i) in self.deck_in.iter_mut().zip(v) { *d = i; }
    }

    /// The device's input (main thread, before the engine starts).
    pub fn set_input(&mut self, input: Input, max_block: usize) {
        let ch = input.channels();
        self.in_block = vec![0.0; max_block * ch];
        let mut input = input;
        if let Input::Net { scratch, .. } = &mut input { *scratch = vec![0.0; max_block * 2]; }
        self.input = Some(input);
    }

    /// One block of the device's input into `in_block`, then each fed
    /// deck's pair out of it.  A live ring short of a block plays silence
    /// for what's missing; one holding more than a few blocks drops the
    /// oldest, so the input's latency stays bounded.
    fn read_input(&mut self, frames: usize) {
        let Some(input) = &mut self.input else { return };
        let ch = input.channels().max(1);
        let want = frames * ch;
        if self.in_block.len() < want { self.in_block.resize(want, 0.0); }   // a device breaking its block size: once
        let blk = &mut self.in_block[..want];
        match input {
            Input::Live { rx, .. } => {
                // Keep at most a few blocks queued: drop the oldest beyond.
                let queued = rx.slots();
                let excess = queued.saturating_sub(want * 4);
                let excess = excess - excess % ch;
                if excess > 0 { if let Ok(c) = rx.read_chunk(excess) { c.commit_all(); } }
                let got = rx.slots().min(want);
                let got = got - got % ch;
                if let Ok(c) = rx.read_chunk(got) {
                    let (a, b) = c.as_slices();
                    blk[..a.len()].copy_from_slice(a);
                    blk[a.len()..a.len() + b.len()].copy_from_slice(b);
                    c.commit_all();
                }
                blk[got..].fill(0.0);
            }
            Input::Net { rx, scratch } => {
                if scratch.len() < frames * 2 { scratch.resize(frames * 2, 0.0); }   // a device breaking its block size: once
                for (k, r) in rx.iter_mut().enumerate() {
                    r.pull(scratch, frames);
                    for f in 0..frames {
                        blk[f * ch + 2 * k] = scratch[f * 2];
                        blk[f * ch + 2 * k + 1] = scratch[f * 2 + 1];
                    }
                }
            }
            Input::File { samples, pos, .. } => {
                for v in blk.iter_mut() {
                    *v = if samples.is_empty() { 0.0 } else { let x = samples[*pos]; *pos = (*pos + 1) % samples.len(); x };
                }
            }
        }
        for (d, (l, r)) in self.deck_in.iter().zip(self.in_bufs.iter_mut()) {
            let Some([a, b]) = d.from else { continue };
            if l.len() < frames { l.resize(frames, 0.0); r.resize(frames, 0.0); }
            for f in 0..frames {
                l[f] = if a < ch { blk[f * ch + a] } else { 0.0 };
                r[f] = if b < ch { blk[f * ch + b] } else { 0.0 };
            }
        }
    }

    fn events(&mut self, ring: usize) {
        self.ev.clear();
        while let Ok(e) = self.rx[ring].pop() { self.ev.push(e); }
    }

    /// Fill `out` (interleaved, `channels` wide) with one block, heard
    /// `latency_us` from now (the clock's beat is the beat when it's heard).
    pub fn render(&mut self, out: &mut [f32], latency_us: i64) {
        out.fill(0.0);
        let frames = out.len() / self.channels;
        let t = Some(self.clock.tick(frames, latency_us));
        for p in self.procs.iter_mut().chain(self.inserts.iter_mut().flatten().map(|(i, _)| &mut i.proc)).chain(self.mixer.iter_mut().map(|m| &mut m.proc)) {
            p.set_transport(t);
        }
        for (l, r) in self.last.iter_mut().chain([&mut self.mix, &mut self.scratch]) {
            if l.len() < frames { l.resize(frames, 0.0); r.resize(frames, 0.0); }   // a device breaking its block size: once
        }
        if self.silence.len() < frames { self.silence.resize(frames, 0.0); }
        self.read_input(frames);
        for i in 0..self.procs.len() {
            self.events(i);
            if let Some(p) = &mut self.probe { p.extend(self.ev.iter().map(|e| (i, self.frame, *e))); }
            let (l, r) = &mut self.last[i];
            let (l, r) = (&mut l[..frames], &mut r[..frames]);
            // Its input ports: exactly as many as it declares (nih-plug's
            // decks read their main input in place), the first fed from the
            // device's input if the deck has `input = [a, b]`.
            let z = &self.silence[..frames];
            let mut ins: [[&[f32]; 2]; clap_host::MAX_INPUTS] = [[z, z]; clap_host::MAX_INPUTS];
            let di = self.deck_in[i];
            if di.from.is_some() && self.input.is_some() {
                ins[0] = [&self.in_bufs[i].0[..frames], &self.in_bufs[i].1[..frames]];
            }
            let ports = di.ports.min(clap_host::MAX_INPUTS);
            if let Err(e) = self.procs[i].process_with_inputs(&ins[..ports], l, r, &self.ev) {
                log::error!("engine: deck {i}: {e:#}");
                l.fill(0.0);
                r.fill(0.0);
            }
            // The inserts, in order: each takes the signal so far and replaces it.
            for k in 0..self.inserts[i].len() {
                let ring = self.inserts[i][k].1;
                self.ev.clear();
                while let Ok(e) = self.rx[ring].pop() { self.ev.push(e); }
                let (sl, sr) = (&mut self.scratch.0[..frames], &mut self.scratch.1[..frames]);
                sl.copy_from_slice(l);
                sr.copy_from_slice(r);
                let z = &self.silence[..frames];
                let mut ins: [[&[f32]; 2]; clap_host::MAX_INPUTS] = [[z, z]; clap_host::MAX_INPUTS];
                ins[0] = [sl, sr];
                let (fx, _) = &mut self.inserts[i][k];
                let ports = fx.ports.clamp(1, clap_host::MAX_INPUTS);
                if let Err(e) = fx.proc.process_with_inputs(&ins[..ports], l, r, &self.ev) {
                    log::error!("engine: deck {i} fx {k}: {e:#}");
                    l.copy_from_slice(&self.scratch.0[..frames]);   // bypass it
                    r.copy_from_slice(&self.scratch.1[..frames]);
                }
            }
            if di.play && self.input.is_some() {
                let (il, ir) = &self.in_bufs[i];
                for f in 0..frames { l[f] += il[f]; r[f] += ir[f]; }
            }
            if let Some(route) = &self.routes[i] { add(out, self.channels, route, l, r); }
            let (m, tx) = &mut self.meters[i];
            m.run(l, r, tx);
            self.levels.deck(i, l, r);
        }
        if self.mixer.is_some() {
            self.events(self.procs.len());
            let m = self.mixer.as_mut().unwrap();
            let z = &self.silence[..frames];
            let mut ins: [[&[f32]; 2]; clap_host::MAX_INPUTS] = [[z, z]; clap_host::MAX_INPUTS];
            let n = m.ports.max(m.inputs.len()).min(clap_host::MAX_INPUTS);
            for (slot, &d) in ins.iter_mut().zip(&m.inputs) {
                *slot = [&self.last[d].0[..frames], &self.last[d].1[..frames]];
            }
            let (l, r) = (&mut self.mix.0[..frames], &mut self.mix.1[..frames]);
            if let Err(e) = m.proc.process_with_inputs(&ins[..n], l, r, &self.ev) {
                log::error!("engine: mixer: {e:#}");
                l.fill(0.0);
                r.fill(0.0);
            }
            add(out, self.channels, &m.route, l, r);
            self.levels.master(l, r);
            if let Some((pl, pr)) = m.proc.output(1) {
                self.levels.phones(&pl[..frames], &pr[..frames]);
                if let Some(route) = &m.phones { add(out, self.channels, route, &pl[..frames], &pr[..frames]); }
            }
        } else if self.channels >= 2 {
            // No mixer: the device's first pair is the master.
            for f in 0..frames {
                let (l, r) = (out[f * self.channels], out[f * self.channels + 1]);
                self.scratch.0[f] = l;
                self.scratch.1[f] = r;
            }
            self.levels.master(&self.scratch.0[..frames], &self.scratch.1[..frames]);
        }
        self.frame += frames as u64;
    }
}

fn add(out: &mut [f32], channels: usize, route: &Route, l: &[f32], r: &[f32]) {
    for f in 0..l.len() {
        out[f * channels + route.out[0]] += l[f] * route.gain;
        out[f * channels + route.out[1]] += r[f] * route.gain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net_in::Receiver;
    use std::sync::Arc;

    /// A receiver with `frames` frames of (l, r) already queued.
    fn queued(l: f32, r: f32, frames: usize) -> Receiver {
        let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(frames * 2 + 16);
        for _ in 0..frames { tx.push(l).unwrap(); tx.push(r).unwrap(); }
        Receiver::new(rx, 48_000, 48_000, 1.0, Arc::new(crate::net_in::Stats::default()))
    }

    /// Two network streams: the first on channels 0 and 1, the second on 2 and 3.
    #[test]
    fn net_streams_land_on_their_own_channels() {
        let (clock, _) = crate::clock::Clock::new(&crate::clock::ClockCfg::default(), 48_000);
        let (mut eng, _, _) = Engine::new(clock, vec![], vec![], vec![], None, 2, 64, 48_000);
        eng.set_input(Input::Net { rx: vec![queued(0.1, 0.2, 4800), queued(0.3, 0.4, 4800)], scratch: Vec::new() }, 64);
        assert_eq!(eng.input.as_ref().unwrap().channels(), 4);
        for _ in 0..3 { eng.read_input(64); }
        for f in 0..64 {
            let got = &eng.in_block[f * 4..f * 4 + 4];
            for (g, w) in got.iter().zip([0.1, 0.2, 0.3, 0.4]) { assert!((g - w).abs() < 1e-4, "frame {f}: {got:?}"); }
        }
    }
}

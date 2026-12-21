//! MIDI and OSC: any controller, or any OSC app (TouchOSC, a lighting desk,
//! a script), moves the mixer, the inserts, the decks and the clock.
//!
//! ```toml
//! [[midi]]
//! port = "DJ2Go"               # part of the input port's name (every port if left out)
//! map = [
//!   { cc = 7,  channel = 1, target = "mixer", param = "A Fader" },
//!   { cc = 8,  target = "mixer", param = "Crossfader" },
//!   { cc = 9,  target = "0.fx1", param = "Mix" },            # deck 0's second insert
//!   { note = 11, deck = 0, control = "play" },               # PLAY toggles
//!   { note = 12, deck = 0, control = "cue" },                # CUE while held
//!   { cc = 16, deck = 0, control = "jog", relative = true },
//!   { pitchbend = true, channel = 1, deck = 0, control = "pitch", range = 8 },
//! ]
//!
//! [osc]
//! listen = 9000                # UDP port (default 9000)
//! send   = "127.0.0.1:9001"    # where changes go (optional)
//! ```
//!
//! An absolute CC onto a parameter has soft takeover: it moves the parameter
//! only once the knob has come to where the parameter is, so nothing jumps
//! when the screen, automation or another controller moved it meanwhile.
//! Right-click a control on the screen and move a MIDI knob to learn it
//! (kept in the config dir's `midi-learned.toml`).
//!
//! OSC addresses (values in the parameter's own units, or 0..1 with `/norm`;
//! spaces in names as `_`, any case):
//!
//! | address | |
//! |---|---|
//! | `/overdeck/mixer/A_Fader 0.8`, `/overdeck/mixer/A_Low -26` | a mixer parameter |
//! | `/overdeck/mixer/A_Fader/norm 0.5` | the same, 0..1 |
//! | `/overdeck/fx/0/1/Mix 25` | deck 0's second insert |
//! | `/overdeck/deck/0/play 1` · `cue` · `touch` · `jog 12` · `pitch 3.5` | a deck's controls |
//! | `/overdeck/deck/0/Pitch/norm 0.5` | a deck plugin's own parameter |
//! | `/overdeck/tempo 124` | the clock |
//!
//! Out (to `send`), as they change: `/overdeck/mixer/<name>/norm`, with
//! `/overdeck/mixer/<name>/text` beside it, and `/overdeck/clock bpm beat
//! playing` about 30 times a second.

use crate::config::Target;
use serde::Deserialize;

// ── config ──────────────────────────────────────────────────────────────

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct MidiCfg {
    /// Part of the port's name, any case; every input port if None.
    pub port: Option<String>,
    /// Instead of a port: a controller on another machine, through
    /// freedj's `opendeck-hub` (`":7000"`, `"0.0.0.0:7000"`).  Its datagrams
    /// are `"ODMI"` + raw MIDI; an empty one is the hub's keepalive.
    pub udp: Option<String>,
    #[serde(default)]
    pub map: Vec<MidiMap>,
}

#[derive(Deserialize, Debug, Clone, PartialEq, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct MidiMap {
    /// 1-16; any channel if None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cc: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<u8>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub pitchbend: bool,
    /// A parameter: whose ("mixer", "0" for deck 0, "0.fx1") and its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// Or a deck's control: play, cue, touch, jog, pitch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<String>,
    /// A relative CC (an endless encoder: 1..63 up, 65..127 down).
    #[serde(default, skip_serializing_if = "is_false")]
    pub relative: bool,
    /// Pitch: ± this many percent across the CC or the bend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<f32>,
    /// A relative CC on a parameter: each step moves it `scale` / 127 of its
    /// range (default 1).  An encoder that sends one step a click (a
    /// Traktor S2's GAIN) needs about 4 to cross the range in ~30 clicks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
}

fn is_false(b: &bool) -> bool { !*b }

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct OscCfg {
    #[serde(default = "default_listen")]
    pub listen: u16,
    pub send: Option<String>,
}

fn default_listen() -> u16 { 9000 }

// ── MIDI messages ───────────────────────────────────────────────────────

/// One MIDI message, as far as control needs it.  `ch` is 1-16.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Midi {
    Cc { ch: u8, cc: u8, value: u8 },
    NoteOn { ch: u8, note: u8, velocity: u8 },
    NoteOff { ch: u8, note: u8 },
    /// 0..16383, 8192 the centre.
    Bend { ch: u8, value: u16 },
}

impl Midi {
    pub fn parse(b: &[u8]) -> Option<Midi> {
        let (&s, d) = b.split_first()?;
        let ch = (s & 0x0f) + 1;
        let d0 = *d.first()? & 0x7f;
        let d1 = d.get(1).map(|v| v & 0x7f);
        match s & 0xf0 {
            0xb0 => Some(Midi::Cc { ch, cc: d0, value: d1? }),
            0x90 if d1? > 0 => Some(Midi::NoteOn { ch, note: d0, velocity: d1? }),
            0x90 | 0x80 => Some(Midi::NoteOff { ch, note: d0 }),
            0xe0 => Some(Midi::Bend { ch, value: u16::from(d0) | u16::from(d1?) << 7 }),
            _ => None,
        }
    }
    pub fn channel(&self) -> u8 {
        match *self { Midi::Cc { ch, .. } | Midi::NoteOn { ch, .. } | Midi::NoteOff { ch, .. } | Midi::Bend { ch, .. } => ch }
    }
}

// ── what a mapping does ─────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeckCtl { Play, Cue, Touch, Jog, Pitch }

impl DeckCtl {
    pub fn parse(s: &str) -> Option<DeckCtl> {
        Some(match s.to_ascii_lowercase().as_str() {
            "play" => DeckCtl::Play,
            "cue" => DeckCtl::Cue,
            "touch" | "jogtouch" => DeckCtl::Touch,
            "jog" => DeckCtl::Jog,
            "pitch" | "tempo" => DeckCtl::Pitch,
            _ => return None,
        })
    }
}

/// A parameter, found: its event ring, id and CLAP range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamRef { pub ring: usize, pub id: u32, pub min: f64, pub max: f64 }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Param(ParamRef),
    Deck(u8, DeckCtl),
}

/// What the host should do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Out {
    /// Set a parameter to this CLAP value.
    Param { ring: usize, id: u32, value: f64 },
    /// PLAY pressed: play if stopped, stop if playing.
    PlayToggle(u8),
    Deck(u8, odp::Control),
    Tempo(f64),
}

/// One mapping, bound: what it listens for, what it does, and its takeover state.
/// How long a value this binding sent can still be what the plugin reports.
const RECENT: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Debug, Clone)]
pub struct Binding {
    pub map: MidiMap,
    pub act: Act,
    /// Soft takeover: the knob has met the parameter.
    grabbed: bool,
    /// The value it last sent, and the knob's last position (CLAP units).
    sent: Option<f64>,
    knob: Option<f64>,
    /// What it sent in the last [`RECENT`]: the plugin reports a value a
    /// block or so after it gets it (on a TrimUI, 43 ms blocks: longer
    /// still), so "moved by someone else" means far from all of these.
    /// Kept by time, not count: a fast sweep (an S2 sends a CC every couple
    /// of milliseconds) once pushed every value the plugin could still be
    /// showing out of a 32-long list, took its own lag for another hand and
    /// let go, and the crossfader hardly moved.
    recent: std::collections::VecDeque<(std::time::Instant, f64)>,
}

impl Binding {
    pub fn new(map: MidiMap, act: Act) -> Binding { Binding { map, act, grabbed: false, sent: None, knob: None, recent: Default::default() } }

    fn hears(&self, m: &Midi) -> bool {
        if self.map.channel.is_some_and(|c| c != m.channel()) { return false; }
        match *m {
            Midi::Cc { cc, .. } => self.map.cc == Some(cc),
            Midi::NoteOn { note, .. } | Midi::NoteOff { note, .. } => self.map.note == Some(note),
            Midi::Bend { .. } => self.map.pitchbend,
        }
    }

    /// What this message does through this mapping.  `current` is the
    /// parameter's value now (for soft takeover).
    pub fn apply(&mut self, m: &Midi, current: Option<f64>, out: &mut Vec<Out>) {
        if !self.hears(m) { return; }
        match self.act {
            Act::Param(p) => {
                let span = p.max - p.min;
                let to = match *m {
                    Midi::Cc { value, .. } if self.map.relative => {
                        let base = self.sent.or(current).unwrap_or(p.min);
                        (base + f64::from(rel(value)) * self.map.scale.unwrap_or(1.0) / 127.0 * span).clamp(p.min, p.max)
                    }
                    Midi::Cc { value, .. } => p.min + f64::from(value) / 127.0 * span,
                    Midi::Bend { value, .. } => p.min + f64::from(value) / 16383.0 * span,
                    Midi::NoteOn { .. } => if current.unwrap_or(p.min) > p.min + span / 2.0 { p.min } else { p.max },   // a key toggles
                    Midi::NoteOff { .. } => return,
                };
                let absolute = matches!(m, Midi::Cc { .. } | Midi::Bend { .. }) && !self.map.relative;
                if absolute {
                    // Someone else moved it since we did: take over again.
                    if let Some(c) = current {
                        let now = std::time::Instant::now();
                        while self.recent.front().is_some_and(|(t, _)| now.duration_since(*t) > RECENT) { self.recent.pop_front(); }
                        if self.grabbed && !self.recent.is_empty() && self.recent.iter().all(|(_, s)| (c - s).abs() > span * 0.02) { self.grabbed = false; }
                    }
                    if !self.grabbed {
                        let near = current.is_none_or(|c| (to - c).abs() <= span * 0.03);
                        let crossed = matches!((current, self.knob), (Some(c), Some(k)) if (k - c).signum() != (to - c).signum());
                        self.knob = Some(to);
                        if !(near || crossed) { return; }
                        self.grabbed = true;
                    }
                    self.knob = Some(to);
                }
                self.sent = Some(to);
                self.recent.push_back((std::time::Instant::now(), to));
                if self.recent.len() > 4096 { self.recent.pop_front(); }
                out.push(Out::Param { ring: p.ring, id: p.id, value: to });
            }
            Act::Deck(d, c) => {
                let range = f64::from(self.map.range.unwrap_or(8.0));
                let o = match (c, *m) {
                    (DeckCtl::Play, Midi::NoteOn { .. }) => Out::PlayToggle(d),
                    (DeckCtl::Play, Midi::Cc { value, .. }) if value >= 64 => Out::PlayToggle(d),
                    (DeckCtl::Cue, Midi::NoteOn { .. }) => Out::Deck(d, odp::Control::Cue(true)),
                    (DeckCtl::Cue, Midi::NoteOff { .. }) => Out::Deck(d, odp::Control::Cue(false)),
                    (DeckCtl::Cue, Midi::Cc { value, .. }) => Out::Deck(d, odp::Control::Cue(value >= 64)),
                    (DeckCtl::Touch, Midi::NoteOn { .. }) => Out::Deck(d, odp::Control::JogTouch(true)),
                    (DeckCtl::Touch, Midi::NoteOff { .. }) => Out::Deck(d, odp::Control::JogTouch(false)),
                    (DeckCtl::Touch, Midi::Cc { value, .. }) => Out::Deck(d, odp::Control::JogTouch(value >= 64)),
                    (DeckCtl::Jog, Midi::Cc { value, .. }) => Out::Deck(d, odp::Control::Jog(rel(value))),
                    (DeckCtl::Pitch, Midi::Cc { value, .. }) => Out::Deck(d, odp::Control::Pitch(((f64::from(value) / 127.0 * 2.0 - 1.0) * range) as f32)),
                    (DeckCtl::Pitch, Midi::Bend { value, .. }) => Out::Deck(d, odp::Control::Pitch(((f64::from(value) / 8192.0 - 1.0) * range) as f32)),
                    _ => return,
                };
                out.push(o);
            }
        }
    }
}

/// A relative CC: 1..63 up by that, 65..127 down (two's complement), 64 and 0 nothing.
fn rel(v: u8) -> i32 { match v { 0 | 64 => 0, 1..=63 => i32::from(v), _ => i32::from(v) - 128 } }

/// A learned mapping for a message: a CC or a note, on its channel.
pub fn learn(m: &Midi, target: &str, param: &str) -> Option<MidiMap> {
    let (cc, note) = match *m { Midi::Cc { cc, .. } => (Some(cc), None), Midi::NoteOn { note, .. } => (None, Some(note)), _ => return None };
    Some(MidiMap { channel: Some(m.channel()), cc, note, pitchbend: false, target: Some(target.into()), param: Some(param.into()), deck: None, control: None, relative: false, range: None, scale: None })
}

// ── OSC ─────────────────────────────────────────────────────────────────

/// An OSC message, understood: who, what, and the value.
#[derive(Debug, Clone, PartialEq)]
pub enum OscCmd {
    /// A parameter by name: in its own units, or 0..1 if `norm`.
    Param { target: Target, name: String, value: f64, norm: bool },
    Deck(u8, DeckCtl, f64),
    Tempo(f64),
}

/// `/overdeck/...` and its first argument as a number.
pub fn osc_parse(addr: &str, value: f64) -> Option<OscCmd> {
    let parts: Vec<&str> = addr.trim_start_matches('/').split('/').collect();
    let (norm, parts) = match parts.split_last() { Some((&"norm", rest)) => (true, rest), _ => (false, &parts[..]) };
    let name = |s: &str| s.replace('_', " ");
    match parts {
        ["overdeck", "tempo"] => Some(OscCmd::Tempo(value)),
        ["overdeck", "mixer", p] => Some(OscCmd::Param { target: Target::Mixer, name: name(p), value, norm }),
        ["overdeck", "fx", d, k, p] => Some(OscCmd::Param { target: Target::Fx(d.parse().ok()?, k.parse().ok()?), name: name(p), value, norm }),
        ["overdeck", "deck", d, p] => {
            let d: u8 = d.parse().ok()?;
            match (norm, DeckCtl::parse(p)) {
                (false, Some(c)) => Some(OscCmd::Deck(d, c, value)),
                _ => Some(OscCmd::Param { target: Target::Deck(usize::from(d)), name: name(p), value, norm }),
            }
        }
        _ => None,
    }
}

/// A parameter's name as an OSC address part: spaces as `_`.
pub fn osc_name(name: &str) -> String { name.replace(' ', "_") }

#[cfg(test)]
mod tests {
    use super::*;

    /// A fast sweep against a plugin that reports its value late (a TrimUI's
    /// 43 ms blocks): the binding keeps the fader the whole way, rather than
    /// taking its own lag for someone else's hand after 32 messages.
    #[test]
    fn a_fast_sweep_keeps_hold_while_the_plugin_lags() {
        let p = ParamRef { ring: 0, id: 1, min: 0.0, max: 1.0 };
        let mut b = Binding::new(MidiMap { channel: Some(3), cc: Some(1), note: None, pitchbend: false, target: Some("mixer".into()), param: Some("Crossfader".into()),
            deck: None, control: None, relative: false, range: None, scale: None }, Act::Param(p));
        let stale = 0.5;   // what the plugin still reports: none of the sweep yet
        let mut last = None;
        for v in 64u8..=127 {
            let mut out = Vec::new();
            b.apply(&Midi::Cc { ch: 3, cc: 1, value: v }, Some(stale), &mut out);
            if let Some(Out::Param { value, .. }) = out.first() { last = Some(*value); }
        }
        assert_eq!(last, Some(1.0), "the sweep reached the end");
    }

    /// A one-step-a-click encoder with `scale = 4` crosses a ±12 dB trim in
    /// 32 clicks (0.75 dB each), each way, and stops at the ends.
    #[test]
    fn a_relative_encoder_steps_by_its_scale() {
        let p = ParamRef { ring: 0, id: 1, min: -12.0, max: 12.0 };
        let mut b = Binding::new(MidiMap { channel: Some(1), cc: Some(4), note: None, pitchbend: false, target: Some("mixer".into()), param: Some("A Trim".into()),
            deck: None, control: None, relative: true, range: None, scale: Some(4.0) }, Act::Param(p));
        let mut cur = 0.0;
        let mut step = |b: &mut Binding, v: u8, cur: &mut f64| {
            let mut out = Vec::new();
            b.apply(&Midi::Cc { ch: 1, cc: 4, value: v }, Some(*cur), &mut out);
            if let Some(Out::Param { value, .. }) = out.first() { *cur = *value; }
        };
        step(&mut b, 1, &mut cur);
        assert!((cur - 24.0 * 4.0 / 127.0).abs() < 1e-9, "{cur}");
        for _ in 0..40 { step(&mut b, 1, &mut cur); }
        assert_eq!(cur, 12.0, "stops at the top");
        for _ in 0..33 { step(&mut b, 127, &mut cur); }
        assert!(cur < -11.0, "{cur}");
    }

    fn fader() -> Binding {
        Binding::new(MidiMap { channel: Some(1), cc: Some(7), note: None, pitchbend: false, target: Some("mixer".into()), param: Some("A Fader".into()), deck: None, control: None, relative: false, range: None, scale: None },
            Act::Param(ParamRef { ring: 4, id: 99, min: 0.0, max: 1.0 }))
    }
    fn cc(value: u8) -> Midi { Midi::Cc { ch: 1, cc: 7, value } }

    #[test]
    fn midi_bytes_parse() {
        assert_eq!(Midi::parse(&[0xb0, 7, 100]), Some(Midi::Cc { ch: 1, cc: 7, value: 100 }));
        assert_eq!(Midi::parse(&[0x91, 36, 0]), Some(Midi::NoteOff { ch: 2, note: 36 }), "note-on at velocity 0 is a note-off");
        assert_eq!(Midi::parse(&[0xe0, 0, 64]), Some(Midi::Bend { ch: 1, value: 8192 }));
        assert_eq!(Midi::parse(&[0xf8]), None);
    }

    #[test]
    fn soft_takeover_waits_for_the_knob_to_reach_the_fader() {
        let mut b = fader();
        let mut out = Vec::new();
        // The fader is up (1.0); the knob starts at the bottom: nothing moves.
        b.apply(&cc(0), Some(1.0), &mut out);
        b.apply(&cc(60), Some(1.0), &mut out);
        assert!(out.is_empty(), "{out:?}");
        // The knob reaches the top: it takes over, then follows.
        b.apply(&cc(127), Some(1.0), &mut out);
        b.apply(&cc(64), Some(1.0), &mut out);
        assert_eq!(out.len(), 2);
        assert!(matches!(out[1], Out::Param { value, .. } if (value - 64.0 / 127.0).abs() < 1e-9));
        // The screen moves the fader to 0.1: the knob lets go until it gets there again.
        out.clear();
        b.apply(&cc(70), Some(0.1), &mut out);
        assert!(out.is_empty());
        b.apply(&cc(10), Some(0.1), &mut out);   // crossed it going down
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn a_fast_sweep_keeps_hold_while_the_plugin_catches_up() {
        let mut b = fader();
        let mut out = Vec::new();
        b.apply(&cc(127), Some(1.0), &mut out);
        // The plugin still says 1.0 while the knob races down: it keeps hold.
        for v in (0..127).rev().step_by(8) { b.apply(&cc(v), Some(1.0), &mut out); }
        assert_eq!(out.len(), 1 + (0..127).rev().step_by(8).count(), "{out:?}");
    }

    #[test]
    fn other_channels_and_numbers_are_ignored() {
        let mut b = fader();
        let mut out = Vec::new();
        b.apply(&Midi::Cc { ch: 2, cc: 7, value: 127 }, Some(1.0), &mut out);
        b.apply(&Midi::Cc { ch: 1, cc: 8, value: 127 }, Some(1.0), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn deck_keys_jog_and_pitch() {
        let mk = |note, cc, control: &str, relative| MidiMap { channel: None, cc, note, pitchbend: control == "pitch", target: None, param: None, deck: Some(1), control: Some(control.into()), relative, range: Some(8.0), scale: None };
        let mut out = Vec::new();
        Binding::new(mk(Some(11), None, "play", false), Act::Deck(1, DeckCtl::Play)).apply(&Midi::NoteOn { ch: 1, note: 11, velocity: 100 }, None, &mut out);
        let mut cue = Binding::new(mk(Some(12), None, "cue", false), Act::Deck(1, DeckCtl::Cue));
        cue.apply(&Midi::NoteOn { ch: 1, note: 12, velocity: 100 }, None, &mut out);
        cue.apply(&Midi::NoteOff { ch: 1, note: 12 }, None, &mut out);
        let mut jog = Binding::new(mk(None, Some(16), "jog", true), Act::Deck(1, DeckCtl::Jog));
        jog.apply(&Midi::Cc { ch: 1, cc: 16, value: 3 }, None, &mut out);
        jog.apply(&Midi::Cc { ch: 1, cc: 16, value: 125 }, None, &mut out);
        Binding::new(mk(None, None, "pitch", false), Act::Deck(1, DeckCtl::Pitch)).apply(&Midi::Bend { ch: 1, value: 16383 }, None, &mut out);
        assert_eq!(out[..5], [
            Out::PlayToggle(1),
            Out::Deck(1, odp::Control::Cue(true)),
            Out::Deck(1, odp::Control::Cue(false)),
            Out::Deck(1, odp::Control::Jog(3)),
            Out::Deck(1, odp::Control::Jog(-3)),
        ]);
        assert!(matches!(out[5], Out::Deck(1, odp::Control::Pitch(p)) if (p - 8.0).abs() < 0.01));
    }

    #[test]
    fn osc_addresses() {
        assert_eq!(osc_parse("/overdeck/mixer/A_Fader", 0.8), Some(OscCmd::Param { target: Target::Mixer, name: "A Fader".into(), value: 0.8, norm: false }));
        assert_eq!(osc_parse("/overdeck/mixer/crossfader/norm", 0.5), Some(OscCmd::Param { target: Target::Mixer, name: "crossfader".into(), value: 0.5, norm: true }));
        assert_eq!(osc_parse("/overdeck/fx/0/1/Mix", 25.0), Some(OscCmd::Param { target: Target::Fx(0, 1), name: "Mix".into(), value: 25.0, norm: false }));
        assert_eq!(osc_parse("/overdeck/deck/2/play", 1.0), Some(OscCmd::Deck(2, DeckCtl::Play, 1.0)));
        assert_eq!(osc_parse("/overdeck/deck/0/Pitch/norm", 0.5), Some(OscCmd::Param { target: Target::Deck(0), name: "Pitch".into(), value: 0.5, norm: true }));
        assert_eq!(osc_parse("/overdeck/tempo", 124.0), Some(OscCmd::Tempo(124.0)));
        assert_eq!(osc_parse("/somebody/else", 1.0), None);
    }

    #[test]
    fn a_learned_cc_is_a_mapping_to_that_param() {
        let m = learn(&Midi::Cc { ch: 3, cc: 21, value: 5 }, "mixer", "B Low").unwrap();
        assert_eq!((m.channel, m.cc, m.param.as_deref()), (Some(3), Some(21), Some("B Low")));
        assert!(learn(&Midi::Bend { ch: 1, value: 0 }, "mixer", "x").is_none());
    }
}

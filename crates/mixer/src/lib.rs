//! Overdeck Mixer: a four-channel DJ mixer, as a CLAP / VST3 plugin (in
//! Overdeck, or in any DAW).
//!
//! Inputs: deck A on the main input, decks B, C and D on three aux inputs
//! (stereo each; an input with nothing on it is silence).  Per channel: Trim
//! (±12 dB), a three-band isolator EQ (Low / Mid / High, −26 dB = kill ..
//! +6 dB), a one-knob Filter (low-pass left, high-pass right), a channel
//! Fader, which side of the crossfader it's on (A, THRU, B), and Cue.  Then
//! a constant-power Crossfader and a Master level.  Every gain is smoothed
//! (10 ms), so automation doesn't zipper.
//!
//! Headphones: a second stereo output, "Phones".  Cue listens to a channel
//! before its fader and the crossfader (after trim, EQ and filter, as on a
//! club mixer).  Cue Mix blends the cued channels (0) with the master (1),
//! and Phones sets the level.  With nothing cued, the phones hear the
//! master, so they're never silent by surprise.
//!
//! This lives in Overdeck, not in freedj: freedj is a deck, and a mixer is
//! the host's business.

pub mod dsp;

use dsp::{crossfader, db_to_gain, fader, side_gain, Filter, Isolator, Side, KILL_DB};
use nih_plug::prelude::*;
use std::num::NonZeroU32;
use std::sync::Arc;

#[derive(Params)]
struct Channel {
    #[id = "trim"]
    trim: FloatParam,
    #[id = "low"]
    low: FloatParam,
    #[id = "mid"]
    mid: FloatParam,
    #[id = "high"]
    high: FloatParam,
    #[id = "filter"]
    filter: FloatParam,
    #[id = "fader"]
    fader: FloatParam,
    #[id = "assign"]
    assign: EnumParam<Assign>,
    #[id = "cue"]
    cue: BoolParam,
}

/// Which side of the crossfader a channel is on.
#[derive(Enum, PartialEq, Clone, Copy, Debug)]
enum Assign {
    #[name = "A"]
    A,
    #[name = "THRU"]
    Thru,
    #[name = "B"]
    B,
}

impl From<Assign> for Side {
    fn from(a: Assign) -> Side { match a { Assign::A => Side::A, Assign::Thru => Side::Thru, Assign::B => Side::B } }
}

fn eq(name: &str) -> FloatParam {
    // Skewed so 0 dB sits at the knob's centre (12 o'clock), as on a club mixer:
    // ((0 - KILL_DB) / (6 - KILL_DB))^factor = 0.5.
    let factor = 0.5f32.ln() / ((0.0 - KILL_DB) / (6.0 - KILL_DB)).ln();
    FloatParam::new(name, 0.0, FloatRange::Skewed { min: KILL_DB, max: 6.0, factor })
        .with_step_size(0.1)
        .with_smoother(SmoothingStyle::Linear(10.0))
        .with_value_to_string(Arc::new(|v| if v <= KILL_DB { "kill".into() } else { format!("{v:+.1} dB") }))
        .with_string_to_value(Arc::new(|s| { let s = s.trim(); if s.eq_ignore_ascii_case("kill") { Some(KILL_DB) } else { s.trim_end_matches("dB").trim().parse().ok() } }))
}

impl Channel {
    fn new(ch: &str, side: Assign) -> Channel {
        Channel {
            trim: FloatParam::new(format!("{ch} Trim"), 0.0, FloatRange::Linear { min: -12.0, max: 12.0 })
                .with_step_size(0.1).with_unit(" dB").with_smoother(SmoothingStyle::Linear(10.0)),
            low: eq(&format!("{ch} Low")),
            mid: eq(&format!("{ch} Mid")),
            high: eq(&format!("{ch} High")),
            filter: FloatParam::new(format!("{ch} Filter"), 0.0, FloatRange::Linear { min: -1.0, max: 1.0 })
                .with_step_size(0.01).with_smoother(SmoothingStyle::Linear(10.0))
                .with_value_to_string(Arc::new(|v| match dsp::filter_cutoff(v) {
                    None => "off".into(),
                    Some((high, hz)) => format!("{} {}", if high { "HP" } else { "LP" }, if hz >= 1000.0 { format!("{:.1}k", hz / 1000.0) } else { format!("{hz:.0}") }),
                }))
                .with_string_to_value(Arc::new(|s| s.trim().parse().ok())),
            fader: FloatParam::new(format!("{ch} Fader"), 1.0, FloatRange::Linear { min: 0.0, max: 1.0 })
                .with_smoother(SmoothingStyle::Linear(10.0)),
            assign: EnumParam::new(format!("{ch} Assign"), side),
            cue: BoolParam::new(format!("{ch} Cue"), false)
                // "1" / "0" as well as "On" / "Off": a host's automation sends numbers.
                .with_string_to_value(Arc::new(|s| match s.trim().to_ascii_lowercase().as_str() {
                    "1" | "on" | "true" | "yes" => Some(true),
                    "0" | "off" | "false" | "no" => Some(false),
                    _ => None,
                })),
        }
    }
}

#[derive(Params)]
struct MixerParams {
    #[nested(id_prefix = "a", group = "A")]
    a: Channel,
    #[nested(id_prefix = "b", group = "B")]
    b: Channel,
    #[nested(id_prefix = "c", group = "C")]
    c: Channel,
    #[nested(id_prefix = "d", group = "D")]
    d: Channel,
    #[id = "xfade"]
    crossfader: FloatParam,
    #[id = "master"]
    master: FloatParam,
    #[id = "cuemix"]
    cue_mix: FloatParam,
    #[id = "phones"]
    phones: FloatParam,
}

impl Default for MixerParams {
    fn default() -> Self {
        MixerParams {
            // A and B start on their own sides, C and D through the middle.
            a: Channel::new("A", Assign::A),
            b: Channel::new("B", Assign::B),
            c: Channel::new("C", Assign::Thru),
            d: Channel::new("D", Assign::Thru),
            crossfader: FloatParam::new("Crossfader", 0.5, FloatRange::Linear { min: 0.0, max: 1.0 })
                .with_smoother(SmoothingStyle::Linear(10.0)),
            master: FloatParam::new("Master", 0.0, FloatRange::Linear { min: -24.0, max: 6.0 })
                .with_step_size(0.1).with_unit(" dB").with_smoother(SmoothingStyle::Linear(10.0)),
            cue_mix: FloatParam::new("Cue Mix", 0.0, FloatRange::Linear { min: 0.0, max: 1.0 })
                .with_smoother(SmoothingStyle::Linear(10.0)),
            phones: FloatParam::new("Phones", 0.0, FloatRange::Linear { min: -24.0, max: 6.0 })
                .with_step_size(0.1).with_unit(" dB").with_smoother(SmoothingStyle::Linear(10.0)),
        }
    }
}

/// The mixer's channels.
pub const CHANNELS: usize = 4;

pub struct Mixer {
    params: Arc<MixerParams>,
    /// [channel][left/right]
    iso: [[Isolator; 2]; CHANNELS],
    filter: [[Filter; 2]; CHANNELS],
}

impl Default for Mixer {
    fn default() -> Self {
        Mixer { params: Arc::new(MixerParams::default()), iso: [[Isolator::new(48_000.0); 2]; CHANNELS], filter: [[Filter::new(48_000.0); 2]; CHANNELS] }
    }
}

/// One channel's settings for this sample (advancing its smoothers).
struct Gains { trim: f32, fader: f32, low: f32, mid: f32, high: f32, filter: f32, side: Side, cue: bool }

fn gains(c: &Channel) -> Gains {
    Gains {
        trim: db_to_gain(c.trim.smoothed.next()),
        fader: fader(c.fader.smoothed.next()),
        cue: c.cue.value(),
        low: db_to_gain(c.low.smoothed.next()),
        mid: db_to_gain(c.mid.smoothed.next()),
        high: db_to_gain(c.high.smoothed.next()),
        filter: c.filter.smoothed.next(),
        side: c.assign.value().into(),
    }
}

impl Plugin for Mixer {
    const NAME: &'static str = "Overdeck Mixer";
    const VENDOR: &'static str = "Audiodestrukt";
    const URL: &'static str = "https://github.com/audiodestrukt/freedj-overdeck";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        aux_input_ports: &[new_nonzero_u32(2), new_nonzero_u32(2), new_nonzero_u32(2)],
        aux_output_ports: &[new_nonzero_u32(2)],
        names: PortNames { main_input: Some("Deck A"), aux_inputs: &["Deck B", "Deck C", "Deck D"], main_output: Some("Master"), aux_outputs: &["Phones"], ..PortNames::const_default() },
        ..AudioIOLayout::const_default()
    }];

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> { self.params.clone() }

    fn initialize(&mut self, _: &AudioIOLayout, cfg: &BufferConfig, _: &mut impl InitContext<Self>) -> bool {
        self.iso = [[Isolator::new(cfg.sample_rate); 2]; CHANNELS];
        self.filter = [[Filter::new(cfg.sample_rate); 2]; CHANNELS];
        true
    }

    fn process(&mut self, buffer: &mut Buffer, aux: &mut AuxiliaryBuffers, _: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let p = &self.params;
        // Channels B..D: the aux inputs (absent ports are silence).
        let aux_in: [Option<&[&mut [f32]]>; CHANNELS - 1] = {
            let mut it = aux.inputs.iter_mut().map(|b| &*b.as_slice_immutable());
            [it.next(), it.next(), it.next()]
        };
        let mut phones = aux.outputs.first_mut().map(|b| b.as_slice());
        let main = buffer.as_slice();
        let frames = main.first().map_or(0, |c| c.len());
        for i in 0..frames {
            let g = [gains(&p.a), gains(&p.b), gains(&p.c), gains(&p.d)];
            let xf = crossfader(p.crossfader.smoothed.next());
            let master = db_to_gain(p.master.smoothed.next());
            let cue_mix = p.cue_mix.smoothed.next();
            let phones_gain = db_to_gain(p.phones.smoothed.next());
            let any_cue = g.iter().any(|g| g.cue);
            for ch in 0..main.len().min(2) {
                let (mut sum, mut cue) = (0.0, 0.0);
                for (c, g) in g.iter().enumerate() {
                    let x = if c == 0 { main[ch][i] } else { aux_in[c - 1].and_then(|s| s.get(ch)).map_or(0.0, |s| s[i]) };
                    let y = self.iso[c][ch].run(x * g.trim, g.low, g.mid, g.high);
                    let y = self.filter[c][ch].run(y, g.filter);
                    if g.cue { cue += y; }
                    sum += y * g.fader * side_gain(g.side, xf);
                }
                let out = sum * master;
                main[ch][i] = out;
                if let Some(ph) = phones.as_mut().and_then(|s| s.get_mut(ch)) {
                    ph[i] = phones_gain * if any_cue { cue * (1.0 - cue_mix) + out * cue_mix } else { out };
                }
            }
        }
        ProcessStatus::Normal
    }
}

impl ClapPlugin for Mixer {
    const CLAP_ID: &'static str = "com.audiodestrukt.overdeck-mixer";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("A four-channel DJ mixer: trim, isolator EQ, filter, faders, crossfader with assign");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Mixing, ClapFeature::Stereo];
}

impl Vst3Plugin for Mixer {
    const VST3_CLASS_ID: [u8; 16] = *b"OverdeckMixer001";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Tools];
}

nih_export_clap!(Mixer);
nih_export_vst3!(Mixer);

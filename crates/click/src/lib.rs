//! Overdeck Click: a click on every beat of the host's transport, a higher
//! one on each bar's downbeat.  It has no clock of its own: it shows a
//! plugin (a drum machine, a sequencer, a synced effect) following
//! Overdeck's clock, free-running or on Ableton Link, and the tests use it
//! to measure where the beats land.

use nih_plug::prelude::*;
use std::sync::Arc;

#[derive(Params)]
struct ClickParams {
    #[id = "level"]
    level: FloatParam,
}

pub struct Click {
    params: Arc<ClickParams>,
    rate: f32,
    /// The beat at the last sample (None: nothing heard yet, or stopped).
    last: Option<f64>,
    /// The click sounding: samples into it, and its pitch.
    on: Option<(u32, f32)>,
}

impl Default for Click {
    fn default() -> Self {
        Click {
            params: Arc::new(ClickParams {
                level: FloatParam::new("Level", -6.0, FloatRange::Linear { min: -40.0, max: 0.0 }).with_unit(" dB").with_step_size(0.1),
            }),
            rate: 48_000.0,
            last: None,
            on: None,
        }
    }
}

/// A click's length, seconds.
pub const CLICK_S: f32 = 0.015;

/// The beat to click on between `prev` and `now`, if one was crossed.
pub fn crossed(prev: f64, now: f64) -> Option<i64> {
    let b = now.floor();
    (prev < b && b <= now).then_some(b as i64)
}

impl Plugin for Click {
    const NAME: &'static str = "Overdeck Click";
    const VENDOR: &'static str = "Audiodestrukt";
    const URL: &'static str = "https://github.com/audiodestrukt/freedj-overdeck";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> { self.params.clone() }

    fn initialize(&mut self, _: &AudioIOLayout, cfg: &BufferConfig, _: &mut impl InitContext<Self>) -> bool {
        self.rate = cfg.sample_rate;
        true
    }

    fn reset(&mut self) { self.last = None; self.on = None; }

    fn process(&mut self, buffer: &mut Buffer, _: &mut AuxiliaryBuffers, ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let t = ctx.transport();
        let clock = match (t.playing, t.pos_beats(), t.tempo) {
            (true, Some(pos), Some(tempo)) => Some((pos, tempo / 60.0 / f64::from(self.rate))),
            _ => None,
        };
        let bar = t.time_sig_numerator.unwrap_or(4).max(1) as i64;
        let gain = util::db_to_gain(self.params.level.value());
        let len = (CLICK_S * self.rate) as u32;
        let out = buffer.as_slice();
        let frames = out.first().map_or(0, |c| c.len());
        for i in 0..frames {
            if let Some((pos, per)) = clock {
                let now = pos + i as f64 * per;
                // The first sample heard: a beat exactly on it counts.
                let prev = self.last.unwrap_or(now - per * 0.5);
                if let Some(b) = crossed(prev, now) {
                    self.on = Some((0, if b.rem_euclid(bar) == 0 { 2000.0 } else { 1000.0 }));
                }
                self.last = Some(now);
            } else {
                self.last = None;
            }
            let y = match &mut self.on {
                Some((n, hz)) if *n < len => {
                    let t = *n as f32 / self.rate;
                    *n += 1;
                    (2.0 * std::f32::consts::PI * *hz * t).sin() * (1.0 - t / CLICK_S) * gain
                }
                _ => { self.on = None; 0.0 }
            };
            for ch in out.iter_mut() { ch[i] = y; }
        }
        ProcessStatus::Normal
    }
}

impl ClapPlugin for Click {
    const CLAP_ID: &'static str = "com.audiodestrukt.overdeck-click";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("A click on the host's beat");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Instrument, ClapFeature::DrumMachine, ClapFeature::Stereo];
}

impl Vst3Plugin for Click {
    const VST3_CLASS_ID: [u8; 16] = *b"OverdeckClick001";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Drum];
}

nih_export_clap!(Click);
nih_export_vst3!(Click);

#[cfg(test)]
mod tests {
    use super::crossed;

    #[test]
    fn a_beat_is_crossed_once() {
        assert_eq!(crossed(0.99, 1.01), Some(1));
        assert_eq!(crossed(1.01, 1.02), None);
        assert_eq!(crossed(-0.01, 0.0), Some(0));
        assert_eq!(crossed(3.0, 3.01), None, "the beat on the previous sample was already heard");
        assert_eq!(crossed(-1.5, -0.99), Some(-1));
    }
}

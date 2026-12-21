//! The device's audio input, for decks with `input = [a, b]`: a DVS deck's
//! timecode (a CDJ-1000 with a control CD, a turntable) or a real player's
//! line out.  Opened on the output device's input side where it has one,
//! so input and output share a clock and need no resampling.

use crate::config::{self, Config};
use crate::engine::{DeckInput, Engine, Input};
use anyhow::{Context, Result};

/// Each deck's input ports (as many as its plugin declares) and what feeds
/// the first.
pub fn deck_inputs(cfg: &Config, ports: impl Iterator<Item = usize>) -> Vec<DeckInput> {
    cfg.decks.iter().zip(ports).map(|(d, ports)| DeckInput { ports, from: d.input, play: d.input.is_some() && d.follow.is_some_and(|n| n > 0) }).collect()
}

/// `overdeck run`: open the input stream if any deck reads one.  Keep the
/// stream until the output stops.
pub fn open_live(cfg: &Config, eng: &mut Engine) -> Result<Option<cpal::Stream>> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let need = cfg.input_channels();
    if need == 0 { return Ok(None); }
    if !cfg.net_input.is_empty() {
        let n = cfg.net_input.len();
        if need > 2 * n { log::warn!("net_input: {n} stream(s) carry {} channels; decks read up to {need}", 2 * n); }
        let rx = cfg.net_input.iter().map(|a| crate::net_in::open(a, cfg.net_rate.unwrap_or(cfg.sample_rate), cfg.sample_rate, cfg.net_latency_ms)).collect::<Result<Vec<_>>>()?;
        eng.set_input(Input::Net { rx, scratch: Vec::new() }, cfg.block as usize * 4);
        return Ok(None);
    }
    let host = cpal::default_host();
    let out_name = host.default_output_device().and_then(|d| d.name().ok());
    // The output's own device first (one clock), else the default input.
    let device = host.input_devices()?.find(|d| d.name().ok() == out_name)
        .or_else(|| host.default_input_device())
        .context("decks have `input`, but there is no audio input device")?;
    let channels = device.default_input_config().map(|c| c.channels() as usize).unwrap_or(2).max(need);
    let sc = cpal::StreamConfig {
        channels: channels as u16,
        sample_rate: cpal::SampleRate(cfg.sample_rate),
        buffer_size: cpal::BufferSize::Fixed(cfg.block),
    };
    let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(cfg.block as usize * channels * 16);
    let stream = device.build_input_stream(&sc, move |data: &[f32], _: &cpal::InputCallbackInfo| {
        let n = tx.slots().min(data.len());
        if let Ok(mut c) = tx.write_chunk(n) {
            let (a, b) = c.as_mut_slices();
            a.copy_from_slice(&data[..a.len()]);
            b.copy_from_slice(&data[a.len()..a.len() + b.len()]);
            c.commit_all();
        }
    }, |e| log::error!("audio input: {e}"), None)?;
    stream.play()?;
    log::info!("overdeck: input {} ({channels} ch) for decks {:?}", device.name().unwrap_or_default(),
        cfg.decks.iter().enumerate().filter_map(|(i, d)| d.input.map(|p| (i, p))).collect::<Vec<_>>());
    eng.set_input(Input::Live { rx, channels }, cfg.block as usize * 4);
    Ok(Some(stream))
}

/// `overdeck render`: `render_input = "file.wav"` plays as the input, looped.
pub fn open_file(cfg: &Config, eng: &mut Engine) -> Result<()> {
    let Some(p) = &cfg.render_input else { return Ok(()) };
    let path = config::expand(p);
    let mut r = hound::WavReader::open(&path).with_context(|| format!("render_input {}", path.display()))?;
    let spec = r.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u32 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
        }
    };
    if spec.sample_rate != cfg.sample_rate { log::warn!("render_input is {} Hz, the engine {} Hz: not resampled", spec.sample_rate, cfg.sample_rate); }
    eng.set_input(Input::File { samples, channels: spec.channels as usize, pos: 0 }, cfg.block as usize * 4);
    Ok(())
}

# 02 · The mixer

"Definitely a VST mixer with EQs." The goal is a mixer a DJ would play a
whole set on, not a test instrument. It must also stay a plugin, so the
same mixer runs in a DAW.

## Where it stands (built, 0a75cad)

`crates/mixer`, a CLAP and VST3 plugin (nih-plug):

- **Four channels** on four stereo ports (main + three aux).
- **Per channel:**
  - Trim ±12 dB;
  - a three-band isolator, LR4 at 300 Hz / 3 kHz, with 0 dB at the
    knob's centre and full left a kill;
  - a one-knob SVF filter: LP to the left, HP to the right, dry inside a
    0.03 dead zone;
  - a Fader;
  - A / THRU / B assign.
- **Master section:** a constant-power crossfader, then Master.
- **Inserts:** CLAP effects per deck, before the mixer (`fx = [...]`),
  with starting values (`set`), automatable (`target = "0.fx1"`).
- **Screens:**
  - all-in-one, under two decks: knobs and a fader per channel, the
    crossfader and Master;
  - all-in-one MIXER tab: full column strips;
  - `overdeck-panel` on the desktop, which still shows only two channels.
- **Tests:** DSP unit tests, plus two E2E suites: two decks and the
  crossfader; four channels with THRU, filter, assign and an insert.

## What is missing before a set

In order of how fast a DJ would notice it's gone.

| # | Missing | Why it matters |
|---|---|---|
| 1 | **Headphone cue (PFL)** | No DJ mixes without hearing the next track first. This is the biggest gap. |
| 2 | **Meters** (channel, master, pre-fader) | Gain staging; the screen looks dead without them |
| 3 | **Hardware control** (MIDI) | Nobody mixes with a mouse |
| 4 | **A limiter / clip guard on Master** | A hot mix must not clip the PA |
| 5 | **Channel and master FX** with on-screen controls | Inserts exist but can't be touched live |
| 6 | **Fader and crossfader curves** | Scratch DJs need a sharp cut; blenders need smooth |
| 7 | **Desktop panel at four channels** | It's out of step with the aio |
| 8 | **Mic / aux input channel** | MCs, a phone, a real deck (05) |
| 9 | **Recording the mix** | `render` writes WAVs; `run` doesn't record |
| 10 | **Booth out** | Clubs; later |

## The plan

### Step 1: the cue bus (done 2026-11-28, one interface; a second device is still to do)

- **Mixer plugin:**
  - add a per-channel **Cue** toggle, **Cue Mix** (cue ↔ master) and
    **Phones** level;
  - add a second stereo **output port**, "Phones".

  Whoever hosts the mixer then routes the port, in a DAW or in Overdeck.
- **Overdeck:**
  - `[mixer] phones = [2, 3]` routes the second port to the device's
    channels 3–4;
  - `[device] phones = "…"` sends it to a second device.
- **Engine:**
  - the mixer stage today reads one output; it has to read all the
    plugin's output ports, which `Instance::output_ports()` can give, as
    `input_ports()` does;
  - two devices means two clocks: one cpal stream per device, the second
    fed through a ring buffer, with drift correction (same problem as
    ASRC in 05).

  Start with one 4-out interface (no drift), the common DJ case.
- **Screen:** a CUE key on each strip, lit when on.
- **Test:** a channel on cue, fader down: it is heard on Phones, silent on
  Master.

### Step 2: meters (done 2026-11-28: option C, host-side)

- The mixer computes a peak and RMS per channel and for master, each
  block.
- It can't send them as CLAP parameters (output parameters are not
  portable).
- **Option A:** CLAP "output events": parameter-value events from the
  plugin. nih-plug can't send them.
- **Option B:** a shared-memory side channel, like the display contract,
  that the host reads. It only works in Overdeck.
- **Option C:** the host meters the mixer's *inputs* and *output* itself.
  It sees every buffer, so it needs no plugin work. That gives pre-mixer
  channel levels (after inserts) and master, but not post-EQ per channel.
- **Plan:** C now, because it works for any mixer plugin. B later if
  post-EQ channel meters turn out to matter.
- **Screen:** a bar on each strip, master L/R, a clip lamp that holds.

### Step 3: MIDI control (done 2026-11-28, plus OSC; no MIDI out to controller lamps yet)

- This is a surface driver (ARCHITECTURE §1): MIDI in, ODP out. Mixer
  controls are ODP too: a `Control::Param(target, id, value)`, or mixer
  controls as named ODP ones (`ChannelFader(ch, v)`, `Eq(ch, band, v)`).
- **Mapping file:** `controllers.toml`, in the shape freedj already uses
  (the DJ2Go preset), so one mapping serves the deck controls and the
  mixer.
- **MIDI learn on screen:**
  1. long-press a control;
  2. move a knob on the controller;
  3. the mapping is saved.
- **Soft takeover:** a hardware knob only grabs the control once it
  crosses the current value, so nothing jumps.
- **First presets:**
  - a generic 4-channel MIDI mixer: something with a published MIDI map
    (to choose);
  - Dan's DJ2Go for two channels.
- **Test:** a recorded MIDI file played into the driver moves the right
  parameters, with takeover.

### Step 4: on-screen FX

- **Per-deck inserts get a row on each strip:**
  - the insert's name;
  - on/off (the host's bypass, already done for errors);
  - one **macro** knob, the parameter named in config:
    `{ plugin = "…", macro = "Mix" }`.
- **Send / return** (one or two global FX on a send bus), proposed:
  - a `[[send]]` config with a plugin chain;
  - each channel gets a Send knob;
  - the return goes back into the master.

  Which is DJ-shaped: inserts (Pioneer's Beat FX is post-fader on one
  channel at a time) or sends? Probably a **channel-select FX**, as on a
  DJM: one FX unit, assigned to a channel or master, with a beat-synced
  time from the clock (03).
- **Tempo-synced FX** read the host transport (03, done), so a delay on
  the beat works with no extra wiring.

### Step 5: the small things

- **Fader curve:** a Curve parameter. **Crossfader curve:** a Curve, plus
  a Cut mode (constant power ↔ sharp).
- **Master limiter:** a lookahead-free soft clipper or a fast limiter,
  with a lamp when it works. Default on.
- **Desktop panel:** four channels, from the same `controls.rs` as the aio
  (already shared).
- **Mic / aux channel:** an engine audio input (05 builds the inputs) into
  a fifth mixer port, or THRU-only.
- **Record:** `run --record set.wav`, written from the engine's master
  bus by a writer thread (no disk I/O on the audio thread).

### Later: deck previews onto the cue bus (TODO)

A deck's **Touch Cue / Touch Preview** (CDJ-3000 manual p.72, p.60) plays a
second voice into the headphones while its main output carries on. Plan in
freedj `docs/design/link-cue.md`.

- **From a freedj deck over Overlink:** take the deck's preview stream
  (freedj `docs/design/overlink.md` §12) straight onto the cue bus,
  whatever that channel's CUE key says, and drop it there when it stops.
- **From a real CDJ-3000 (LINK CUE):** Overdeck acting as the LINK CUE
  mixer, so Touch Cue on a real player lands on our phones. Waits on a
  capture of a CDJ-3000 with a DJM-V10 / A9.
- **Return audio:** the cue mix back to a deck with its own phones out,
  over Overlink the other way (freedj `overlink.md` §10, §12).
- **Test:** a deck previews a tone at a touched point while its main voice
  plays another; the tone is on Phones only, Master is unchanged.

## Open questions

- **Is the mixer a plugin forever?**
  - For: the DAW case, and hosting someone else's mixer.
  - Against: meters, cue routing and talkback all want host knowledge.

  Proposal: it stays a plugin, and Overdeck adds host-side features
  (meters, recording, limiter) around any mixer.
- **One FX unit (DJM-style) or per-channel inserts on screen?** It's a UI
  question as much as DSP. Ask DJs which they reach for.
- **Hosting third-party VST mixers?** That needs VST3 hosting (09).
- **Six channels?** The four-channel layout is fixed in the plugin's
  ports; a 6-channel build is a const change, but the screen layouts
  aren't.

## Risks

- **Two-device cue routing** (laptop speakers plus USB headphones) is
  where DJ apps get bug reports. Keep step 1 to one interface first.
- **Latency:** 512-frame blocks (11 ms) are the demo setting. 256 had one
  underrun in 42 s on the desktop. Cueing with 11 ms is fine; scratching
  wants 256 or less. Measure on the Pi.

## How we'll know

- E2E: cue routes to phones only; meters read the right level for a known
  tone; the limiter holds a +6 dB input under 0 dBFS.
- A full one-hour mix on the desktop with a controller, no mouse, no
  underrun.

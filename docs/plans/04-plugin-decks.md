# 04 · Plugin decks

A deck slot can hold anything that makes sound:
- a freedj deck;
- a drum machine;
- a sampler;
- a synth playing a loop;
- a stems player.

"Plugin decks" is the feature DJ apps don't have. This plan is what a
non-freedj deck needs in order to be played like a deck, not just loaded.

## Where it stands

- Any CLAP plugin loads as a `[[deck]]`: instruments and effects, with
  zero or more inputs (the declared port count is passed; unused ports get
  silence).
- It gets the host transport each block (03, built). Overdeck Click
  proves it in the demo and the tests.
- Its parameters can be scripted (`[[automate]]`, `target = "3"`).
- It runs through the mixer like any deck, with inserts.
- **What doesn't work:**
  - ODP controls (PLAY, CUE, jog, pads) reach only plugins with freedj's
    parameter names (`ParamAdapter`). Others log "deck: no Play
    parameter" and get nothing;
  - no notes: nothing sends MIDI to an instrument deck;
  - no screen: a non-freedj deck's tile says "deck D starting…" forever;
  - no plugin GUI (09).

## What a deck has to offer

Something to look at, something to press, and a sense of where it is in
time. For a freedj deck that is the screen, the keys, and the playhead.
For a plugin deck:

| | freedj deck | drum machine | sampler / loop deck | synth |
|---|---|---|---|---|
| Play / stop | PLAY | start / stop the pattern | play the loop | gate the arp |
| Cue | CUE | jump to bar 1 | jump to start | — |
| Pads | hot cues | patterns / mutes | slots | chords / notes |
| Jog | scrub / nudge | swing? nothing | scrub the loop | filter? nothing |
| Fader | pitch | — (clock tempo) | pitch or — | — |
| Screen | its own | step grid, pattern | slot grid, waveform | its GUI or params |

## The plan

### Step 1: a generic deck card (done 2026-11-28, read-only: the parameters show but can't be turned yet)

When a deck has no screen, its tile shows a **card**:
- the plugin's name;
- the playing state (from the transport);
- the current bar and beat (from the clock);
- up to 8 parameters.

The parameters are chosen in config (`show = ["Pattern", "Swing",
"Level"]`), or default to the first 8 automatable ones. The card's
parameters use the same `Controls` as the mixer (knobs, choices), so they
are touchable and automatable. This removes "starting…" forever and makes
every plugin playable from the screen.

### Step 2: controls by mapping

Extend `ParamAdapter` from a fixed name list to a **mapping per deck**:

```toml
[[deck]]
plugin = "~/.clap/DrumMachine.clap"
[deck.map]
play   = "Run"          # PLAY toggles this parameter
cue    = "Reset"
pad1   = "Pattern 1"    # pads set or trigger parameters
pad2   = "Pattern 2"
jog    = "Swing"        # relative: jog ticks move it
```

Unknown controls are dropped quietly: no warning for a deck that never
had a Play parameter. Presets for common plugins can ship as
`maps/<plugin-id>.toml`.

### Step 3: notes

- **Pads as notes:** a deck can map pads to MIDI notes (`pad1 = { note =
  36 }`). The host sends `CLAP_EVENT_NOTE_ON` / `NOTE_OFF` in the deck's
  event ring, beside the parameter events. That covers drum pads and
  one-shot samplers.
- **MIDI through:** a surface's MIDI (a pad controller, a keyboard) routes
  to a deck's note input: `[deck.midi] from = "Launchpad"`.
- **Quantized pads:** a pad press waits for the next 1/16 (or beat) from
  the clock (03 step 5), with a setting per deck.

### Step 4: the ODP extension (freedj, and anyone)

ARCHITECTURE §9 step 2, now needed by plugin decks too.

- Overdeck exposes `com.audiodestrukt.odp` as a CLAP extension.
- A plugin that implements it gets ODP directly:
  - every key;
  - jog ticks;
  - pads;
  - browse.
- It answers with:
  - lamps;
  - levels;
  - and (03 step 3) its tempo and beat.

With it:
- freedj's hot cues, loops and browse work from hardware;
- third-party plugins can opt in;
- the host can get a deck's state back for the tempo master.

**Spec first:**
- the control set, from `crates/odp`;
- the lamp set;
- the status struct;
- a version.

Keep it tiny and documented, so writing a plugin "for Overdeck" is a
small header.

### Step 5: decks we write

These are the first real plugin decks, which also prove the platform:
- **The sampler deck** (freedj #24): auto one-shots, quantized triggers,
  cue sequencing. Built as a CLAP with the ODP extension and its own
  screen (the display contract).
- **A drum machine deck:** a small step sequencer with a 16-step grid,
  4–8 sample voices, patterns on pads, and synced to the transport. It's
  the demo of "a drum machine as deck D", so it should look good on the
  aio screen. Overdeck Click grows into it, or stays as the test plugin.
- **A loop deck:** a WAV loop that stretches to the clock, started on the
  bar, with the jog scrubbing it. It may be freedj's sampler with one slot.

### Step 6: plugin screens

A plugin can draw its own screen into the display contract (`crates/display`),
as freedj does. That is the Overdeck-native path:
- the same tile;
- touches sent back;
- no window.

Document the contract for third parties: a C header, and a Rust crate
that is already a crate. The plugin GUI (its own editor window) is 09.

## Open questions

- **Is "deck" the right word** for a drum machine? On screen it is a tile
  and a channel; "deck D" in config is fine.
- **Per-plugin map presets:** ship ours, accept community ones, or keep
  them in the set file only?
- **Instruments with no transport following:** do we send them MIDI clock
  instead? (03 step 6.)
- **One instrument across two channels,** for example a drum machine with
  separate kick and hats outs: map multiple output ports to channels.

## Risks

- **Scope:** writing a good drum machine is its own product. Keep ours
  small, so it proves the slot; don't let it compete with real ones.
- **The ODP extension is an API others may build on.** Version it from the
  first release, and keep v1 small.

## How we'll know

- `demos/aio-link.toml`'s deck D shows a card with live bar/beat and
  knobs.
- A third-party CLAP drum machine (a free one, to pick) is played from
  pads on a MIDI controller, in time, with a map file and no code.
- freedj's hot cues work from a MIDI controller through the ODP
  extension.

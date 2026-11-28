# 08 · Stems

"Stem splitting maybe." Most of the stem work already exists in freedj.
BOOTH-HOST §2 covers stems for real decks in the booth. This plan is
what Overdeck adds on top: stems as a mixer feature rather than something
inside each deck, plus the order of work.

## Where it stands (freedj, per its FEATURES.md)

- **Plays OverCue Desktop's prepared stems** with mute, solo and level per
  stem. They come from a local stick or a linked player's.
- **Splits on the device** with HTDemucs, just ahead of the playhead.
  Native Rust or ONNX:
  - Linux desktop: measured;
  - Pi 5: 6.0 s a chunk, real time when cooled, 0.8× uncooled;
  - iPad Air: works.
- **stemd server and client:** stems over the network, split by another
  OpenDeck or a GPU box. In a loopback test the stems played 2.4 s after
  the load.
- **In Overdeck:** a freedj deck's stems work inside the deck, through
  its own STEMS panel on its screen. Overdeck just hears the deck's
  stereo out.

## Three ways stems could live in Overdeck

| | A: in the deck (today) | B: stems as mixer channels | C: a stem strip per channel |
|---|---|---|---|
| What the DJ sees | the deck's STEMS panel | each stem is its own mixer channel (drums A, bass A…) | each channel strip has 4 stem faders / mutes |
| Audio path | deck → stereo → mixer | deck → 4 stereo outs → 4 mixer inputs | deck → 4 stereo outs → one channel that sums them |
| EQ / FX per stem | no | yes | FX on a stem, maybe |
| Plugin work | none | freedj exposes stem outputs as ports | same, plus the mixer takes 4×N inputs |
| Screen | deck's own | needs a wider mixer | fits the existing strip with a row added |

**Recommendation:**
- keep **A** as the default, because it works and is simple;
- build **C** as the Overdeck feature: one row of 4 stem keys
  (drums / bass / melody / vocals) on each channel strip, mute or level;
- **B** is for performance users. It's a layout of the same ports, not a
  separate feature.

## The plan

### Step 1: stems as ports (freedj)

- freedj's plugin declares extra output ports, one stereo port per stem.
  They are optional: inactive unless the host activates them, so DAWs
  that ignore them see only the main out.
- The main out stays the full mix (stems summed, or the original).
- **Overdeck:** a deck's `stems = true` routes the 4 ports into the mixer.

### Step 2: the stem strip (mixer)

- **Mixer plugin:** each channel takes either 1 port (stereo) or 4
  (stems). That is a lot of ports: 4 channels × 4 stems = 16 stereo
  inputs. CLAP allows it; check nih-plug's aux port limits.
- **Alternatively,** Overdeck sums the stems itself before the mixer
  (host-side, like meters in 02). The stem keys are then host controls,
  not mixer parameters, and no mixer change is needed.
- **Plan:** host-side first. It's smaller, and it works with any mixer.
- **Screen:** 4 small keys per strip, lit when on. Hold one for solo.

### Step 3: the gestures

DJ stem gestures that make it a performance tool, not a mixing console:
- **Acapella out / instrumental in:** a single key that swaps vocals
  between two decks on the bar (clock, 03).
- **Drums swap:** like the bass swap, done on the bar.
- **Stem FX:** an echo on vocals only. It needs B's routing or a per-stem
  insert.

All of these are clock-quantized, which is where the host clock pays off
again.

### Step 4: real decks (BOOTH-HOST §2)

That document covers this; repeated here so the plan is in one place:
- decks that take stems: serve them (stemd → OverCue CDJs);
- stock decks, fixed mixes: a premixed file served over NFS;
- live stems: the CDJ as a controller, with freedj playing;
- fallback: the shadow deck (a mirror plus our stems under its playhead).

### Step 5: where the splitting runs

- **Laptop:** on the device, ahead of the playhead, as freedj does now.
- **Pi:** too slow without cooling to split a whole set live. Instead,
  split on import (07 step 3), or use a stemd server on the network.
- **The booth host** as a stemd server: Overdeck on a laptop serves
  stems to every OpenDeck and OverCue CDJ in the booth. That is already
  freedj's server, run by the host.

## Open questions

- **Is the stem strip worth the screen space** on a 1024×600 unit? Maybe
  only on the MIXER tab.
- **Licensing of stems from streaming** (07): no stems on Spotify tracks.
  Others are to be asked.
- **Model:** HTDemucs is 4 stems. Some apps now do 5–6 (piano, guitar).
  Stay at 4.

## Risks

- **CPU:** splitting plus four decks plus the mixer on a Pi is too much.
  Splitting has to be done before the set, or off-box.
- **Phasing between a split and the original** when switching mid-track
  (freedj's "ORIGINAL HERE"): it is fine when the split is the only thing
  playing.

## How we'll know

- Two freedj decks with prepared stems: the vocals on A are muted and the
  vocals on B brought in on the bar, from one key, with nothing audible
  out of time.

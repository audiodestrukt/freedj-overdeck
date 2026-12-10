# A handheld (R36S)

Overdeck runs on a game handheld with no desktop: a freedj deck plays
through the mixer, and the handheld's screen shows the deck's own screen
(waveform, track, time, BPM) or the mixer, driven by the pad.

Tested on an R36S: RK3326 (four Cortex-A35s), 1 GB RAM, 640×480,
EmuELEC 4.7. Other RK3326 handhelds running EmuELEC or ArkOS (RG351,
R33S, …) should work the same way.

## What runs

- `overdeck`: the host, with the sound card (ALSA).
- `OpenDeck.clap`: the freedj deck, as a plugin inside it. There is no
  window system, so it opens no window. It draws its screen into memory
  Overdeck shares with the handheld screen (the display contract, see
  [ARCHITECTURE.md](../ARCHITECTURE.md)).
- `overdeck-handheld`: the screen. It draws with SDL straight to the
  display (KMSDRM) and reads the pad. Overdeck starts it with
  `screen = "handheld"`.

The deck draws in software (SDL), at 20 frames a second. Its usual GPU
path (wgpu) can't open the R36's GL driver (libmali). It tries that
first, and falls back to software when it fails. `OPENDECK_RENDERER=sdl`
skips the try. Drawing takes about 40 ms a frame on one core. The audio
stays clean while it draws: a 90-second run came back CLEAN, with 0 gaps
and p99 38% of the callback budget.

## Build

```sh
tools/pi/build.sh              # needs Docker; freedj-3000 beside this repo
```

This cross-compiles everything for aarch64 into `target/pi/overdeck-pi/`:
`overdeck`, `overdeck-handheld`, `OverdeckMixer.clap`, `OverdeckClick.clap`
and `OpenDeck.clap`. The freedj plugin is built with its `sdl` feature
(the software fallback above). libstdc++ is linked in statically, because
EmuELEC's is older than the build's.

## Install

Copy `target/pi/overdeck-pi/` to the handheld's internal storage, for
example `/storage/overdeck/`, along with a track and this config
(`demos/handheld.toml`):

```toml
panel   = true
screen  = "handheld"
display = true          # the deck draws its screen into the handheld's
block   = 256

[clock]
bpm = 124

[[deck]]
plugin = "OpenDeck.clap"
track  = "track1.mp3"

[mixer]
plugin = "OverdeckMixer.clap"
inputs = [0]
out    = [0, 1]
```

The SD card's ROMS partition (vfat) works too, if it is healthy. A card
with filesystem errors gets mounted read-only, and the binaries then fail
with I/O errors. Run `fsck.vfat` on it from a PC.

## Run

EmulationStation holds the display (and plays its demo videos), so stop
it first and start it again afterwards:

```sh
#!/bin/sh
cd /storage/overdeck
systemctl stop emustation
export SDL_VIDEODRIVER=KMSDRM OVERDECK_FULLSCREEN=1
export OPENDECK_STRETCH=wsola OPENDECK_MLOCK=0 OPENDECK_RENDERER=sdl
export OVERDECK_CONFIG_DIR=/storage/overdeck HOME=/storage/overdeck
./overdeck run handheld.toml
systemctl start emustation
```

`OPENDECK_STRETCH=wsola` is required: Rubber Band's R3 key lock is over
the R36's budget. `OPENDECK_MLOCK=0` avoids locking the deck's memory on
a 1 GB device. `--seconds N` stops the run after N seconds and prints the
CLEAN / NOT CLEAN report.

## The pad

| | Deck view | Mixer view |
|---|---|---|
| ◄ ► | the deck to show | the channel |
| L1 / R1 | the control | the control |
| ▲ ▼, left stick | move the control | move the control |
| A | PLAY / pause | PLAY / pause the channel's deck |
| B (held) | CUE | CUE |
| X | the control back to its default | the same |
| Y | to the mixer view | to the deck view |
| START + SELECT | quit (Overdeck stops) | the same |

The deck view shows the picked deck's own screen across the top. Under it
are its state, time, the tempo, its channel meter, and the control under
the cursor. It is the first view when the decks have screens
(`display = true`). Without `display`, the handheld shows only the mixer
view.

The pad mapping comes from the OS's SDL controller database
(`/storage/.config/SDL-GameControllerDB/gamecontrollerdb.txt` on EmuELEC),
because SDL doesn't read it by itself. `SDL_GAMECONTROLLERCONFIG_FILE`
names another file. A pad with no mapping is logged with its GUID. A
keyboard works too: arrows, Q / W, Space, C, R, D (view), Esc.

## Limits

- One deck on screen at a time. The deck draws its screen at 640×375,
  its own shape at the handheld's width.
- The R36 has no touch screen, so the deck's own on-screen buttons can't
  be pressed. PLAY and CUE come from the pad.
- ALSA on the R36 refuses 256-frame buffers. Overdeck falls back to the
  device's own size (1024 frames, about 21 ms), so the latency is that,
  not `block`.

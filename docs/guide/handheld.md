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

Keep it all on internal storage, not the ROMs card. A FAT card with
errors gets remounted read-only at the first bad read, and a card whose
filesystem is bigger than the card (a fake-capacity card) gets those
errors for good; then whatever runs from it fails partway.

Then the Ports menu entry, from `tools/handheld/`:

| File | Goes to |
|---|---|
| `Overdeck.sh` | `/storage/overdeck/Overdeck.sh` |
| `install-port.sh` | `/storage/overdeck/install-port.sh` |
| `overdeck-port.service` | `/storage/.config/system.d/overdeck-port.service` |

```sh
systemctl daemon-reload
systemctl enable --now overdeck-port
```

EmulationStation lists the Ports menu from `/storage/roms/ports_scripts`,
which is on the ROMs card. The service copies `Overdeck.sh` there at every
boot, after the card mounts and before EmulationStation starts. So any
card you put in gets the Overdeck entry, and with no card the entry goes
into internal storage's own `/storage/roms`. Change the launcher in
`/storage/overdeck`, not on the card: the next boot (or `systemctl
restart overdeck-port`) copies it over.

## Run

**Ports → Overdeck.** START + SELECT quits back to EmulationStation.
Each run's log is `/storage/overdeck/log.txt` (the one before,
`log.prev.txt`); it ends with the CLEAN / NOT CLEAN report and the exit
code.

The launcher sets:

```sh
export SDL_VIDEODRIVER=KMSDRM OVERDECK_FULLSCREEN=1
export OPENDECK_STRETCH=wsola OPENDECK_MLOCK=0 OPENDECK_RENDERER=sdl
export OVERDECK_CONFIG_DIR=/storage/overdeck HOME=/storage/overdeck
./overdeck run handheld.toml
```

`OPENDECK_STRETCH=wsola` is required: Rubber Band's R3 key lock is over
the R36's budget. `OPENDECK_MLOCK=0` avoids locking the deck's memory on
a 1 GB device. `OPENDECK_RENDERER=sdl` skips the GPU try (above).

From a shell instead, stop EmulationStation first (it holds the display)
and start it again afterwards: `systemctl stop emustation`,
`/storage/overdeck/Overdeck.sh`, `systemctl start emustation`.
`./overdeck run handheld.toml --seconds N` stops after N seconds and
prints the report.

## The pad

Y steps through the views:

| View | What it shows |
|---|---|
| MIXER | each channel's strip (fader, EQ, filter, trim) and meter, the master, the crossfader |
| WAVES | a lane per deck: its live waveform (what it plays, as the host hears it), PLAY / STOP, time, pitch, meter; the crossfader |
| METERS | the decks left to right, each with its meter and fader, then the master's L / R meters; the crossfader |
| DECK | the picked deck's own screen (only with `display = true`) |

`OVERDECK_VIEW=mixer`, `waves`, `meters` or `deck` picks the first view. The
TrimUI launcher starts on WAVES; otherwise it's DECK when the decks have
screens and MIXER when they don't. A deck draws its screen only while the
DECK view shows it, so the other views cost the decks nothing.

| | Deck view | Other views |
|---|---|---|
| ◄ ► | the deck to show | the channel |
| L1 / R1 | the control | the control |
| ▲ ▼, left stick | move the control | move the control |
| either stick ◄ ► | the crossfader | the crossfader |
| A | PLAY / pause | PLAY / pause the channel's deck |
| B (held) | CUE | CUE |
| X | the control back to its default | the same |
| Y | the next view | the next view |
| START + SELECT | quit (Overdeck stops) | the same |

A stick moves the crossfader rather than placing it. The further you tilt
the stick, the faster the crossfader moves: tilt it a little to blend, or
push it all the way over to cross in about a third of a second. Let go and
the crossfader stays where it is. The mixer view draws the crossfader
across its bottom, and the deck view draws a small one under the deck's
screen.

The deck view shows the picked deck's own screen across the top. Under it
are its state, time, the tempo, its channel meter, and the control under
the cursor. It is the first view when the decks have screens
(`display = true`).

The pad mapping comes from the OS's SDL controller database
(`/storage/.config/SDL-GameControllerDB/gamecontrollerdb.txt` on EmuELEC),
because SDL doesn't read it by itself. `SDL_GAMECONTROLLERCONFIG_FILE`
names another file. A pad with no mapping is logged with its GUID. A
keyboard works too: arrows, Q / W, Space, C, R, D (view), Esc.

## As a mixer for XDJ-1000MK2s

The handheld mixes real players whose audio comes over the network
(AES67), with no audio interface: `demos/handheld-xdj.toml`. Each player
is a FOLLOW deck: its waveform and playhead come over Pro DJ Link, its
audio from its own stream.

1. The handheld and the players on one network. Pro DJ Link needs the
   handheld on the players' network (a USB Ethernet adapter on the OTG
   port, or Wi-Fi on the same LAN).
2. Copy `demos/handheld-xdj.toml` to `/storage/overdeck/handheld.toml`
   (the config the Ports launcher runs). Set `follow` to the players'
   numbers. It runs at 44.1 kHz, the rate the XDJ's stream carries.
3. On each player (freedj-xdj), send its audio to the handheld:

   ```sh
   python3 host/xdj_freedj.py aes67 <handheld's IP>
   ```

   With no port, a player sends on 5002 + 2 × its player number (player 1
   on 5004, 2 on 5006, …), following the number if it changes. The
   config's `net_input = "auto"` listens on each FOLLOW deck's player's
   port, so nothing needs matching by hand.
4. Ports → Overdeck. The log says `net_input 0.0.0.0:5004: RTP from …`
   when a stream arrives, and warns of lost packets and underruns every
   10 seconds while there are any.

Each stream locks onto the first player it hears. A player sent to
another's port by hand (`aes67 <ip> <port>`) is ignored there, with a
warning, rather than mixed in. `net_latency_ms` (60) is how much of each stream is queued
against the network's jitter: raise it if the log shows underruns over
Wi-Fi. That adds to the R36's own output latency (about 21 ms).

### Players that come and go

`demos/handheld-players.toml` doesn't fix the players: its `[players]`
makes a FOLLOW deck for player 1 and player 2, each hidden until that
player is on the network. Plug an XDJ in and, within a couple of seconds
of its first Link keep-alive, its channel appears in the mixer view and
its deck joins the deck view (◄ ►); unplug it and both go about five
seconds after its last. With no player on the network, the screen says
so. Start each player's stream as above (a player forgets it when it
restarts).

With `net_input = "auto"` Overdeck also asks each FOLLOW deck's player for
its stream: every 2 s it sends the player a small unicast request on UDP
5002 ("send to me, on your port, for the next 6 s"; the format is in
`crates/overdeck/src/stream_req.rs`), and says stop when it quits. A player
that understands it needs no `aes67 <ip>`. It sends to one mixer: the one
started last takes the stream, and when it quits the stream goes back to
one still asking. A player that doesn't understand it ignores it.

Over Wi-Fi, the players' broadcasts (keep-alives, beats) are lost for
seconds at a time. A FOLLOW deck hears its player's status, sent straight
to it, and tells Overdeck through the display contract whether the player
is there and playing; Overdeck goes by that, and by the broadcasts only
when the deck isn't saying.

The decks share one Link player number: the first claims it (to be sent
the players' status and to ask their databases) and the others use it, so
the handheld takes one slot of the four a network with an XDJ-1000MK2
allows, however many players it follows. A deck whose player isn't there
loads nothing, so it costs little memory, and it doesn't draw.

The clock follows the players (`[clock] follow`, on with `[players]`):
the header's tempo and beat are the playing player's, and they stop when
nothing plays, as every tempo-synced plugin does with them.

Only the deck on screen draws: the handheld tells each deck when it is
showing it (the display contract's watch count), and the others skip
their frames. In the mixer view no deck draws.

Two decks each drawing their screen in software is about twice the CPU
of one. Only the one on screen draws now, but a deck that is loading a
track still works hard (about half a core while it fetches and decodes). If the audio report shows gaps, set `display = false`: the
handheld then shows the mixer view only.

## TrimUI (Brick, Smart Pro)

The same aarch64 build runs on a TrimUI on its stock firmware (Allwinner
A133P, 1024×768: the handheld's 640×480 screen scaled up, both 4:3), as
the mixer for the players over Wi-Fi (`tools/trimui/handheld.toml`:
`demos/handheld-players.toml` with 120 ms of network queue).

```sh
tools/pi/build.sh <freedj-3000>
tools/trimui/package.sh [--dial <this computer's IP>]   # needs patchelf
```

Unzip `target/trimui/overdeck-trimui.zip` onto the card's root (it holds
`Roms/`), merging. It appears under Ports as Overdeck. The build wants
glibc 2.36, newer than TrimUI's, so the package brings its own: the
binaries' interpreter is `/tmp/overdeck-ld.so`, which the launcher copies
there, and TrimUI's own SDL (it has the display driver) and ALSA are used.
The launcher turns Wi-Fi power save off and holds off sleep while it runs.
`--dial` adds freedj's development shell (it calls that computer on port
4448). The log is `Roms/ports/overdeck/log.txt`.

## Limits

- One deck on screen at a time. The deck draws its screen at 640×375,
  its own shape at the handheld's width.
- The R36 has no touch screen, so the deck's own on-screen buttons can't
  be pressed. PLAY and CUE come from the pad.
- ALSA on the R36 refuses 256-frame buffers. Overdeck falls back to the
  device's own size (1024 frames, about 21 ms), so the latency is that,
  not `block`.

# Overdeck architecture

Overdeck is a host for decks. A product is a config: a Pi 5 with two jogs
runs two freedj-3000 decks; the same Pi with four runs four; a laptop DAW
runs the same decks as plugins. freedj stays a deck (no mixer: routing and
mixing belong to whoever hosts the decks).

```
            ┌──────────────────────── Overdeck (one process) ───────────────────────┐
 hardware   │  surface drivers          router            decks (plugins)          │
 ─────────► │  gpio · i2c · spi ──ODP──► deck map ──ODP──► freedj (CLAP)  ──audio─┐  │
 jogs, keys │  midi · usb · wire        (config)           freedj (CLAP)  ──audio─┤  │
            │        ▲                                      unit (built in) ─audio─┤  │
 lamps,     │        └──────────ODP (lamps, levels)─────────────┘                 │  │
 screens ◄──│  display sinks ◄── frames (shared buffers) ◄── decks                 ▼  │
            │  hdmi · spi lcd                                     engine: route → device
            └───────────────────────────────────────────────────────────────────────┘
```

## 1. Who owns the hardware: the host does

**Decision: every bus belongs to the host. Decks never open SPI, I2C or GPIO.**
A deck gets *what the controls mean* (ODP), never *how they were read*.

Why the host and not the deck:

- **One owner per bus.** Two decks on one Pi share an SPI bus, an I2C bus and
  a GPIO chip. If each deck opened them, they'd fight over chip selects and
  pins. With one owner there's one schedule and one place for timing.
- **Decks stay portable.** The same freedj plugin runs in Overdeck on a Pi,
  in REAPER on a laptop, and later in a hardware unit over USB. A deck that
  read SPI itself would only run where that SPI is.
- **Real-time is easier.** Polling a quadrature jog at 1 kHz or an SPI panel
  at frame rate is the host's job, on its own thread. The deck's audio thread
  only ever sees a ring of ODP events.
- **The work isn't lost.** freedj already reads hardware in-app: the
  CDJ-3000 sub-CPU over SPI, the XDJ panel, PCF8574 key boards from
  `controllers.toml`. That code moves into Overdeck surface drivers (or a
  crate both share). freedj-the-appliance keeps using it, and Overdeck gets
  it too.

**Passthrough, the escape hatch.** Some panels have a protocol so tied to
one deck that splitting it is pointless. For those a driver can *lease* a
raw bus to one deck, declared in the config. It's the exception and it
costs that deck its portability. The aim is that every panel ends up as a
driver.

**Abstraction level.** Drivers speak normalized controls (`Play`, `Jog(ticks)`,
`Pitch(%)`, `Key(HotCue(3))`), not raw bits. A jog is ticks whether it came
from a quadrature encoder, an AS5600, an optical fin or a MIDI controller.
`crates/odp` defines the vocabulary; `crates/surface` defines the `Driver`
trait.

## 2. ODP: one protocol, every transport

`crates/odp` is the contract between hardware and decks: `Input` (deck,
control) going in, `Output` (lamps, levels, frame-ready) coming back. It
has a fixed little binary codec (`[len][kind][deck][payload]`) and is
`no_std`, so a microcontroller speaks the same frames as the Pi.

ODP is carried every way a deck can be reached:

| Carrier | Where | Status |
|---|---|---|
| CLAP parameter events | freedj's plugin today (Play, Cue, Touch, Pitch, Platter) | **working** (`ParamAdapter`) |
| CLAP extension `com.audiodestrukt.odp` | a deck that takes ODP directly: every key, jog ticks, lamps back | next (needs a small freedj plugin change) |
| bytes over a stream | USB vendor endpoint, UART, socket, SPI to a small board | codec + `surface::Wire` driver working |
| shared memory | a deck in its own process (crash isolation) | later |

Today's freedj plugin only exposes five parameters, so keys past the
transport (hot cues, loops, browse) need the extension. The parameter path
also limits the jog: Platter is a position with a ±8 s range, so a long
spin snaps back. The extension sends ticks, which removes both limits. It's
the first freedj-side change to make.

## 3. Screens

A freedj deck on its own opens a window (its winit loop, inside the
plugin). That's fine on a desktop. On a Pi kiosk (cage shows one window)
it isn't: four decks means four windows fighting for one screen, and no way
to put a deck's screen on the GC9A01 in its jog.

**The display contract (`crates/display`, built).** The host makes one
screen per deck before the decks start: a file in shared memory under
`$XDG_RUNTIME_DIR` with a header, a ring of touches and one RGBA frame,
sized by the host. It names them in `OVERDECK_DISPLAY`, a path template
where `{n}` is the deck's number. A deck that finds its screen opens no
window: it draws each frame off-screen with its own renderer, reads it back
and copies it in (a seqlock, so a reader never shows a torn frame). The
unit's screen (`overdeck-panel --screens`) shows each deck's newest frame
in its tile and writes the touches on a tile into that deck's ring, in the
frame's 0..1 coordinates; the deck plays them back as its own pointer. The
deck stays the only thing that draws its screen, so it is pixel-for-pixel
the deck's, and the host only decides where it goes.

A deck needs no window system for this. On a handheld under KMSDRM there
is no X11 or Wayland, so freedj's deck loop runs without one and still
draws into its screen. It uses wgpu off-screen, or SDL's software renderer
where wgpu can't open the GPU (the R36S's libmali EGL), at 20 frames a
second. `overdeck-handheld` (`screen = "handheld"`) shows one deck's
640×375 screen at a time; see [the guide](guide/handheld.md).

It is a file and an environment variable, not a CLAP extension, because
nih-plug (freedj's plugin framework) can't offer custom CLAP extensions;
the contract is the same either way. Measured on the desktop: two decks at
496×291 draw at 60 fps each (about 35 MB/s of frames). The Pi 5 cost is
still to measure.

What's next is more sinks, which put frames where they belong:

- **HDMI:** one compositor layout, e.g. four deck screens tiled on one 1080p
  panel;
- **SPI LCDs:** each jog's round screen. This is the host's job for the
  same bus reasons as in §1.

**Without it, `dock = true`.** freedj's `OPENDECK_TILE=N` makes each deck
open its window in its Nth of the screen width, side by side. Overdeck sets
it, and on Wayland moves the decks to XWayland so they can place their
windows. These are separate windows (`overdeck run --aio --windows`).

## 4. Small boards: units, a lighter plugin

CLAP is a light C ABI. What's heavy about freedj-as-CLAP is freedj itself
(wgpu, egui, 160 MB). A Pi Zero or an RP2350 can't load that, and an MCU
can't load anything dynamically.

So the second plugin kind is a **unit**: a Rust trait, not a shared library.

```rust
pub trait Unit {
    fn activate(&mut self, sample_rate: u32, max_block: usize);
    fn input(&mut self, c: odp::Control);              // controls, as ODP
    fn process(&mut self, out: &mut [[f32; 2]]);       // one block, no allocation
    fn output(&mut self, sink: &mut dyn FnMut(odp::Output)) {}   // lamps, levels
}
```

- **Linked in, not loaded.** A board's firmware or Overdeck's own binary
  registers its units at build time; nothing needs dlopen.
- **The same unit everywhere.** On a desktop a thin wrapper exposes a unit
  as CLAP (nih-plug does the work), so it runs in a DAW. In Overdeck a unit
  sits beside CLAP decks in the same engine. On an MCU it's the firmware's
  audio callback.
- **What fits:** a WSOLA deck engine (freedj's pure-Rust stretcher already
  runs at 3.6 % of a Pi Zero W core), samplers, the jog/transport rules,
  meters. A full freedj deck with its GPU UI stays a CLAP plugin on
  Pi 5-class boards.
- **Later, if wanted:** WebAssembly units for sandboxed, downloadable
  units on mid-size boards. I wouldn't start there: the DSP cost and
  real-time behaviour need measuring first.

This also gives freedj a cleaner core. Lifting the deck engine into
`Player`/`Output`/`Clock` crates (freedj's player-crate plan) is the same
cut as "a deck as a unit".

## 5. Over USB, Overbridge-style

Elektron's Overbridge is proprietary and undocumented. Its machines show up
in a DAW as plugins, with multichannel audio and parameter control over
USB, via Elektron's own driver and engine. We don't know how it works
inside and we won't take it apart (the same clean-room rule as for
Pioneer's firmware). Here is how Overdeck would get the same effect with
open pieces.

**The board is a USB composite gadget.** A Pi 4/5 USB-C port, a Pi Zero, or
an RP2350 runs in device mode (Linux `configfs` gadget; TinyUSB on an MCU)
and exposes:

1. **USB Audio Class 2**, class-compliant, needing no driver anywhere:
   the deck's stereo out (and stems, as more channels) to any computer;
2. **a vendor-specific bulk interface** carrying ODP frames both ways
   (controls in, lamps and levels out), plus display frames on their own
   endpoint;
3. optionally **USB MIDI**, so a plain DAW can map it with no plugin at all.

**On the computer**, a tiny "Overdeck link" plugin (CLAP/VST3) opens the
vendor interface with libusb and makes the hardware deck look like a local
one: its parameters are ODP and its GUI shows the deck's display frames.
The audio arrives through the OS as UAC2, with no clock to fight. A later
version can carry audio inside the vendor stream as Overbridge does, at the
price of resampling against the host clock.

The hard part of Overbridge-style integration is clocking and latency, not
the protocol. Starting with class-compliant UAC2 for audio and keeping the
custom part to control and display avoids almost all of it.

## 6. Mixing

Overdeck has a mixer stage: one plugin whose input ports are fed by decks
(`[mixer] inputs = [0, 1]`), with its output routed to the device. Any
CLAP mixer can sit there. `crates/mixer` is the reference one, a test
instrument: Trim, a three-band isolator EQ, Faders, a constant-power
Crossfader. Decks without an `out` feed only the mixer. Any plugin's
parameter can be scripted with `[[automate]]` (set or ramped, in the
parameter's own units). Later the same router takes ODP for the mixer's
controls from hardware: faders and EQ knobs are surface drivers too.

## 7. Real decks beside plugin decks

Overdeck has to work in every rig: plugin decks alone, real players (an
XDJ, a CDJ) alone, or both side by side in one mixer and one screen.

**Decision: every slot is a freedj plugin; what changes is what feeds it.**
A slot is either

| | plugin deck | mirror deck |
|---|---|---|
| plays | its own tracks | nothing: it follows Link player N |
| screen | its own state | the real player's state, with that track's waveform and grid fetched from it |
| audio out | its own playback | the slot's audio input passed through (the real player's S/PDIF or line out), or silence when the player is cabled to a hardware mixer |
| controls | ODP from jogs and keys | none (the real player has its own) |

```toml
[[deck]]                      # a freedj deck
plugin = "OpenDeck.clap"

[[deck]]                      # mirrors the XDJ on Link player 2
plugin = "OpenDeck.clap"
follow = 2
input  = [2, 3]               # its audio: the interface's inputs 3 and 4
```

Why the plugin and not a mirror built into Overdeck: the skins, the
waveform renderer and the Link database client are freedj's. A built-in
mirror would be a second deck renderer to keep matching the real screen,
and a freedj mirror also runs outside Overdeck (on its own, on an iPad).
Overdeck never learns what an XDJ is: it routes audio and screens.

**Link carries no audio**, only state and library data, so a real player's
sound reaches Overdeck on a cable: line out into an interface, or its
digital out (coax S/PDIF on the XDJ-1000 and CDJ-3000) into an S/PDIF
input. A digital input runs on the player's own crystal, so an input that
is not on the output device's clock needs asynchronous rate conversion
(ASRC) to the output clock; one interface doing both in and out has one
clock and needs none.

**How exact a mirror is.** An XDJ-1000 tells Link its beat number, its
pitch and when each beat lands; only a CDJ-3000 sends its playhead in
milliseconds. So a mirror of an XDJ is right at every beat and runs on at
the pitch between them: a cue, a scratch or a nudge inside one beat shows
at the next. While paused it knows the beat, not where in it.

**Link belongs to the host, later.** Today each freedj deck runs its own
Link stack (two decks in one process collide on the dbserver port, §8). As
with every other bus (§1), the end state is one Link node per box: a
player number per slot, one media server, one status feed that plugin and
mirror decks both read. A mirror only listens, so it doesn't wait for this.

**One clock per box.** Ableton Link already works this way. The host owns
the clock (`crates/overdeck/src/clock.rs`) and gives every plugin a CLAP
transport each block. The clock runs free, or on Ableton Link: one peer,
asked for the beat at the moment each block is heard. Pro DJ Link becomes
another source of the same clock (a CDJ as tempo master, beat packets
smoothed into it), and later an output (Overdeck announcing its clock as a
player). A freedj deck then follows the host's transport when hosted
(in Overdeck or a DAW) and runs its own Ableton Link only standalone.

## 8. What runs today

- `overdeck render`/`run` loads freedj-3000's CLAP, runs N decks, each
  with its own track (written into the plugin's state) and its own output
  channels, driven by scripted ODP inputs.
- Two decks through the reference mixer, with a scripted crossfade and
  bass swap, in `demos/two-deck-mix.toml`. It played live on the desktop's
  sound card with one ALSA underrun in 42 s at 256-frame blocks, and clean
  at 512 (the demo's setting; latency is the price, ~11 ms a block). A second end-to-end test checks that the crossfader selects
  each deck and that A's low kill removes the bass.
- An end-to-end test (`OVERDECK_E2E=1 cargo test`) runs two real decks: deck
  0 silent until its PLAY at 3 s, deck 1 silent until its PLAY at 8 s,
  each on its own channels of the mix.
- Hosting decks found two freedj bugs, now fixed in freedj 8fb195d. One is
  very likely REAPER's crash at quit:
  - every deck had its own wgpu instance;
  - plugin `destroy` returned before the deck was gone.

- `follow = N` makes a slot a mirror of Link player N (§7). The mirror
  takes PLAYER No. AUTO, so it never holds the number it mirrors.

**Known limits:**

- **Network services.** Two decks in one process share one set of network
  services: the second deck's media server can't bind the dbserver port.
  Each deck still claims its own Link player number.
- **Screens.** With `display = true` (`--aio`) the decks draw into the
  unit's screen (§3); otherwise they open their own windows.
- **Not on a Pi yet.** Nothing has been run on a Pi 5. Overdeck is pure
  Rust plus cpal (ALSA), but freedj's CLAP has to be built for aarch64.

## 9. Order of work

1. **Pi 5 bring-up:** build OpenDeck.clap for aarch64 and run two decks
   from `overdeck run` on the Pi's audio, under labwc.
2. **The ODP CLAP extension in freedj:** every key, jog ticks, lamps back.
3. **Surface drivers:** GPIO quadrature for the mini jog's two opto
   sensors, PCF8574 keys, MIDI; then the SPI panels moved over from freedj.
4. **Display sinks:** decks offscreen is done (§3); next, a kiosk layout
   on HDMI and a GC9A01 per jog.
5. **Units:** the trait, a WSOLA deck unit, the CLAP wrapper.
6. **USB gadget:** UAC2 + ODP vendor interface on a Pi/RP2350; the link
   plugin.
7. **Real decks (§7):** freedj's follow mode is done (`follow = N`; tested
   end to end on loopback and against a recorded XDJ-1000MK2, not yet a
   live player); next, audio inputs in the engine and the plugin's
   pass-through; then ASRC for an input on another clock; then host-owned
   Link.

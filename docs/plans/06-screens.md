# 06 · Screens

"Seeing multiple decks at once." Overdeck owns the screens. Every deck
draws into a buffer the host made, so one window can show any number of
decks, real and virtual, in any layout. This plan is for the layouts and
what they're for.

## Where it stands (built)

- **The display contract** (`crates/display`): a deck draws its screen
  off-screen into shared memory, and touches come back in the tile's
  0..1 coordinates.
- **The all-in-one screen** (`--aio`, 1024×600, `crates/panel`). Tabs:
  - DECKS: 2 side by side with the mixer under them, or 4 in a grid;
  - MIXER: column strips;
  - PERFORM: live 3-band waveforms from the decks' real output, with
    CUE / PLAY cards;
  - BROWSE: files to LOAD onto a deck.
- **The header:** the clock (tempo, − / +, beat dots, LINK n).
- **Not done:**
  - the 2-deck row-strip layout hasn't been screenshotted since the
    controls moved;
  - plugin decks without a screen show "starting…" (04 step 1 fixes it);
  - layouts are fixed in code;
  - no full-screen or second-monitor mode.

## What "several decks at once" is for

1. **Mixing:** both decks' waveforms, aligned on the beat, one above the
   other. This is the view DJs use most. PERFORM has the waveforms but
   doesn't align them to a shared beat ruler.
2. **Performance:** every deck's state at a glance (playing, loop, the
   next cue, the time left), plus big touch targets.
3. **The booth:** every player in the room, real or virtual, with their
   tracks and phrases (05).
4. **The deck itself:** a freedj deck's own screen, for when you drive it
   from a jog.

## The plan

### Step 1: the stacked waveform view (mixing)

- A new view, or what PERFORM becomes:
  - every deck's scrolling waveform on **one time axis**, centred on now;
  - beat and bar lines from each deck's grid, coloured per deck;
  - the host clock's bar line across all of them.
- **Where the data comes from:** freedj already has the analysis (detail
  waveform, grid). The host needs it per deck, as either:
  - the ODP extension's status (04: position, BPM, grid offset), with the
    waveform data read once per load from freedj's analysis cache; or
  - a "waveform" region in the display contract's shared memory.

  The first keeps the screen independent of how freedj draws.
- **Phase meter:** each deck's phase against the clock's beat, as on a
  CDJ's.
- **Test:** a screenshot test (`OVERDECK_SHOT`) with two decks synced: the
  beat lines coincide.

### Step 2: layouts as config

```toml
[screen]
size   = [1920, 1080]       # or "fit"
layout = "mix"              # mix | grid | perform | booth | custom
[[screen.area]]             # custom: rectangles of views
view = "waveforms"; rect = [0, 0, 1, 0.4]
[[screen.area]]
view = "deck"; deck = 0; rect = [0, 0.4, 0.5, 1]
```

- Presets for the common rigs:
  - 2-deck laptop;
  - 4-deck laptop at 1080p;
  - 1024×600 all-in-one;
  - 800×480 Pi panel.
- Views:
  - `deck` (a deck's own screen);
  - `waveforms`;
  - `mixer`;
  - `browse`;
  - `card` (04);
  - `clock`;
  - `meters` (02).
- Tabs, as in the aio, are a layout of layouts.

### Step 3: big screens and more of them

- **Full-screen at desktop resolution:** egui scales, but deck screens are
  1024×600 textures. Ask decks for their buffer at the tile's real size
  (the display contract has the size; freedj draws at any size).
- **Second monitor:** a second window with its own layout, for example
  decks on the laptop and waveforms on a TV.
- **A tablet as a screen:** the panel protocol is JSON lines over a socket.
  Over the network (WebSocket), a phone or iPad can show the mixer and
  cards. freedj already runs on iOS, but the panel is egui, so this is a
  web panel or a small app. Later, and only if the performance host wants
  it.

### Step 4: the booth view

- Every Pro DJ Link player on the network, real or ours:
  - player number;
  - track;
  - BPM;
  - playing;
  - MASTER;
  - time left;
  - phrase;
  - waveform.

  It is built from the host-owned Link node (05 step 5), or from FOLLOW
  decks until then.
- This is the "visualiser" framing of BOOTH-HOST §1. It works with no
  audio at all.

### Step 5: polish that sells it

- Track colours carried from rekordbox (freedj reads them) into tiles and
  waveforms.
- The time-remaining warning (blinking at 30 s, as on CDJs).
- A deck's tile glows while it's on air (its fader up and crossfader on
  its side), from the mixer's parameters.
- Dark and light themes. freedj has LIGHT MODE, so match it.

## Open questions

- **egui forever?** It's quick and runs on the Pi. A custom wgpu renderer
  (freedj has one) would match freedj's look and be faster for many
  waveforms. Stay on egui until it's measured to be too slow on the Pi.
- **How much of a deck's own screen to keep** when the stacked waveforms
  exist? A DJ may want only waveforms and cards, not four CDJ screens.
  Layouts make it a choice.

## Risks

- **GPU and memory on the Pi:** four 1024×600 RGBA textures at 60 fps is
  about 150 MB/s of uploads. Measure it, and drop to 30 fps or smaller
  buffers for off-focus decks.

## How we'll know

- **Screenshot tests** for each preset layout at its size, checked in.
- **On a Pi 5's 7" panel:** two decks plus waveforms plus the mixer at
  60 fps.

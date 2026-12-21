# Changelog

## [Unreleased]

### Added
- **A controller on another machine** (`[[midi]] udp = ":7000"`): a `[[midi]]` block listens for freedj's `opendeck-hub` instead of a port, so one DJ2Go plays two deck boxes and this mixer at once. `demos/dj2go-hub-mixer.toml` maps the DJ2Go's mixer half (channel volumes, crossfader, master, phones, PFL) by its real numbers. Tested: hub datagrams with the DJ2Go's channel A volume take over the fader and pull it down in a render.
- **The handheld's WAVES and METERS views** (Y steps through them; `OVERDECK_VIEW` picks the first): each deck's live waveform in a lane, and the decks left to right with their meters and the master's. The TrimUI starts on WAVES.
- **The handheld's crossfader on the sticks**: tilting either stick left or right moves the crossfader; the further you tilt, the faster it moves. Both views draw the crossfader.
- **Players asked for their audio** (`net_input = "auto"`): Overdeck sends each FOLLOW deck's player a request every 2 s (to its address, or by broadcast until its keep-alive is heard) (UDP 5002, a 6 s lease) to stream to it, and says stop when it quits. The mixer started last takes the stream; when it quits, the stream goes back to one still asking. Needs the player's firmware to answer it (`crates/overdeck/src/stream_req.rs` has the format).
- **FOLLOW decks over Wi-Fi**: the deck tells Overdeck whether its player is there and playing (the display contract's new followed word), from the status the player sends it; the broadcasts, which Wi-Fi loses for seconds at a time, are only the fallback.
- **`buffer`**: the sound card's buffer, apart from the block (a TrimUI's dmix needs 6144).
- **TrimUI** (Brick, Smart Pro): `tools/trimui/`, with its own glibc.
- **The clock follows the players** (`[clock] follow = "prodj"`, on with `[players]`): the tempo and beat of the player beating, stopped when none plays, so the handheld's header and every tempo-synced plugin go with the players instead of a free-running 120.
- **Players that come and go** (`[players]`): a FOLLOW deck for each
  player number listed, shown on the screen only while that player is on
  Pro DJ Link. Overdeck hears the players' keep-alives itself; plug an XDJ
  in and its channel comes up in the handheld's mixer and its deck in the
  deck view, unplug it and they go. Their audio comes by player number
  (`net_input = "auto"`). `demos/handheld-players.toml`.
- **Only the deck on screen draws.** The display contract has a watch
  count: a screen bumps it while it shows a deck, and a deck it stopped
  showing skips its frames (freedj's plugin). On the handheld that is the
  deck in the deck view; in the mixer view none.
- **Several AES67 streams in at once**: `net_input` takes a list of
  addresses, one stream each; stream k is inputs 2k and 2k+1. Or
  `net_input = "auto"`: each FOLLOW deck gets its player's stream, on
  port 5002 + 2 × the player number, where freedj-xdj sends when given no
  port. Two XDJs are two FOLLOW decks on the mixer with no audio
  interface and no ports to match (`demos/handheld-xdj.toml`, on the
  handheld).
- A Ports menu entry for the handheld that doesn't depend on the ROMs card
  (`tools/handheld`). Overdeck, its config, its track and its log stay on
  internal storage (`/storage/overdeck`), and a boot service copies the
  launcher into the Ports folder of whichever card is in. A broken,
  read-only or swapped card can no longer stop it from starting. Each run's
  log is `/storage/overdeck/log.txt`.
- A screen for handhelds (`crates/handheld`, `overdeck-handheld`): with
  `screen = "handheld"` the host starts it in place of `overdeck-panel`.
  It draws with SDL straight to the display (640×480, no desktop needed)
  and takes the pad: the clock and beat, a card per deck, a strip per
  channel (fader, EQ, filter, trim, meter) and the master. ◄► picks a
  channel, L1/R1 a control, ▲▼ or the stick moves it, A plays, B cues,
  START+SELECT quits. `tools/pi/build.sh` builds it; desktop CI skips it.
  It reads the OS's SDL controller database, so the R36S's pad is known.
- The deck's own screen on a handheld: with `display = true` the
  handheld opens on the picked deck's screen (freedj's waveform, track,
  time and BPM, drawn by the deck at 640×375), with its strip under it; Y
  switches to the mixer. freedj's deck draws it with no window system,
  in software (SDL) where its GPU path can't start (the R36's libmali).
  On the R36: CLEAN, 0 gaps, p99 33–38%. `tools/pi/build.sh` builds the
  freedj plugin with its `sdl` feature. Guide: `docs/guide/handheld.md`.
- The zips carry the mixer and the click as VST3 as well as CLAP, and
  on macOS as Audio Units (AUv2: `aufx OdMx Adst`, `aumu OdCk Adst`).
  The AUs wrap the CLAPs with clap-wrapper (`tools/au`); CI runs `auval`
  on both.
- A Pi build: `tools/pi/build.sh` cross-compiles Overdeck and the freedj
  plugin for a 64-bit Pi, in a container. Under emulation, the click renders
  through the mixer and the freedj plugin loads; not run on a Pi yet.
- The guide (`docs/guide/`): getting started, the configuration reference,
  the screen, MIDI and OSC, and the panel protocol.
- MIDI and OSC control. `[[midi]]` maps a controller's CCs, notes and
  pitch bend to any parameter (mixer, inserts, decks), with soft takeover,
  and to deck controls (PLAY toggles, CUE and jog touch held, relative
  jog, pitch). MIDI learn: right-click a control on the screen and move a
  MIDI control; learned mappings are kept in the config dir. `[osc]`
  listens on UDP (`/overdeck/mixer/A_Fader 0.8`, `/norm` for 0..1,
  `/overdeck/deck/0/play 1`, `/overdeck/tempo 124`) and sends changes and
  the clock back out. End-to-end tests: OSC and a virtual MIDI port each
  pull a fader down, and MIDI learn from the screen binds the next knob
  moved.
- A card for decks with no screen of their own (a drum machine, any
  instrument): the plugin's name, bar and beat with a dot per beat (the
  downbeat in amber), the tempo, and its first eight parameters. A freedj
  deck shows it only until its screen arrives.
- Meters. The host measures every deck's peak (after its inserts), the
  master and the phones, so they work with any mixer plugin. The screen
  shows a bar beside every fader and L/R by the master: green, amber from
  −6 dB, red from −1 dB, with a clip lamp that holds for a second.
- Headphone cue. The mixer has a CUE key per channel and a second stereo
  output, Phones. Cue hears a channel before its fader and the crossfader
  (after trim, EQ and filter). Cue Mix blends the cued channels with the
  master, and Phones sets the level; with nothing cued the phones hear the
  master. `[mixer] phones = [2, 3]` routes the Phones output to those
  device channels. On screen: a CUE key on every strip (DECKS and MIXER)
  and CUE/MST and PHONES knobs on the master row. End-to-end test: a
  cued deck with its fader down is in the phones and not the master.
- clap-host passes every output port a plugin declares (nih-plug reads its
  aux outputs without checking the count), and `Processor::output(k)`
  reads them.
- The latency bench (docs/plans/11-real-deck-tests.md, test 1). It counts
  late and over-budget audio callbacks and prints CLEAN / NOT CLEAN at
  exit; `run --block N` overrides the block size. `tools/latency/`
  measures how fast a deck answers: start, stop and scrub take 7–20 ms,
  but a pitch move while playing takes 90–140 ms (freedj's ring).
- `[clock] latency_ms`. The output latency is the measured figure if set,
  else the device's report, else two blocks (PipeWire's ALSA plugin
  reports 0).
- Audio inputs for decks: `input = [a, b]` on a `[[deck]]` feeds those
  device input channels to the deck's audio input port. The input is
  opened on the output device where it has one, so the two share a clock.
  With freedj's MENU → DVS on, a timecode CD or record on that pair plays
  the deck: a CDJ-1000 with a control CD, or a turntable, drives a deck in
  Overdeck (docs/DECK-SURFACES.md). Every deck now gets exactly as many
  input ports as it declares, silent unless fed. `render_input` plays a
  WAV as the input for `overdeck render`. End-to-end test
  (`tests/dvs.rs`): a synthetic record on deck A's input plays deck A; deck
  B, with no input, stays still.
- The host's clock (`[clock]`). Every plugin gets a CLAP transport each
  block: tempo, beat, bar and play state. Before this it got none, so a
  drum machine or a synced effect had no tempo to follow. The clock runs
  free at a BPM, or joins Ableton Link (`link = true`): one peer per box,
  giving each block the session's beat at the moment it's heard (host time
  filtered against the sample clock, plus the device's output latency).
  `start_stop = true` follows Link's start and stop.
- Overdeck Click (`crates/click`, CLAP / VST3): a click on the host's
  beat, higher on each downbeat. It stands in for a drum machine.
- The all-in-one header shows the clock: the tempo with − / + (on Link,
  the session's tempo), the beat in the bar, and the Link peers. The panel
  protocol carries `clock` and `tempo`.
- `demos/aio-link.toml`: three decks and the click on Link, through the
  mixer.
- End-to-end tests (`tests/clock.rs`):
  - free-running at 126 BPM, the click lands within a sample of every
    beat, with the accent on each bar;
  - a second Overdeck set to 100 BPM joins the first one's Link session
    and clicks at 126.00.
- The mixer has four channels (decks A–D on a main and three aux
  inputs). Each channel has a one-knob Filter (a state-variable low-pass
  to the left, high-pass to the right, dry at the centre) and a crossfader
  assign (A / THRU / B). The EQ knobs put 0 dB at 12 o'clock. The A and B
  parameters keep their names and ids, so two-deck configs still work.
- Inserts: `fx = [...]` on a `[[deck]]` runs CLAP effects in order on that
  deck's signal, before the mixer. `set = { … }` gives them starting
  values, and `[[automate]]` reaches them as `target = "0.fx1"`.
- The all-in-one screen has a MIXER tab: a strip per deck, the crossfader
  and Master. Under two decks, the DECKS view's strips gain Filter and the
  assign. `OVERDECK_TAB` picks the first tab.
- `demos/aio-mixer.toml`: four decks through the mixer, with an insert.
  An end-to-end test (`four_channels_thru_filter_assign_and_an_insert`)
  checks THRU, the filter, the assign and an insert on real decks.
- `[[automate]]` can set a choice parameter (an enum) by its index.

### Fixed
- The XDJ network demo ran at 48 kHz, but freedj-xdj sends its DAC's
  44.1 kHz: the input starved and glitched. `demos/xdj-network.toml` and
  the handheld one run at 44100, and the docs say to match the sender.
- Two players sending to one `net_input` port no longer mix into one
  queue (garbled audio): a stream hears only the first sender, and warns
  of any other.
- A sound card that refuses the configured block (ALSA on an R36S
  handheld: `snd_pcm_hw_params_set_buffer_size` failed) no longer stops
  `overdeck run`. It falls back to the device's own buffer size and renders
  each callback in pieces no bigger than `block`. CLEAN / NOT CLEAN judges
  each callback against its own length. A gap now means the
  device ran dry: waits are summed against the audio each callback asks
  for, past the first few. The R36S calls back late at times but asks for
  what it used, and that is no longer counted. `OVERDECK_TRACE_CALLBACKS=N`
  logs the first N callbacks.
- A plugin given as a bare file name (`plugin = "Mixer.clap"`) loads from
  the current directory. Before, dlopen searched the system's library
  folders for it and failed.
- The Pi build links libstdc++ statically, so it runs where the system's
  is older than GCC 12's (EmuELEC 4.7 on an R36S handheld).
- Cancelling MIDI learn (right-clicking the control again) now reaches the
  host (`{"unlearn":true}`). Before, the screen cleared the outline but the
  host still bound the next knob moved.
- Overdeck gives a plugin exactly as many audio inputs as it declares,
  padding the unused ones with silence. nih-plug plugins read their aux
  ports past the count the host passes, so a mixer fed by fewer decks
  than it has inputs read out of bounds.
- Mirror slots: `follow = N` on a `[[deck]]` makes that freedj deck a
  mirror of Link player N (freedj's FOLLOW, written into the deck's saved
  state). It loads what the real player loads and shows its playhead,
  PLAY, pitch, MASTER and SYNC; it never plays. The design for real decks
  beside plugin decks (audio inputs, ASRC, host-owned Link) is in
  docs/ARCHITECTURE.md §7.
- All decks in one window. The display contract (`crates/display`): the
  host makes a shared-memory screen per deck and names it in
  `OVERDECK_DISPLAY`. A freedj deck draws its own screen into it
  off-screen instead of opening a window, and takes back the touches on
  it. `--aio` turns it on (`display = true` in a config); `--windows`
  turns it off.
  - The unit's screen has a DECKS view: each deck's live screen, touch
    passed through to that deck, and (with two decks) the mixer under
    them: knobs and a fader per channel, the crossfader and Master.
  - A run that was killed leaves its screens behind; the next run clears
    them.
  - `OVERDECK_SHOT=path` saves the unit's screen to a PNG
    (`OVERDECK_SHOT_AT` seconds in, default 8).
  - An end-to-end test (`tests/display.rs`) has two real decks draw into
    their screens and take a tap.
- `overdeck run … --aio` opens an all-in-one unit's screen (1024×600),
  live: Overdeck's own UI, as it would run on a 4-channel all-in-one.
  - PERFORM has a scrolling three-band waveform per deck, drawn from the
    deck's actual output (the engine meters each deck's low, mid and high
    bands every 10 ms). Each deck has a card with its title, pitch and
    time, and CUE and PLAY keys that drive the real deck.
  - BROWSE lists the tracks beside the decks' tracks, and LOAD puts one
    on any deck while it runs.
  - Closing the screen stops the run.
  - `demos/aio.toml` runs four decks.
- The panel protocol carries deck views, the library, and deck controls
  and loads from the panel.
- The mixer's panel (`overdeck-panel`) shows two channel strips (Trim,
  High, Mid and Low knobs, a fader), a Master knob and a crossfader. It
  shows the mixer's live values, so scripted automation moves it, and
  sends your moves back.
  - With `panel = true`, Overdeck opens the panel itself and talks to it
    over a local socket, one JSON object per line.
  - The panel is a separate process because the decks already hold the
    process's one winit event loop.
  - When docked, it sits at the bottom centre.
  - The CLAP host reads parameter values and their text back from plugins.
- `dock = true` puts the decks' windows side by side across the screen
  (freedj's `OPENDECK_TILE`). On a Wayland desktop the decks go through
  XWayland, since Wayland doesn't let a client place its windows. This is
  a stopgap until the decks draw into Overdeck's own window.
- A reference DJ mixer plugin (`crates/mixer`, CLAP and VST3) for testing
  decks. It has Trim, a three-band isolator EQ with full kills, channel
  Faders, a constant-power Crossfader and Master, and unit-tested DSP.
  `tools/install-mixer.sh` installs it for DAWs.
- Overdeck's mixer stage: decks feed a mixer plugin's input ports, and the
  mixer goes to the device.
- `[[automate]]`: scripted parameter moves for any plugin, set or ramped
  in the parameter's own units.
- The CLAP host gives plugins audio inputs, with no allocation per block.
- `demos/two-deck-mix.toml`: a crossfade with a bass swap. An end-to-end
  test checks the crossfader and EQ on real decks.
- Overdeck, a plugin host for decks: loads freedj-3000's CLAP plugin and
  runs any number of decks in one process. Each deck gets its own track
  (written into the plugin's state) and its own output channels.
  `overdeck run` plays to the sound card, `overdeck render` writes a mix
  and one stem per deck, and `overdeck list` shows a bundle's plugins and
  parameters.
- ODP, the Overdeck protocol: normalized deck controls in, and lamps,
  levels and frame-ready notices out, with a `no_std` binary codec.
- The `surface` hardware abstraction: the `Driver` trait, a scripted
  driver, and a driver that reads ODP frames from any byte stream.
- An end-to-end test with two real freedj decks, each silent until its
  own PLAY and each on its own channels.
- docs/ARCHITECTURE.md: the host owns the hardware, ODP carriers,
  screens, units for small boards, and USB in the style of Overbridge.

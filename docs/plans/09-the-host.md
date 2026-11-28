# 09 · The host

What the host needs in order to be an app people run, not a test harness:
- plugin formats;
- plugin GUIs;
- saving a set;
- starting without writing a config;
- platforms.

This plan holds the trunk work that every direction needs (README's
table).

## Where it stands

- **CLAP hosting** on `clap-sys` 0.6:
  - bundles, instances, params, state;
  - process with transport;
  - audio ports queried;
  - errors bypass an insert.
- **`overdeck run | render | list`** from a TOML config. `--aio` gives the
  one-window screen; `--windows` gives the decks their own windows.
- **Desktop Linux only.** Never run on a Pi, macOS or Windows.
- **No VST3 hosting.** The mixer and click *build* as VST3 for DAWs, but
  Overdeck can't host VST3.
- **No plugin GUIs:** a plugin's editor never opens.
- **No saving:** a set is whatever the config says. Moves made on screen
  are lost at quit.

## The plan

### Step 1: start without a config

```sh
overdeck                         # 2 freedj decks, the mixer, the aio screen, the last set
overdeck play a.mp3 b.mp3        # those tracks on decks A and B
overdeck open my-set.toml
```

- Defaults:
  - freedj decks from `~/.clap/OpenDeck.clap`;
  - the built-in mixer (shipped next to the binary, found without a
    path);
  - the default audio device;
  - block 512;
  - free-running clock.
- **First run with no freedj installed:** a clear message and a link, not
  a stack trace.
- `demos/` stay as examples, not the way to start.

### Step 2: sets (save and load)

- **A set file** is the config plus state:
  - every plugin's saved state (CLAP `state` extension, base64 in a
    sidecar, or a `.overdeck` zip with the TOML and the blobs);
  - mixer positions;
  - the layout;
  - the clock;
  - the MIDI maps.
- **Save on quit to `last.overdeck`,** and offer it on the next start.
- Saving runs on the main thread: `save_state` is a main-thread CLAP call,
  and it's already used for tracks.
- Changing a set's decks while running is in step 3.

### Step 3: change the rig while it runs

Today the engine is built once from the config. A DJ wants to:
- add a deck;
- swap a plugin;
- add an insert;
- without stopping the audio.

Engine changes go through a message queue to the audio thread:
- the new processor is built and activated on the main thread;
- it is swapped in at a block boundary;
- the old one is sent back to be destroyed on the main thread.

The screen gets:
- an **add deck** tile (choose a plugin from a scanned list);
- **insert** slots on each strip;
- a **plugin browser.**

### Step 4: plugin scanning

- Scan `~/.clap`, `/usr/lib/clap`, `$CLAP_PATH`, plus `~/.vst3` once VST3
  hosting exists.
- Do it in a **child process**: a broken plugin crashing at scan must not
  take Overdeck down.
- Cache the results (name, vendor, features, ports) keyed by file mtime.
- **Categories from CLAP features:** instrument → can be a deck; audio
  effect → can be an insert; "mixer"? The built-in one, or by
  configuration.

### Step 5: plugin GUIs

- Implement the CLAP `gui` extension for the host. Embedding needs a
  native parent window (X11 / Wayland are complex in egui; floating
  windows are simpler). **Plan:** floating windows (`set_parent` for X11,
  or `is_floating` when offered), opened from a deck card or an insert
  slot.
- In the aio / box layouts, **no plugin GUIs.** Parameters only, through
  cards (04) and macros (02). On a 1024×600 unit a plugin's own GUI is
  unusable.
- On **Wayland**, a CLAP GUI generally wants X11 (XWayland). Test it.

### Step 6: VST3 hosting

Most DJ-relevant effects are VST3, so hosting it widens the plugin list
the most. Before writing code:
- **Licence check** (README "What connects them"):
  - Steinberg's SDK moved to MIT with 3.8 (2025), to be confirmed;
  - the Rust `vst3-sys` crate is GPLv3-only; the newer `vst3` crate
    (generated from the SDK headers) may be MIT.

  Confirm which binding and which licence before writing it. This also
  affects the mixer's VST3 build, which goes through nih-plug's
  `vst3-sys`.
- **Shape:** a second backend behind the same `Instance` API as `clap-host`:
  - params;
  - state;
  - process with transport (VST3 `ProcessContext`);
  - buses.

  It needs COM-style interfaces. Its edges are bus arrangements and
  parameter normalisation.
- Alternatively, **CLAP-first, with a wrapper:** many VST3s also ship as
  CLAP now. Ask whether the plugins DJs want (Valhalla, FabFilter,
  Xfer...) have CLAP builds. If most do, VST3 hosting can wait.

### Step 7: platforms

| Platform | Status | Work |
|---|---|---|
| Linux x86_64 | runs | — |
| Raspberry Pi 5 (aarch64) | not run | build freedj's CLAP for aarch64 (freedj's Pi build exists); measure CPU for 2 and 4 decks + mixer; labwc/cage kiosk (freedj's autostart is the model) |
| macOS | not run | CLAP bundles are directories (`.clap/Contents/MacOS`); CoreAudio via cpal; code signing for a distributed app; Unix socket panel is fine |
| Windows | not run | CLAP is a DLL; WASAPI / ASIO (cpal has ASIO behind a feature); the panel socket needs a named pipe or TCP on localhost |
| Anima / Kick-style Buildroot | not started | ALL-IN-ONE.md |

**Order:**
1. Pi (the box, and ARCHITECTURE's step 1);
2. macOS (most laptop DJs);
3. Windows.

### Step 8: releases

- **One tag publishes every platform**, as freedj does: a GitHub release
  with the Linux, Pi and macOS builds; the mixer and click as CLAP and
  VST3; and freedj's CLAP bundled or linked.
- **Crash reports:** a panic log with the set file and the plugin list,
  written locally. Never sent anywhere without asking.

## Open questions

- **Bundle freedj** into Overdeck's release, or require it installed? One
  download is "straightforward". They're separate repos, with GPL both.
- **Sandboxing plugins** (a process per plugin, as Bitwig does): it's
  safer, but it costs latency and work. Not now. Scanning in a child
  process covers the worst case.
- **egui and the box:** egui runs under cage/labwc on the Pi. Check touch
  on the Pi's panel.

## Risks

- **Hot-swapping processors** is where hosts get race bugs. Keep every
  plugin lifecycle call on the main thread, and only pointer swaps on the
  audio thread.
- **Plugin GUIs on Linux** are the least standard part of plugin hosting.
  Floating windows only, and X11 only to begin with.

## How we'll know

- A new user runs `overdeck play a.mp3 b.mp3` and is mixing within a
  minute, with no file edited.
- Quit mid-set, reopen, and every knob, track and position is back.
- Pi 5: 2 decks + mixer + aio at 512 frames with no underruns over an hour.

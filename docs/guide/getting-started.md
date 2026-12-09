# Getting started

## 1. Get Overdeck

### From a CI build

Every push to `main` builds a zip for each platform. To get one, open the
repo's **Actions** tab, pick the latest green **Build** run, and download
the zip for your machine from **Artifacts**. Tagged versions (`v*`) are
also published as GitHub prereleases.

| Zip | For |
|---|---|
| `overdeck-linux-x86_64` | Linux, x86-64 |
| `overdeck-macos-arm64` | Apple Silicon Macs |
| `overdeck-macos-x86_64` | Intel Macs |
| `overdeck-windows-x86_64` | Windows 10/11, x86-64 |

Each zip has:
- `overdeck` (the host);
- `overdeck-panel` (the screen);
- two plugins, the mixer and the click, as CLAP (`OverdeckMixer.clap`,
  `OverdeckClick.clap`) and VST3 (`.vst3`). The macOS zips also have them
  as Audio Units (`.component`), for Logic and GarageBand;
- the demos;
- the README and CHANGELOG.

**macOS:** the build is ad-hoc signed, not notarized, so Gatekeeper will
block it at first. Clear the quarantine flag once:

```sh
xattr -dr com.apple.quarantine overdeck-macos-arm64
```

Overdeck itself loads the `.clap` files. The VST3s and Audio Units are for
using the mixer and the click in a DAW. Copy them into the usual plugin
folders: on macOS, `~/Library/Audio/Plug-Ins/VST3` and `…/Components`.

**freedj decks are not in the zip.** Build them from freedj-3000 (`make
plugin` installs `~/.clap/OpenDeck.clap`), or use any other CLAP
instrument as a deck.

### From source

You need Rust (stable). On Linux you also need the ALSA, X11/Wayland and
xkbcommon development packages; the CI workflow lists them.

```sh
cargo build --release
```

This builds everything into `target/release/`:
- `overdeck` and `overdeck-panel`;
- the mixer, `liboverdeck_mixer.so` (`.dylib` on macOS, `.dll` on Windows);
- the click, `liboverdeck_click.so` (same naming).

`tools/install-mixer.sh` copies the mixer into `~/.clap` and `~/.vst3`, so
DAWs can see it as well.

## 2. Look at a plugin

```sh
overdeck list ~/.clap/OpenDeck.clap
```

This prints each plugin in the bundle (its id, name and version) and every
parameter it has: id, name, range and default. Parameter names are what
`[[automate]]`, `set = { … }`, MIDI maps and OSC addresses use.

## 3. A first set: two decks through the mixer

Save this as `my-set.toml`:

```toml
panel = true                          # open the screen

[[deck]]
plugin = "~/.clap/OpenDeck.clap"
track  = "~/Music/one.mp3"

[[deck]]
plugin = "~/.clap/OpenDeck.clap"
track  = "~/Music/two.mp3"

[mixer]
plugin = "target/release/liboverdeck_mixer.so"   # from the zip: "OverdeckMixer.clap"
inputs = [0, 1]                       # deck 0 on channel A, deck 1 on B
out    = [0, 1]                       # master on the device's first pair
```

Then run it:

```sh
overdeck run my-set.toml          # the mixer panel, decks in their own windows
overdeck run my-set.toml --aio    # the all-in-one screen: the decks inside it
```

Relative paths are relative to the directory you run `overdeck` from, not
to the config file. That's why the zip's demos expect you to run from the
unzipped folder.

Closing the screen stops Overdeck, and so does Ctrl-C.

## 4. Add a clock and a drum machine

Any plugin can be a deck. The click is a stand-in drum machine that
follows the host's clock:

```toml
[clock]
bpm  = 124
link = true        # join Ableton Link: other apps on the network share the tempo

[[deck]]
plugin = "target/release/liboverdeck_click.so"
```

With no screen of its own, the click gets a card on the screen. The card
shows its name, the bar and beat, and its first eight parameters.

## 5. Headphones

On an interface with four outputs:

```toml
[mixer]
plugin = "…"
inputs = [0, 1]
out    = [0, 1]    # master on outputs 1–2
phones = [2, 3]    # phones on outputs 3–4
```

Press CUE on a channel to hear it in the phones before its fader. CUE/MST
blends the cued channels with the master; PHONES sets the level.

## 6. A controller

See [MIDI and OSC](midi-osc.md). The quickest way: plug the controller in,
right-click a control on the screen, and move a knob on the controller.

## Checking it plays cleanly

When you quit, `overdeck run` prints one line about the audio callbacks,
CLEAN or NOT CLEAN at N frames. It also logs the same figures every 10
seconds:
- callbacks that ran late or over budget;
- the worst callback;
- the p50 and p99 load.

If you get NOT CLEAN, try a bigger block with `--block 512`.

## Rendering instead of playing

```sh
overdeck render my-set.toml --seconds 30 --out out/
```

This runs the same set in real time (30 seconds takes 30 seconds), with no
sound card, and writes `out/mix.wav` plus a `deckN.wav` for each deck. Scripted `[[step]]`
and `[[automate]]` entries happen on time. This is how the end-to-end tests
work, and it's a good way to check a config before taking it out.

## Known rough edges

- **Windows:** `~/` paths use `HOME`, which Windows usually doesn't set.
  Use full paths there for now.
- **Config:** `overdeck` won't start if `overdeck.toml` has a key it doesn't
  know. The error names the key.
- **freedj decks:**
  - they keep their own sync on Pro DJ Link, and don't follow the host's
    clock yet;
  - a pitch move takes 55–83 ms to be heard, while play, pause and scrub
    take 5–20 ms (docs/plans/11).

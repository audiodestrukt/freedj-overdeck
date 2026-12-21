# Configuration: `overdeck.toml`

One file describes the set. Overdeck won't start if the file has a key it
doesn't know, so a typo fails loudly instead of being ignored. Paths can
start with `~/`. Relative paths are relative to the directory you run
`overdeck` from.

Channel numbers are 0-based device channels: `[0, 1]` is outputs (or
inputs) 1 and 2.

## Top level

| Key | Default | |
|---|---|---|
| `sample_rate` | `48000` | Hz |
| `block` | `256` | Frames per audio block. `run --block N` overrides it |
| `buffer` | `block` | The sound card's buffer in frames, when it should be bigger than a block (the audio is still rendered a block at a time). A TrimUI's dmix needs `6144`: with the device's own size its ALSA chain fails |
| `panel` | `false` | Open the screen (`overdeck-panel`, which has to sit beside the `overdeck` binary) |
| `screen` | `"mixer"` | `"mixer"` for the mixer panel, `"aio"` for the 1024×600 all-in-one screen (`--aio` sets it), `"handheld"` for a handheld's 640×480 screen (`overdeck-handheld`; see [A handheld](handheld.md)) |
| `display` | `false` | Decks draw into the screen instead of opening their own windows. `--aio` turns it on and `--windows` turns it off. On a handheld, it shows each deck's own screen |
| `dock` | `false` | Put the decks' own windows side by side. A stopgap, for when `display` is off |
| `render_input` | none | `render` only: a WAV that stands in for the device's input, so a test can feed a deck timecode |
| `net_input` | none | the input from the network instead of a sound card: RTP L24 stereo streams (AES67's format) at `sample_rate`, one per address, on `"0.0.0.0:5004"` or a multicast group `"239.69.0.1:5004"`. An XDJ running freedj-xdj sends its DAC's 44.1 kHz, so set `sample_rate = 44100` for it (at the wrong rate the input starves and glitches). One address or a list: stream k is inputs 2k and 2k+1, so two players are `["0.0.0.0:5004", "0.0.0.0:5006"]` with `input = [0, 1]` and `input = [2, 3]`. Or `"auto"`: each FOLLOW deck with no `input` gets its player's stream, on port 5002 + 2 × the player number (player 1 on 5004, 2 on 5006), where freedj-xdj sends when given no port. Each stream hears only the first sender it gets. The sender's clock drift is followed. See `demos/xdj-network.toml`, `demos/handheld-xdj.toml` |
| `net_rate` | `sample_rate` | the rate the network streams come at, when it isn't `sample_rate`: they are converted. A TrimUI's sound runs only at 48 kHz, so it has `sample_rate = 48000` and `net_rate = 44100` for freedj-xdj players |
| `net_latency_ms` | 60 | how much of the network input is queued against its jitter |
| `[players]` | none | players that come and go: a FOLLOW deck for each of `numbers` (default `[1, 2]`; the decks share one Link number, so the handheld takes one slot however many it follows) with `plugin`, after any `[[deck]]`s and on the mixer. A deck shows on the screen (its channel, its deck view) only while its player is on Pro DJ Link, heard by its keep-alives; plug a player in and its channel appears. Their audio comes from the network by player number (`net_input = "auto"`) unless `net_input` says otherwise. See `demos/handheld-players.toml` |

## `[[deck]]`, once per deck

Decks are numbered from 0 in the order they appear.

| Key | Default | |
|---|---|---|
| `plugin` | required | The CLAP bundle |
| `id` | the first | The plugin's CLAP id, if the bundle has more than one |
| `track` | none | A track to load at start |
| `follow` | none | `1`–`6`: mirror that Pro DJ Link player instead of playing (freedj's FOLLOW mode). `track` is then ignored |
| `out` | `[0, 1]` with no mixer, else none | Device channels (left, right) for the deck's own output. With a mixer, a deck only feeds the mixer unless you set this |
| `gain` | `1.0` | Linear gain on the deck's output |
| `input` | none | Device input channels for the deck's audio input: DVS timecode, or a real player's line out. Decks without one get silence. A `follow` deck plays its input on its channel: the real player it mirrors |
| `fx` | `[]` | Insert effects, in order, before the mixer (see below) |

### `fx`, a deck's inserts

```toml
fx = [
  "~/.clap/Delay.clap",                                               # just a path
  { plugin = "~/.clap/Verbs.clap", id = "com.x.plate", set = { Mix = 25 } },
]
```

`set` gives starting values in each parameter's own units (dB, %, and so
on). A plugin with no audio input is refused, since it isn't an effect. You
can reach an insert as `"0.fx1"`, meaning deck 0's second insert.

## `[mixer]`

| Key | Default | |
|---|---|---|
| `plugin` | required | The mixer plugin. Overdeck's own, or any CLAP with stereo inputs |
| `id` | the first | CLAP id, if the bundle has more than one plugin |
| `inputs` | `[0, 1]` | The deck feeding each input port, in port order: channel A, B, C, D. At most 4 |
| `out` | `[0, 1]` | Device channels for the master |
| `phones` | none | Device channels for the mixer's second output (Phones), for headphone cue |

Overdeck Mixer's parameters (use `overdeck list` for the exact names). X
is the channel, A to D:

| Parameter | Range |
|---|---|
| `X Trim` | ±12 dB |
| `X High`, `X Mid`, `X Low` | Isolator. 0 dB at the centre, full left is a kill |
| `X Filter` | Low-pass to the left, high-pass to the right, dry at the centre |
| `X Fader` | |
| `X Assign` | A / THRU / B |
| `X Cue` | on/off |
| `Crossfader` | Constant power |
| `Master` | |
| `Cue Mix` | Cue ↔ master in the phones |
| `Phones` | −24 to +6 dB |

## `[clock]`

| Key | Default | |
|---|---|---|
| `bpm` | `120` | The tempo. On Link, only until a session says otherwise |
| `bar` | `4` | Beats to a bar. This is Link's quantum, so bars line up across apps |
| `link` | `false` | Join Ableton Link |
| `start_stop` | `false` | Follow Link's start and stop |
| `latency_ms` | none | The output latency, measured. Without it Overdeck uses the device's report, or two blocks if the device reports none (PipeWire's ALSA plugin reports 0) |
| `follow` | `"prodj"` with `[players]`, else none | `"prodj"`: take the tempo and beat from the Pro DJ Link players. The clock runs at the tempo of the player it hears beating (its BPM at its pitch), lands its beats on that player's beat in the bar, and stops when no player is playing. Players say who is tempo master only in the status they send each device, so the clock follows the player beating: the one it has while it keeps playing, else the next heard. `"none"`: run free (or on Ableton Link) even with `[players]` |

Every plugin gets the clock each block as its CLAP transport: tempo, beat,
bar and play state.

## `[[midi]]` and `[osc]`

See [MIDI and OSC](midi-osc.md) for the details.

```toml
[[midi]]
port = "DJ2Go"                      # part of the input port's name, any case; leave it out for every port
map  = [ { cc = 7, channel = 1, target = "mixer", param = "A Fader" } ]

[osc]
listen = 9000                       # UDP port
send   = "127.0.0.1:9001"           # optional: changes go back out here
```

## `[[step]]`, scripted deck controls

Steps are for demos and tests. A step has exactly one control:

```toml
[[step]]
at   = 4.0        # seconds from start
deck = 0
play = true       # or: cue = true, touch = true, jog = 12 (ticks), pitch = 3.5 (%)
```

On freedj, `play` is held state: `true` plays and `false` pauses.

## `[[automate]]`, scripted parameter moves

```toml
[[automate]]              # a jump
at = 8.0
target = "mixer"
param = "B Fader"
value = 1.0

[[automate]]              # a ramp from 16 s to 24 s
at = 16.0
to = 24.0
target = "mixer"
param = "Crossfader"
from = 0.0                # optional: otherwise from wherever it is
value = 1.0
```

`target` is `"mixer"`, a deck's index (`"0"`), or one of its inserts
(`"0.fx1"`). Values are in the parameter's own units.

## Files Overdeck keeps

| File | |
|---|---|
| `<config dir>/midi-learned.toml` | Mappings made with MIDI learn |

The config dir is `$OVERDECK_CONFIG_DIR` if that's set. Otherwise it is
`overdeck/` inside:
- `$XDG_CONFIG_HOME` or `~/.config` on Linux;
- `~/Library/Application Support` on macOS;
- `%APPDATA%` on Windows.

## Environment variables

| | |
|---|---|
| `OVERDECK_CONFIG_DIR` | Use this directory for kept files instead of the default |
| `OVERDECK_TAB` | `decks`, `perform`, `mixer` or `browse`: the tab the all-in-one screen opens on |
| `RUST_LOG` | `info` (the default) or `debug` for more detail |

## Examples

`demos/` has working sets:

| File | |
|---|---|
| `two-deck-mix.toml` | Two decks and an automated mix |
| `aio.toml` | Four decks on the all-in-one screen |
| `aio-mixer.toml` | The same, through the mixer, with inserts |
| `aio-link.toml` | Three decks and the click, on Link |
| `handheld.toml` | One deck on a handheld (R36S), its own screen on the handheld's |
| `midi-osc.toml` | A controller map and OSC |
| `bench-2.toml`, `bench-4.toml` | For the latency bench |

Set `TRACK_A`, `TRACK_B` and so on in a demo to real files first.
`tests/fixtures/` has more.

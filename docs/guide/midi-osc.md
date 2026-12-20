# MIDI and OSC

Any MIDI controller or OSC app can move four kinds of thing:
- any parameter: the mixer's, an insert's, or a deck plugin's own;
- the decks' transport;
- the clock.

The screen, automation, MIDI and OSC can all move the same parameter, and
none of them fight. The parameter is the one source of truth, and soft
takeover keeps a knob from jumping it.

## MIDI

Overdeck opens every MIDI input it can see. It skips ports with "Through"
in the name and its own ports, and logs each port it opens. Plug the
controller in before starting Overdeck. Ports that appear later aren't
picked up yet.

### Mappings

```toml
[[midi]]
port = "DJ2Go"     # part of the port's name, any case; leave it out for every port
map = [
  { cc = 7,  channel = 1, target = "mixer", param = "A Fader" },
  { cc = 8,  target = "mixer", param = "Crossfader" },            # any channel
  { cc = 9,  target = "0.fx1", param = "Mix" },                   # deck 0's second insert
  { cc = 10, target = "1",     param = "Filter" },                # deck 1's own parameter
  { note = 11, deck = 0, control = "play" },
  { note = 12, deck = 0, control = "cue" },
  { cc = 16, deck = 0, control = "jog", relative = true },
  { pitchbend = true, channel = 1, deck = 0, control = "pitch", range = 8 },
]
```

You can have several `[[midi]]` blocks, one for each controller.

### A controller on another machine (opendeck-hub)

One DJ2Go can play two deck boxes and this mixer at once. Plug it into one
machine and run freedj's `opendeck-hub` there; it sends every message to
each box over UDP. Here, a block with `udp` instead of `port` hears it:

```toml
[[midi]]
udp = ":7000"       # where the hub sends: opendeck-hub ... --to <this machine>
map = [
  { cc = 10, channel = 1, target = "mixer", param = "Crossfader" },
]
```

The block hears only the hub, never a local port. Mappings work exactly as
for a plugged-in controller, soft takeover included. The datagrams are
`"ODMI"` and then raw MIDI; an empty one is the hub's keepalive. The whole
three-box rig, with the DJ2Go's real mixer numbers: `demos/dj2go-hub-mixer.toml`.

Each mapping listens for one thing:
- `cc = N`;
- `note = N`;
- `pitchbend = true`.

`channel` is 1–16. Leave it out to listen on any channel.

Each mapping then does one thing:

| | |
|---|---|
| `target` + `param` | Moves a parameter. `target` is `"mixer"`, a deck (`"0"`), or an insert (`"0.fx1"`). `param` is the name `overdeck list` shows |
| `deck` + `control = "play"` | A note, or a CC going to 64 or above, toggles play and pause |
| `deck` + `control = "cue"` | CUE while the note is held, or while a CC is at 64 or above |
| `deck` + `control = "touch"` | Jog touch while held (scratch, on freedj), the same way |
| `deck` + `control = "jog"` | A CC turns the jog. Use `relative = true` for an endless encoder |
| `deck` + `control = "pitch"` | A CC or pitch bend sets pitch, ± `range` % (default 8) |

**Relative CCs.** Use `relative = true` for endless encoders. A value of
1–63 moves up by that much, and 65–127 moves down (65 is −63, 127 is −1).
On a parameter, each step is 1/127 of its range.

**Notes.** A note on a parameter mapping toggles it between its minimum and
maximum. That's how a CUE or kill key works.

### Soft takeover

An absolute CC (a knob or fader) takes hold of its parameter only once it
has reached where the parameter is. It takes hold when it comes within 3%,
or when it crosses the parameter's value. Until then, moving it does
nothing. Once it has hold, it drives the parameter directly.

If something else then moves the parameter (the screen, automation,
another controller, OSC), the knob lets go. It takes hold again when it
comes back around.

So a fader never jumps the mix, whichever surface last touched it.

### MIDI learn

To learn a control:
1. Right-click any knob, fader or key on the screen. It gets an outline,
   and the header says LEARN.
2. Move a control on the controller. Overdeck binds the first CC or note
   that comes in, from any port, on its channel. Pitch bend can't be
   learned; map it in the config.
3. The header shows `LEARNED CC 21 ch 4`, for example, for three seconds.

Right-click the same control again to cancel. Right-click a different one
to learn that one instead.

A control does one job. Learning a CC or note takes it away from whatever
it did before, including a mapping in the config, until the next start.

Learned mappings are saved to `midi-learned.toml` in the config dir (see
[Configuration](configuration.md#files-overdeck-keeps)). They load on every
start, after the config's own maps, and they listen on every port. The file
is plain TOML, so you can edit it, or copy entries into a set's
`[[midi]] map`:

```toml
[[map]]
channel = 4
cc = 21
target = "mixer"
param = "A Fader"
```

## OSC

```toml
[osc]
listen = 9000              # UDP, every interface
send   = "127.0.0.1:9001"  # optional
```

### In

Names are a parameter's name with spaces as `_`, in any case. Values are
in the parameter's own units, or 0..1 with `/norm`.

| Address | Does |
|---|---|
| `/overdeck/mixer/A_Fader 0.8` | Sets a mixer parameter in its own units |
| `/overdeck/mixer/A_Low -26` | Sets an EQ to −26 dB |
| `/overdeck/mixer/A_Fader/norm 0.5` | The same as above, but 0..1 |
| `/overdeck/fx/0/1/Mix 25` | Deck 0's second insert |
| `/overdeck/deck/0/Pitch/norm 0.5` | A deck plugin's own parameter |
| `/overdeck/deck/0/play 1` | Plays (0 pauses) |
| `/overdeck/deck/0/cue 1` | CUE held (0 releases it) |
| `/overdeck/deck/0/touch 1` | Jog touch held |
| `/overdeck/deck/0/jog 12` | Turns the jog by 12 ticks |
| `/overdeck/deck/0/pitch 3.5` | Sets pitch to +3.5 % |
| `/overdeck/tempo 124` | Sets the clock's tempo (on Link, the session's) |
| `/overdeck/sync` | Sends every value out again |

The value can be a float, a double, an int, a bool, or a string holding a
number. A message with no value counts as 1, which is a press. Bundles are
unpacked. A value the plugin won't take is ignored. Names that
don't match anything are logged at `debug` and ignored.

### Out

When `send` is set, Overdeck sends the following back about 30 times a
second, but only for parameters that changed:
- `/overdeck/mixer/<name>/norm <0..1>`;
- `/overdeck/mixer/<name>/text "<shown value>"`, the value as the plugin
  displays it, such as `-6.0 dB`;
- `/overdeck/clock <bpm> <beat> <playing>`.

Sending `/overdeck/sync` makes it send every value again. Do this when an
app connects, so its faders start where the mixer is.

With TouchOSC or Open Stage Control, name the faders by these addresses
and send in `/norm`. The feedback then moves them when anything else moves
the parameter.

## Not done yet

- **MIDI out:** LEDs and motor faders on the controller don't follow yet.
- **Hot-plugging:** controllers plugged in after start aren't picked up.
- **Learn on deck cards:** the screen can only learn mixer controls so far.
  Map a deck's parameters by name in the config instead.
- **Real hardware:** only tested with virtual MIDI ports. Reports from real
  controllers are welcome.

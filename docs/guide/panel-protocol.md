# The panel protocol

`overdeck-panel` is just one client of the panel protocol. A tablet app, a
hardware surface, or a test can each be one too. The protocol is JSON
lines over a local socket, one JSON object per line in each direction.
The source of truth is `crates/overdeck/src/panel.rs`.

## Connecting

- **Linux and macOS:** a Unix socket at
  `$XDG_RUNTIME_DIR/overdeck-<pid>.sock`, or in the temp dir if
  `XDG_RUNTIME_DIR` isn't set.
- **Windows:** TCP on `127.0.0.1`, on a port chosen at start.

When `panel = true`, the host starts `overdeck-panel` and passes it the
address. To connect a client of your own instead, run a copy of `overdeck`
with no `overdeck-panel` beside it. The host then just listens, and logs a
warning ending in `connect one to <address>`. One client at a time.

`crates/overdeck/tests/control.rs` (the MIDI learn test) is a complete
small client.

## Host → client

Every message has a `kind`.

| `kind` | When | Fields |
|---|---|---|
| `params` | On connect | `params`: the mixer's parameters, `[{id, name, value, text, default, min, max}]`. Values are CLAP values. A choice, such as `A Assign`, runs 0..its last index |
| `library` | On connect | `tracks`: `[{path, title}]` |
| `values` | About 30 times a second | `values`: `[[id, value, text], …]` for the mixer's parameters |
| `meters` | About 30 times a second | `chans`: a peak per deck; `master` and `phones`: `[l, r]`. Peaks since the last message, linear |
| `decks` | About 30 times a second | `decks`: `[{title, plugin, params, playing, pitch, elapsed, cols}]`. `params` is up to eight `[name, text]` pairs; `cols` holds the waveform columns `[l, m, h]` since the last message |
| `clock` | About 30 times a second | `bpm`, `beat` (a running count), `bar` (beats to a bar), `playing`, `peers` (null when off Link) |
| `learned` | After a MIDI learn | `id`: the parameter; `what`: for example `"CC 21 ch 4"` |

## Client → host

| Message | Does |
|---|---|
| `{"set":{"id":1,"value":0.5}}` | Sets a mixer parameter (CLAP value) |
| `{"deck":{"deck":0,"play":true}}` | A deck control: `play`, `cue` or `touch` (bool), `pitch` (%), `jog` (ticks). One control per message |
| `{"load":{"deck":0,"path":"/music/a.mp3"}}` | Loads a track onto a deck |
| `{"tempo":127.0}` | Sets the clock's tempo (on Link, the session's) |
| `{"learn":1}` | MIDI learn: the next CC or note moved drives mixer parameter 1 |
| `{"unlearn":true}` | Stops listening for a learn |

Unknown fields and lines that don't parse are ignored.

## Not in the protocol yet

- An insert's or a deck plugin's parameters, beyond the eight on a card.
  Use OSC for those.
- TCP from another machine. The socket is local only. OSC works over the
  network today.

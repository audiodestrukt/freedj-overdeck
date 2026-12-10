# The Overdeck guide

How to use Overdeck as it is today. For why it's built the way it is, see
[../ARCHITECTURE.md](../ARCHITECTURE.md). For where it's going, see
[../plans/](../plans/README.md).

| | |
|---|---|
| [Getting started](getting-started.md) | Install it from a CI zip or build it. Your first set: decks, the mixer, the screen |
| [Configuration](configuration.md) | Every key in `overdeck.toml` |
| [The screen](screen.md) | The mixer panel and the all-in-one screen: tabs, controls, meters, learn |
| [A handheld](handheld.md) | Overdeck and a freedj deck on an R36S game handheld: build, install, run, the pad |
| [MIDI and OSC](midi-osc.md) | Controllers, soft takeover, MIDI learn, and the OSC address map |
| [The panel protocol](panel-protocol.md) | The JSON-lines socket the screen talks over, for writing your own surface |

## What Overdeck is, in one paragraph

Overdeck is a host for plugin decks. It loads CLAP plugins as decks:
[freedj-3000](../../../freedj-3000) decks, drum machines, any instrument.
Each deck can have a chain of CLAP effects. All the decks run on one clock,
which can join Ableton Link, and feed a four-channel DJ mixer plugin.
Overdeck owns the sound card, the screen, MIDI and OSC. One config file
says what's in the set.

## Status

Overdeck is early. It runs on Linux desktops, where it is tested end to
end with real freedj decks. It builds on macOS and Windows in CI and the
unit tests pass there, but nobody has played a set on either yet. MIDI has
been tested with virtual ports, not yet with a physical controller.

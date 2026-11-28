# 01 · Directions

Which product Overdeck becomes. BOOTH-HOST.md §1 started this with four
framings. This plan takes them further: who each one is for, what they
would open it to do on day one, what it needs that the others don't, and
what would show it is the right one.

## The promise all of them share

In one sentence a DJ would repeat:

> **Your decks, any plugin, one mixer, one screen: open it and play.**

What this rules out, on purpose:
- a modular patching canvas;
- a session view;
- a routing matrix on the first screen.

Patching and routing exist (configs, inserts, `[[automate]]`), but they
sit behind defaults that already work. This is the line against
performance hosts that need a DAW's setup first. If a feature needs a
diagram to explain, it goes behind a default, or it waits.

## The candidates

### A. The laptop DJ app ("Mixxx with plugins")

**Who:** a DJ with a laptop and a controller. Maybe they already use
Traktor or rekordbox and want their plugins in the mix.

**Day one:** they open it, see 2 or 4 decks and the mixer, load tracks
from their library, map their controller, and play.

**It needs, beyond the trunk:**
- library import from their app (07);
- a controller-mapping story (MIDI learn, presets);
- recording;
- headphone cue (02).

**Strength:** the largest audience, and the easiest one to show.

**Risk:** this is the crowded category. Library, effects and controller
support are where Mixxx, rekordbox, Serato and Traktor are years ahead. We
would be judged on their terms and always catching up. "Has VST effects"
is not enough of a reason on its own. Mixxx has had effect chains for
years, and some of the others host effects too.

**It wins if:** plugin decks (04) and several decks on one screen (06) are
different enough that a DJ switches *for* them.

### B. The booth host (BOOTH-HOST.md)

**Who:** a club DJ with CDJs who brings a laptop or a Pi.

**Day one:** they plug into the booth's network and see every player on
one screen. A third deck (freedj, a drum machine, the sampler) plays in
sync with the CDJs and comes into the mix.

**It needs, beyond the trunk:**
- Pro DJ Link as a clock source (03);
- real decks' audio in (05);
- the player-number fix (BOOTH-HOST §3).

**Strength:** nothing else does it. Most of the pieces exist in freedj
(Link both ways, FOLLOW, stems).

**Risk:** sprawl, and a smaller audience. It needs a booth to demo in, so
it is harder to film. A booth that isn't ours limits what we can cable.

**It wins if:** "a synced extra deck beside CDJs" lands as a clip.

### C. The all-in-one (ALL-IN-ONE.md)

**Who:** someone who wants a box, not a laptop: our Pi unit, or the
Anima's open platform.

**Day one:** they power on the box, it boots into the decks, and they play.

**It needs, beyond the trunk:**
- Pi bring-up (09);
- surface drivers (ARCHITECTURE §9);
- a fixed screen layout (06);
- boot to the app.

**Strength:** a product people can hold. The Anima, if it ships open,
needs software, and Mixxx is the obvious rival there.

**Risk:** hardware timelines (ours, and Music Tribe's unknown ones). The
Anima's software story isn't published.

**It wins if:** the Anima's platform opens up as the Kick's did, or our
box is cheap enough to build.

### D. The performance host

**Who:** a live performer who mixes tracks with instruments: a drum
machine, a synth, loops, all on one clock.

**Day one:** they open a set with two decks and a drum machine deck. The
drum machine is on the beat and the bar, and they play both.

**It needs, beyond the trunk:**
- plugin-deck controls and screens (04);
- plugin GUIs (09);
- launching on the bar;
- saving a set (09).

**Strength:** the clock (03) already makes it real. This is where
"plugin decks" means most.

**Risk:** this is where the over-complication sits, and it is the easiest
direction to grow into a DAW. Ableton already owns it.

**It wins if:** it stays simpler than "a deck in Ableton". It is a DJ
setup first, with instruments in it.

## How they relate

These are not exclusive. A and D share one screen and one host. B adds the
network. C adds a box. The real choice is **which one is the first
story**: the demo, the README's first paragraph, the people asked first.
The others stay possible because one config is one product.

```
                 trunk: mixer playable · freedj on the clock · set files · controls
                                              │
          ┌──────────────────┬────────────────┼──────────────────┐
          A laptop DJ        D performance    B booth host       C all-in-one
          library import     launch on bar    Pro DJ Link clock  Pi bring-up
          MIDI mapping       plugin GUIs      audio inputs       surface drivers
          recording          sampler deck     player-number fix  boot to app
```

## Recommendation for now

Build the trunk (README's table), and make the **first story A+D:** a
laptop, several decks on one screen, a drum-machine deck on the beat, and
the mixer. It needs no booth and no hardware, it can be filmed at a desk,
and it shows what no other DJ app shows. B is the second story: the same
screen, now with CDJs in it. C waits for hardware.

## Open questions

- Who are the first ten users? Name them. That decides A or B faster than
  any table.
- Is the drum-machine deck a real draw, or a demo trick? Ask performers.
- Does "straightforward" survive plugin GUIs (09), or do plugins only show
  their parameters inside our own UI?
- Price and licence for a distributed build: free/GPL like freedj, with
  the box as the product?

## How we'll know

- **A/D:** people who see the clip ask "where can I get it", not "what is
  it".
- **B:** a DJ at a real booth runs it for a set without us there.
- **C:** a box boots to the decks and plays a set with no keyboard.

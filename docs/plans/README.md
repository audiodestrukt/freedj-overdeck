# Overdeck plans

Written 2026-11-28. These are plans, not decisions. They are here so every
direction Overdeck could take is written down in one place and can be
weighed against the others before any of them is chosen. What is built is
marked as built, with its commit or file; everything else is a proposal.

The older documents still stand and these build on them:
- [ARCHITECTURE.md](../ARCHITECTURE.md): how the host is built (who owns
  the hardware, ODP, screens, units, USB, mixing, real decks);
- [BOOTH-HOST.md](../BOOTH-HOST.md): what it is for (the booth's host),
  and stems for every deck in the booth;
- [ALL-IN-ONE.md](../ALL-IN-ONE.md): packaging it as a box (the Anima, our
  own Pi unit).

## The idea, in Dan's words

> a plugin based dj mixer and performance plugin host … straightforward to
> use and unlocks performance aspects like seeing multiple decks at once,
> plugin decks, real mirrored decks, probably track library compatibility,
> maybe streaming services, stem splitting maybe, but definitely a vst
> mixer with eqs.

And against that: performance hosts that need a DAW's worth of setup
before they do anything a deck in Ableton couldn't. **Straightforward** is
the requirement every plan below is checked against.

## The documents

| # | Plan | The question it answers | Where it stands |
|---|---|---|---|
| 01 | [Directions](01-directions.md) | Which product is this: laptop DJ app, booth host, all-in-one, performance host? | open |
| 02 | [The mixer](02-mixer.md) | What a "VST mixer with EQs" needs before a DJ would play a set on it | 4 channels, EQ, filter, crossfader, inserts: built |
| 03 | [Clock and sync](03-clock-and-sync.md) | How everything in the box (and on the network) keeps time | host clock + Ableton Link: built, uncommitted |
| 04 | [Plugin decks](04-plugin-decks.md) | What a deck is when it isn't freedj: drum machines, samplers, synths | any CLAP instrument loads; controls don't reach it |
| 05 | [Real decks](05-real-decks.md) | CDJs and XDJs beside plugin decks, mirrored, on the same mixer | `follow = N` built; audio inputs not |
| 11 | [Real-deck tests](11-real-deck-tests.md) | Which ways in for real decks perform well enough to build; decides 05 | not run |
| 06 | [Screens](06-screens.md) | Seeing several decks at once, and what "one screen" looks like | all-in-one screen built (DECKS, MIXER, PERFORM, BROWSE) |
| 07 | [Library and streaming](07-library-and-streaming.md) | Whose library a DJ brings, and whether streaming can be in it | freedj reads rekordbox sticks; Overdeck has a file BROWSE |
| 08 | [Stems](08-stems.md) | Stem splitting on plugin decks, mixer-level stems, stems for real decks | freedj splits and plays stems; Overdeck passes them through |
| 09 | [The host](09-the-host.md) | Plugin formats, plugin GUIs, saving a set, starting without a config, platforms | CLAP only, config files only, desktop only |
| 10 | [Announcing](10-announcing.md) | What to show on Instagram, and what has to be true first | not yet |

Each plan has the same shape: **goal**, **where it stands**, **the plan**
in steps small enough to finish, **open questions**, **risks**, and **how
we'll know** (the test or demo that proves each step).

## What connects them

Some choices come up in several plans. They are listed here once, so that
deciding one is seen to move the others.

1. **The host owns every bus** (ARCHITECTURE.md §1). The mixer (02), the
   clock (03), real decks' audio (05) and the screens (06) all follow from
   it. Every plan assumes it.
2. **freedj stays a deck.** Mixing, the clock, Link and the library index
   across decks belong to the host. freedj has to grow three things for
   this:
   - the ODP extension (keys, jog ticks, lamps);
   - following the host transport;
   - audio pass-through for mirrors.

   These are in 03, 04 and 05.
3. **One config is one product.** A two-deck laptop rig, a four-deck box
   and a booth host are different configs of one binary. The plans should
   not fork the code by product. Plan 09 covers starting without a config.
4. **The clean-room rule.** We don't open or modify closed firmware. Pro
   DJ Link work is from observation and our own emulators. Streaming is
   only through licensed partner programmes (07).
5. **Licence: GPL-2.0-or-later.** The Ableton Link SDK is GPL-2.0-or-later
   and fits. Hosting closed plugins is fine, as DAWs do. VST3 needs
   checking before it ships (09):
   - Steinberg's SDK moved to MIT with 3.8 (2025), to be confirmed for the
     version used;
   - nih-plug's VST3 builds, the mixer's among them, go through
     `vst3-sys`, which is GPLv3-only. That makes those binaries GPLv3, not
     "2.0 or later".

   A closed or App Store build has to answer this first.

## Which direction: how to decide

[01-directions.md](01-directions.md) compares the candidate products. The
short version: the plans that pay off in **every** direction come first,
and the ones that pay off in only one wait until that direction is chosen.

| Work | Laptop DJ | Booth host | All-in-one | Performance host |
|---|---|---|---|---|
| Mixer to "playable" (02: cue bus, meters, MIDI) | ● | ● | ● | ● |
| freedj on the host clock (03) | ● | ● | ● | ● |
| Plugin-deck controls (04) | ◐ | ◐ | ● | ● |
| Save / load a set, start without a config (09) | ● | ● | ● | ● |
| Pro DJ Link as a clock source (03) | ○ | ● | ◐ | ◐ |
| Real decks' audio in (05) | ○ | ● | ○ | ○ |
| Library import beyond rekordbox (07) | ● | ○ | ◐ | ○ |
| Pi / Anima bring-up (09) | ○ | ◐ | ● | ○ |

● needed · ◐ helps · ○ not needed

The first four rows are the common trunk, and they are what to build
next whatever is chosen.

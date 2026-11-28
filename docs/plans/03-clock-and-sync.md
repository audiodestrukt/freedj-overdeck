# 03 · Clock and sync

How everything in the box and on the network keeps time: freedj decks, a
drum machine deck, Ableton Live on the same Wi-Fi, CDJs in the booth.

## The decision (made 2026-11-27)

**One clock per box, owned by the host.** Every plugin gets it each block
as its CLAP transport. Sync protocols are *sources* of that clock, and
later *outputs* of it. They are not per-deck features. Why:

- Ableton Link is one peer per app by design. Four decks each on Link
  would be four peers that can fight over the tempo.
- Plugins can't join Link themselves inside a host. They get time from
  the transport, as in a DAW.
- A drum machine plugin needs no Overdeck-specific code to follow it.

## Where it stands (built; not yet committed)

- **`crates/overdeck/src/clock.rs`:** `[clock] bpm, bar, link,
  start_stop`.
  - Free-running, it counts frames.
  - On Ableton Link (`rusty_link` 0.4.9, the SDK, GPL-2.0-or-later), it
    asks for the beat at *host time of the block + output latency*. The
    host time is filtered against the sample clock.
- **`clap-host`:** `Transport` becomes `clap_event_transport` for every
  deck, insert and mixer, each block.
- **The all-in-one header:** tempo with − / +, beat dots, LINK n or
  INTERNAL. On Link, − / + commit to the session.
- **`crates/click`:** Overdeck Click, a beat-following stand-in for a drum
  machine.
- **Tests:**
  - the click lands within one sample of every beat, with the accent on
    each bar;
  - a second Overdeck at 100 BPM joins a 126 BPM one over Link and plays
    at 126.00.

## What is missing

| # | Missing | Who it's for |
|---|---|---|
| 1 | **freedj follows the host transport** | everyone: today the decks ignore the clock |
| 2 | **A tempo master choice**: which deck (or Link, or CDJ) leads | DJs: "sync to deck A" is the normal DJ model |
| 3 | **Pro DJ Link as a clock source** | booth host |
| 4 | **Start / stop and launch on the bar** | performance host |
| 5 | **Overdeck on Pro DJ Link as a player (clock out)** | CDJs syncing to Overdeck |
| 6 | **Tested against Ableton Live and a phone app** | so we can claim it |
| 7 | **MIDI clock out (and in)** | hardware drum machines, older gear |

## The plan

### Step 1: test against real Link apps

- Run `demos/aio-link.toml` against Ableton Live (or the free Link
  test apps from Ableton's GitHub) on the same network. Then:
  - tempo both ways;
  - the bar lines up (quantum 4);
  - phase heard against Live's metronome.
- Record the click and Live's metronome on two channels of one
  interface. Measure the offset; it should be under 3 ms.
- Check `start_stop` with Live's transport.

### Step 2: freedj follows the host (the big one)

What a freedj deck does with the transport when hosted:

| Mode | The deck... |
|---|---|
| **off** (today) | ignores it. Its own pitch fader, and Pro DJ Link SYNC as now |
| **follow tempo** | plays at the host's tempo (pitch = host BPM / track BPM). The DJ nudges phase with the jog. Like SYNC with tempo only |
| **follow beat** (SYNC) | tempo and phase: the deck's beat grid locks to the host's beat, like Pro DJ Link SYNC to master. A nudge is kept as an offset (freedj already does this) |

- **freedj side:**
  1. the plugin reads `clap_event_transport` (nih-plug's
     `context.transport()`);
  2. in the engine, SYNC gets a third source beside Pro DJ Link master
     and its own Link stub: "host".
- **The SYNC key on the deck** chooses the host when hosted. The MASTER
  key makes the deck the tempo master (step 3).
- **freedj's own Ableton Link stub** (`crates/link/src/ableton.rs`) is
  then for the standalone app only. Its comment says Apache 2.0; the SDK
  is GPL-2.0-or-later. Fix the comment in freedj-3000.
- **Test:** two freedj decks on host sync with tracks at different BPMs.
  Both deck outputs' onsets sit within 2 ms of the click's beats for 60 s.

### Step 3: who leads (the tempo master)

DJs expect one master: a deck (the track that's playing out), or the
network. The host clock gets a **leader**:

- `internal`: the BPM knob in the header (today's free-running).
- `link`: the Ableton Link session (today's `link = true`).
- `deck N`: the clock follows deck N's tempo and beat, reported back by
  the deck. The other decks and the drum machine follow it, and on Link
  the session follows it too (we commit the deck's tempo).
- `prodj`: the Pro DJ Link tempo master (step 4).

Rules:
- Only one leader at a time.
- The DJ picks it with the MASTER key on a deck, or in the header.
- When a leader deck stops, the clock holds its last tempo free-running,
  as a CDJ master does.

This needs freedj to *report* its tempo and beat to the host. That is not
a CLAP feature. Choices:

- **(a)** the ODP extension (04) carries the deck's state back:
  `Status { bpm, beat, playing }` each block;
- **(b)** freedj writes it into the display contract's shared memory,
  which is already per deck, already read by the host, and not
  realtime-critical for the screen. But the clock needs it on the audio
  thread.

Plan: (a), with the values in atomics on the audio thread.

### Step 4: Pro DJ Link as a clock source

- **Link owned by the host** (ARCHITECTURE §7 end state): one Pro DJ Link
  node per box. freedj already has the stack (`crates/link/src/prodj.rs`);
  move or share it as a library the host runs. Its pieces:
  - announce and keep-alive;
  - status listening;
  - beat packets (50001);
  - the CDJ-3000's absolute position packets.
- **As a clock source:**
  - beat packets from the tempo master give its BPM and beat-within-bar
    at each beat;
  - between beats, run on at its pitch;
  - smooth with a PLL (a phase-locked loop) so a jitter of a few ms on Wi-Fi
    doesn't wobble the transport. FOLLOW already does this per deck
    (±1.2 ms on the emulator).
- **Latency:**
  - a beat packet arrives after the beat;
  - the player's audio leaves after the packet;
  - our audio comes out `latency_us` later still.

  Calibrate with the emulator, then a real XDJ: a click recorded against
  the player's output, with an offset setting (`[clock] prodj_offset_ms`).
- **Test:** cdj3k-emu as master at 124 BPM, with pitch moves and a pause.
  Overdeck Click stays within 3 ms of the emulator's beats.

### Step 5: start, stop and the bar

For the performance host:
- **Launch quantize:** PLAY on a deck (or a drum machine pattern) waits for
  the next bar (or beat), from the clock.
  - freedj has QUANTIZE for cues and loops already. Extend it to PLAY when
    host-synced.
  - For plugins, the transport's `playing` flag goes true on the bar.
    That covers drum machines that start with the transport.
- **Link start / stop sync** (`start_stop = true`, built):
  - test with Live;
  - decide what stopping means with decks playing. Proposal: the
    transport stops, so drum machines stop, but freedj decks keep playing
    (a DJ never wants the music to stop because Live stopped).

### Step 6: outputs

- **Overdeck as a Pro DJ Link player:** it announces a player number and
  sends beat packets from the host clock. CDJs can then SYNC to Overdeck,
  for a drum-machine-led set. freedj does this per deck today. As the host
  it would be one player that is "the clock", or each deck as its own
  player (as now). The second matches what CDJs expect; keep it.
- **MIDI clock out:** 24 PPQN (pulses per quarter note) from the clock,
  with song position, for hardware drum machines and synths. The
  surface layer already owns MIDI (02 step 3).
- **MIDI clock in:** as a clock source, the least accurate one; later.

## Open questions

- **Host sync on by default** for freedj decks in Overdeck? Probably
  "follow tempo" off, SYNC off, and the DJ turns it on, as on CDJs.
- **One player per deck, or one per box,** on Pro DJ Link? Today it's one
  per deck, and it collides (BOOTH-HOST §3). That's the player-number fix
  either way.
- **Ableton Link and Pro DJ Link at once:** which leads? Proposal: the
  leader is one source; the others are outputs. When CDJs lead, we commit
  their tempo to Link.
- **Half/double time:** a 170 BPM D&B track against a 85 BPM session. Use
  freedj's 4:5 / 2:3 tempo work (its TODO-analysis).

## Risks

- **Output latency reporting** differs by backend (ALSA, CoreAudio,
  WASAPI). It's taken from cpal's timestamps; check it on each, and on the
  Pi. A wrong latency is a constant offset against other Link apps, the
  thing Link users notice first.
- **Wi-Fi jitter** on Pro DJ Link. The PLL needs to be tuned on real Wi-Fi,
  not loopback.
- **freedj's two sync paths** (host and Pro DJ Link) can disagree. Keep
  exactly one active per deck.

## How we'll know

- Recorded offset against Live under 3 ms. Against a CDJ (emulator first)
  under 5 ms.
- Two freedj decks and the click on host sync for a 10-minute mix, with no
  drift you can hear and onsets within 2 ms.

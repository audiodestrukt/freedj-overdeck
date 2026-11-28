# 11 · Real decks: test first, then choose

Written 2026-11-28. Plan 05 lists every way a real deck could come into
Overdeck. Supporting all of them is a long tail of hardware quirks, and
nobody yet knows which of them will perform well enough to be worth it.
This plan comes before 05: three tests, each with a pass/fail line, and
then a cut down to two ways in at most.

## The ways in, and what decides each

| Way in | Who makes the sound | Lives or dies on | Test |
|---|---|---|---|
| **Control mode:** the CDJ is a controller, freedj plays | Overdeck | jog feel = control latency + our audio latency | 1 and 2 |
| **Mirror:** `follow = N`, screen only | the CDJ | the mirror holding on a real network | 3 |
| Mirror + the player's audio into Overdeck | the CDJ, through us | whether anyone needs it | none: wait for a request |
| DVS (timecode CD / vinyl) | Overdeck | round-trip latency | 1 decides whether it is even possible |
| Shadow deck (our stems under a mirrored CDJ) | Overdeck, chasing the CDJ | a lock tight enough to never hear two copies | none: only if control mode fails |

**The guess to prove or kill:**
- keep control mode for your own rig;
- keep the mirror, screen only, for booths you don't control;
- defer the rest.

## Test 1: the latency bench (no hardware needed)

**The question:** how small a block Overdeck can run cleanly with real
decks loaded, and what the round trip is. Control mode and DVS depend
on it; scratching wants about 10 ms or less from hand to ear.

**What Overdeck needs first** (small; none of it exists yet):
- **An underrun counter.**
  - Count cpal stream errors.
  - Also time each callback against its budget (block / rate): a callback
    that overruns its budget is an underrun, even if the backend doesn't
    report one.
  - Log the count, the worst callback and the 99th percentile every 10 s,
    and print a summary at exit.
- **`--block N`** on `run`, overriding the config, so one config can be
  swept.
- **The reported output latency** (already computed for the clock), logged
  once at start.

**Setups:**

| | Desktop | Pi 5 |
|---|---|---|
| Decks | 2, then 4 freedj decks playing real tracks (with key lock on, the default: the worst case for CPU) | same |
| Plus | the mixer, the aio screen open | same, under labwc |
| Blocks | 512, 256, 128, 64 | 512, 256, 128 |
| Rate | 48 kHz | 48 kHz |
| Length | 10 min per setting | 10 min per setting |
| Interface | the desktop's USB interface | a USB interface (the UCA202 freedj boots with, and one better one if to hand) |

**Round trip,** for DVS and as a check on the reported figure:
1. Run a cable from output 1 to input 1.
2. Play a click.
3. Record the input with `arecord` (or a small Overdeck mode once audio
   inputs exist).
4. Measure the delay from send to arrival.

Before Overdeck has inputs, `jack_iodelay` (or PipeWire's equivalent) on
the same interface and block size gives the device's part.

**Pass:**
- **Control mode is worth building** if 2 decks + mixer + screen run at
  **256 frames or less with no underruns in 10 min** on the machine it is
  for (desktop for the laptop rig; the Pi for the box). Output latency is
  then about 5–8 ms, plus the controller's.
- **DVS is worth building** only if the measured **round trip is 12 ms or
  less** at a clean setting. Otherwise scratching on timecode will feel
  worse than Serato, and nobody switches for that.
- **If 512 is the floor:** find out where the time goes (a profile of one
  callback: decks, key lock, mixer) before giving up. The likely fixes are
  freedj's key-lock engine choice (WSOLA is far cheaper than Rubber Band)
  and running decks on threads.

## Test 2: control mode on the XDJ-1000MK2

**The question:** can Dan's XDJ drive a freedj deck in Overdeck well enough
that a scratch feels like the XDJ itself?

**Steps:**
1. **Find out what it sends** (BOOTH-HOST §2.3's first step):
   - put the XDJ in its control mode on USB;
   - capture with `aseqdump` / `amidi -d` for MIDI and `usbhid-dump` or
     Wireshark's usbmon for HID;
   - list jog (touch and turn), PLAY, CUE, hot cues, tempo fader;
   - note anything that only appears after a handshake.
2. **If MIDI carries it:** write a `controllers.toml` mapping in the shape
   freedj's DJ2Go preset uses, and a MIDI surface driver for Overdeck (02
   step 3 needs one anyway) that sends ODP to one deck. Jog turn and touch
   through `ParamAdapter` today; through the ODP extension once it exists
   (04 step 4).
3. **If only HID carries it:** stop and decide. freedj's `crates/link` has
   the CDJ-3000 LAN HID transport, but the XDJ's USB HID is a different
   job. Record what the handshake looks like and weigh it against test 1's
   results.
4. **Play it:**
   - a 5-minute mix: freedj on the XDJ, a second freedj deck on the
     keyboard or DJ2Go;
   - then scratching: baby scratches, chirps, a backspin.

   Do it at the smallest clean block from test 1.

**Measure:**
- **Control latency:** film the jog and the speaker at 240 fps, or tap the
  jog's touch plate and record the MIDI timestamp against the audio. Note
  the control's part separately from the audio's.
- **Jog resolution:** ticks per turn, compared with freedj's
  `JOG_SECS_PER_TICK`.

**Pass:**
- everything in the list in step 1 works without a handshake;
- jog-to-ear is **under 15 ms**;
- Dan, scratching, can't tell it apart from the XDJ playing its own
  stick. That is the real line: write down what feels off if anything
  does.

## Test 3: the mirror on a real network

**The question:** does `follow = N` hold a real XDJ (not the emulator or a
recording) on an ordinary network, and does the player-number fix hold
with real players?

**Prerequisite:** the player-number fix in freedj (05 step 1). Without
it, deck 2 clashes with a real player 2.

**Setup:**
- Overdeck on the desktop or laptop with 2 decks: deck A a freedj deck,
  deck B `follow = 2` (the XDJ set to player 2).
- Network: first a switch, then the same over Wi-Fi (a booth's network is
  often a cheap router).

**Steps:**
1. 10 minutes of the XDJ playing its own stick, while deck A syncs to it
   (Pro DJ Link SYNC, as freedj does now).
2. Pauses, cue jumps, hot cues, a loop, and pitch moves to ±8 %.
3. Watch the peer table (freedj's log) for number flips.
4. Record the XDJ's line out and deck A's output on two channels. Check
   the beats against each other, to see the sync, not just the mirror's
   screen.

**Pass:**
- No player-number flip in 10 min.
- The mirror's playhead is within one beat after every cue jump, hot cue
  and loop exit, and back on the beat at the next beat packet.
- Deck A's beats within **5 ms** of the XDJ's over the 10 min on the
  switch. Note the Wi-Fi figure separately; it is the booth case.

## After the tests: the cut

| Result | Keep | Drop or defer |
|---|---|---|
| 1 passes, 2 passes, 3 passes | control mode (own rig), mirror screen-only (booths) | audio inputs, DVS (unless 1's round trip passed and someone asks), shadow deck |
| 1 passes, 2 fails on the handshake | mirror; control mode only for players that send MIDI | the HID work, unless it is the only way to get CDJ-3000s |
| 1 fails (512 is the floor) | mirror | control mode and DVS until the profile finds the time |
| 3 fails on Wi-Fi only | mirror, switch-only, said in the docs | — |
| 3 fails on a switch | fix the mirror first: it is the booth host's only way in | — |

Then rewrite plan 05 around what is kept. Delete what is dropped from it,
rather than leaving it as "later", so the plan stays a plan.

## Order

1. Test 1's instrumentation, then the desktop sweep. Do this first: it
   needs no hardware, and its answer decides whether test 2 is worth the
   setup.
2. The player-number fix in freedj, then test 3 (the XDJ on a switch).
3. Test 2. The capture in its step 1 can happen any time the XDJ is out.
4. The Pi sweep (test 1), once freedj's CLAP is built for aarch64 (09
   step 7).

## Results

### Test 1, desktop, 2026-11-28: the first sweep

**Setup:**
- i9-14900K;
- PipeWire 1.6.2 through its ALSA plugin, with `PIPEWIRE_LATENCY` set to
  the block size, to the default sink;
- 2 and 4 freedj decks at +3 % pitch (key lock working), the mixer, and the
  aio screen;
- 40 s per setting (not yet 10 min);
- `demos/bench-2.toml` / `bench-4.toml`.

**Instrumentation:** `crates/overdeck/src/stats.rs` and `run --block N`.

| Decks | Block | Budget | p50 / p99 of budget | Worst | Over budget | Gaps | Verdict |
|---|---|---|---|---|---|---|---|
| 2 | 512 | 10.67 ms | 3 % / 13 % | 1.55 ms | 0 | 0 | clean |
| 2 | 256 | 5.33 ms | 3 % / 13 % | 3.65 ms | 0 | 24 | not clean |
| 2 | 128 | 2.67 ms | 2 % / 7 % | 2.84 ms | 2 | 155 | not clean |
| 2 | 64 | 1.33 ms | 3 % / 14 % | 2.21 ms | 3 | 199 | not clean |
| 4 | 512 | 10.67 ms | 3 % / 14 % | 1.61 ms | 0 | 0 | clean |
| 4 | 256 | 5.33 ms | 3 % / 14 % | 0.87 ms | 0 | 0 | clean |
| 4 | 128 | 2.67 ms | 3 % / 8 % | 0.68 ms | 0 | 17 | not clean |
| 4 | 64 | 1.33 ms | 6 % / 16 % | 1.87 ms | 3 | 74 | not clean |

**What it says:**

1. **The host's own work is not the limit.**
   - Four decks plus the mixer take 3 % of the budget at the median at
     every block size, and the 99th percentile stays under a fifth.
   - The misses are **gaps**: callbacks arriving late, not running long.
   - The gaps don't follow the load (2 decks at 256 had gaps; 4 decks at
     256 had none).
   - So they are the path to the device (PipeWire's ALSA plugin and its
     scheduling), not Overdeck. The gap count is also only a proxy: through
     PipeWire a late callback is not always a heard dropout.
   - **Next:** rerun on a direct ALSA `hw:` device (PipeWire suspended),
     or on PipeWire's native or JACK API, with a USB interface, to get real
     xruns.
2. **The decks' DSP isn't in these numbers,** and that matters more.
   - freedj's plugin plays from a ring that the deck's own thread fills
     (freedj-3000 `crates/app/src/audio.rs`): 8,192 samples, 85 ms, kept
     about 3/4 full, so about **64 ms queued** at 1×. The host's callback
     only copies out of it.
   - A scrub stays `SCRUB_AHEAD_S` = **50 ms** ahead.
   - So a jog move reaches the ear 50 ms or more later, and a nudge or
     pitch move about 64 ms later, whatever block the host runs. That is
     5–6× the 10 ms target.
   - **This, not the host, decides control mode and DVS.** freedj has an
     output mode that runs the processor from the callback
     (`AudioOut::runs_processor`). Test the plugin in that mode, or with a
     small `OPENDECK_RING_MS`, before test 2.
3. **The reported output latency is 0.0 ms** through PipeWire's ALSA
   plugin: cpal's playback timestamp equals the callback's. The Link clock
   (03) is then not allowing for latency on this setup. Fall back to the
   block size × periods when the timestamp gives nothing, and check it on
   a `hw:` device. **Done:** two blocks when the device reports nothing, or
   `[clock] latency_ms` from a measurement; logged once at start.

**Verdict so far:** not yet decided.
- The host passes at 256 with 4 decks, through PipeWire.
- Its real floor needs a `hw:` run.
- The deck's ring has to come down to about 10 ms for control mode to be
  worth building.

**Next steps:**
1. measure freedj's hand-to-ear latency in the plugin (a jog step in →
   the audio's change out, from `render`);
2. try the small-ring and processor-in-callback modes;
3. rerun this sweep on `hw:`.

### Test 1, step 1, 2026-11-28: how fast a freedj deck answers in Overdeck

**Method:**
- `overdeck render` writes `events.csv`: each control, and the frame
  where the deck took it (the engine's probe).
- The deck plays a click train: a 2 ms burst every 25 ms.
- A script measures from the control's frame to the change in the deck's
  own output (`deck0.wav`). The host's block size and the device are not
  in the figure, so add them for hand-to-ear.
- Runs vary by about ±5 ms, because the controls pass through polling
  threads: Overdeck's main loop, and the plugin's 1 ms parameter thread.

| Control | Rubber Band (default), 256 | Rubber Band, 64 | WSOLA, 256 |
|---|---|---|---|
| PLAY → sound | 11–16 ms | 20 ms | 16 ms |
| Pause → silent | 0–11 ms | 3 ms | 18 ms |
| Jog while paused → sound (scrub) | 7–11 ms | 16 ms | 33 ms |
| **Pitch move while playing → heard** | **110–131 ms** | **119–140 ms** | **91–113 ms** |

Bungee reports 8,193 frames (170 ms) of latency of its own, and it smears
the clicks too much to measure.

**What it says:**
- **Start, stop and scrubbing are fine** (7–20 ms). The ring is flushed on
  those, and the scrub renders just ahead.
- **Anything continuous while playing is not.** A pitch move, a nudge, and
  DVS (where the record's speed changes all the time) all queue behind
  the ring, about 64 ms, plus the stretcher. That's 90–140 ms, 10× the
  target.
- The stretcher is the smaller part (WSOLA saves about 20 ms). The ring is
  the larger part.
- `OPENDECK_RING_MS` can't shrink it: its floor is
  `BACK_PRESSURE_SLOTS * 2` = 8,192 samples, which is already the
  default. The ring is sized for a 0.25× worst case at 512-frame blocks.

**What freedj needs for control mode and DVS while playing:**
- a ring sized to the speed actually playing and the host's block (not
  the 0.25× worst case), or a flush on a speed change, as on a seek;
- or the processor run from the host's callback
  (`AudioOut::runs_processor`), which has no ring at all.

Either is freedj work. Until it's done, control mode is fine for PLAY,
CUE, hot cues and scrubbing a paused deck, but a jog nudge or a scratch on
a playing deck lags by about 0.1 s.

**After freedj c7d1fc5** (the ring filled only to one block at the
current speed, plus two of the largest requests seen, plus 8 ms):
- a pitch move at 256 frames is heard **66–101 ms** after it, down from
  111–131. freedj measured that, and `tools/latency/run.sh` here gives
  77–97;
- WSOLA: 71–102 ms;
- PLAY, pause and scrub: unchanged.

What's left, by freedj's account:
- about 25 ms of ring;
- the stretcher's own delay;
- the plugin's event path: parameters reach the deck through a channel
  and are applied once per drawn frame, up to 16 ms.

The next lever is waking the deck loop on an event, or the plugin storing
the speed straight into the audio path.

| Test | Date | Setup | Result | Verdict |
|---|---|---|---|---|
| 1 desktop | 2026-11-28 | PipeWire ALSA, 40 s | host clean at 256 with 4 decks | open: needs `hw:` |
| 1 step 1 (deck answer) | 2026-11-28 | render, click train | start/stop/scrub 7–20 ms; a pitch move while playing 90–140 ms (the ring) | freedj's ring must shrink for nudge, scratch and DVS |
| 1 step 1, after freedj c7d1fc5 | 2026-11-28 | same | pitch move 66–101 ms | better; the event path (≤16 ms) and the stretcher are next |
| 1 step 1, after freedj 6d3d536 | 2026-11-28 | same | pitch move 55–83 ms; PLAY 5–11, pause 0–5, paused jog 8–12 | events now wake the deck loop; left: ~20–29 ms of ring and the stretcher's own delay |
| 1 Pi 5 | | | | |
| 2 | | | | |
| 3 switch | | | | |
| 3 Wi-Fi | | | | |

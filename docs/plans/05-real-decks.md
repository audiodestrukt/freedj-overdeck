# 05 · Real decks

"Real mirrored decks": CDJs and XDJs beside plugin decks. You see them on
the same screen and, if their audio comes in, hear them on the same mixer.
ARCHITECTURE §7 has the design, and BOOTH-HOST §2–3 has stems and the
follow test. This plan is the order of work.

> **Waiting on [11-real-deck-tests.md](11-real-deck-tests.md).** Not every
> way in below will be built. Three tests decide which perform well enough
> to keep (the guess: control mode for your own rig, the mirror screen-only
> for booths), and this plan gets rewritten around them.

## Where it stands

- **`follow = N`** (17514c0): a slot is a freedj deck in FOLLOW mode. It
  loads what Link player N loads (over LINK: dbserver, or the stick's
  `export.pdb` over NFS), and shows its playhead, PLAY, pitch, MASTER and
  SYNC. It takes PLAYER No. AUTO.
- **Accuracy:**
  - against an emulated CDJ-2000 (freedj-esp firmware): within ±1.2 ms per
    beat, held within 1.2 ms on pause;
  - CDJ-3000 position packets: median 0 ms, p95 7 ms;
  - XDJ-1000MK2: exact at each beat, and runs on at its pitch between
    beats.
- **Not built:**
  - the real player's audio into Overdeck;
  - pass-through in the plugin;
  - ASRC;
  - host-owned Pro DJ Link.
- **Found and open** (BOOTH-HOST §3):
  - plugin decks after the first claim fixed player numbers and clash with
    real players;
  - freedj-esp firmware doesn't defend its number;
  - `OPENDECK_PLAYER` isn't read by the plugin.

## The plan

### Step 1: the player-number fix (small, do first)

In freedj's plugin, every deck after the first takes AUTO, or claims its
number only if nobody holds it. Without this, a booth with a real player 2
breaks deck 2. Also have the plugin read `OPENDECK_PLAYER`, or take a
`player = N` field Overdeck writes into the state, like `follow`.

**Test:** an emulated player 2 plus two Overdeck decks. No flip in the
peer table over 5 min.

### Step 2: audio inputs in the engine

- **Config:** `[[deck]] input = [2, 3]`, the device's input channels 3–4.
- **Engine:** opens a cpal input stream on the same device as the output,
  so it runs on the same clock and needs no ASRC. A ring buffer carries
  input → output, sized one block plus some slack. A deck's `input` feeds
  the plugin's main input port.
- **Measure:** round-trip latency, which adds the input's latency to the
  player's.
- **Test:** a loopback cable or a virtual device (PipeWire / ALSA loop).
  A tone on input 3 comes out of the mixer channel.

### Step 3: pass-through in freedj (FOLLOW)

- **freedj:** a FOLLOW deck passes its input port to its output: gain,
  then the deck's OUTPUT GAIN.
- **Its waveform:** the PERFORM view's live waveform then shows the real
  player's sound. The detailed waveform comes from the track fetched over
  LINK, as now.
- **Alternatively,** skip the plugin. Overdeck routes `input` straight to
  the mixer channel and the FOLLOW deck is screen only. That is simpler
  and the first version. Pass-through in the plugin matters only for the
  shadow deck (stems, 08).
- **Plan:** Overdeck-side routing first (`input` with no plugin audio,
  `out` of the deck muted). Plugin pass-through when 08 needs it.

### Step 4: inputs on another clock (ASRC)

- **The case:** a player's S/PDIF out into an S/PDIF input on a different
  interface from the output. The two run on two crystals.
- **ASRC:** measure the ratio (the input ring's fill level, as a
  controller), then resample with a small polyphase or windowed-sinc
  filter at a ratio that changes slowly. freedj already uses `rubato`.
  Its async resampler takes a changing ratio, so use that rather than
  writing one.
- **Test:** two USB interfaces with a tone in and the mix out for an hour,
  no clicks and no drift. Check the ratio against a known clock offset.

### Step 5: host-owned Pro DJ Link

ARCHITECTURE §7's end state, which 03 step 4 also needs:
- one node per box;
- a player number per slot;
- one media server;
- one status feed that both plugin decks and mirrors read.

This also fixes "two decks in one process collide on the dbserver port".

How freedj decks get it when hosted:
- **(a)** freedj's link stack stays in the plugin, but in "client" mode:
  Overdeck runs the node and serves status to plugins through an
  extension or shared memory;
- **(b)** the link stack is a library crate both use, and freedj's plugin
  turns its own off when the host says it has one.

(b) is less code to move. Decide when we're there.

### Step 6: what a booth host does with all this

Once real decks are in the box:
- **One screen of the booth:** every player's waveform, grid and phrase
  (06).
- **Phrase-aware visuals and lights:** freedj serves phrase data. The
  host knows every deck's phrase and the beat.
- **Recording with metadata:** a set recording with a tracklist, from
  every deck's loads and fader moves.
- **Stems for real decks:** see 08 and BOOTH-HOST §2.

## Open questions

- **Which first rig?** Dan's XDJ-1000MK2:
  - its line out into the desktop's interface for step 2;
  - its coax S/PDIF for step 4, if an interface with S/PDIF in is to
    hand.
- **Does a booth host want the real decks' audio at all?** In most booths
  it goes into the club's DJM, and Overdeck is a screen plus a third deck
  into a spare DJM channel. Audio in matters for our own rig and for
  stems.
- **CDJ as controller vs follow** (BOOTH-HOST §2.3): both stay. Control
  mode is a surface driver (ARCHITECTURE §1), not this plan.

## Risks

- **Booths are hostile:** shared networks, DHCP, unknown firmware. The
  player-number defence and Wi-Fi jitter matter more than accuracy on our
  bench.
- **We never send anything a player could misread.** FOLLOW only listens.
  Keep it so until the host-owned node has been tested against real
  players.

## How we'll know

- **XDJ-1000MK2 on line in:** it is heard on mixer channel B and mirrored
  on screen, beside a freedj deck on A, synced to it, for a 10-minute mix.
- **The same with S/PDIF** on a second interface for an hour, with no
  clicks.

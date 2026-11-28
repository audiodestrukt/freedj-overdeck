# Real decks in Overdeck: FOLLOW, HID and DVS

Written 2026-11-28. A design, not yet built past what is marked built.

**The goal (Dan):** mix virtual decks and real decks in one live set, switch
live which one is playing, and keep every deck's display in sync. Every deck
counts, from a CDJ-3000 down to a CDJ-1000 or a turntable.

## What "mirroring" means

The features list says "mirroring". It covers two things that work in
opposite directions, and a third path for decks that can do neither:

| | Who plays the track | Who draws the screen | Audio into Overdeck |
|---|---|---|---|
| **FOLLOW** (built: freedj `follow.rs`, Overdeck `follow = N`) | the real player, off its own stick | Overdeck mirrors the player | the player's line out into an input (not built) |
| **HID** (built on the emulator: freedj `surface/lanhid.rs`) | a freedj deck in Overdeck | the player's own screen mirrors the freedj deck | none needed: the audio is already in the host |
| **DVS** (built in freedj: `dvs.rs`; desktop turntable test passed 2026-11-24) | a freedj deck in Overdeck, driven by a timecode CD or record | Overdeck (the deck's screen shows the timecode) | the timecode into an input |

In short: in FOLLOW, Overdeck follows the deck. In HID and DVS, the deck
plays Overdeck. HID and DVS put all the audio in the host, which is what
makes live switching simple.

## One model: a real deck is a surface bound to a slot

- A **slot** is a freedj deck (or any CLAP instrument) in Overdeck. It owns
  the track, the audio, the stems and the effects.
- A **surface** is anything that drives a slot: a CDJ over HID, a CDJ-1000
  through DVS, a MIDI controller, a touch screen. A surface is bound to one
  slot at a time.
- **Switching live = rebinding.** Pointing CDJ 2 from slot B to slot C is a
  host action. Both decks keep playing; only what drives them and where the
  CDJ's screen points changes. Nothing on the CDJ is touched.
- **FOLLOW is the exception:** the player keeps its own track, and the slot
  is screen only (later, with the player's audio from an input).

## Every deck, by tier

| Deck | Link | How it drives a slot | Its own screen |
|---|---|---|---|
| CDJ-3000 | yes | HID over LINK (CONTROL MODE) | fed by us: exact |
| XDJ-1000MK2, CDJ-2000NXS2, CDJ-2000nexus | yes | USB MIDI/HID controller, or DVS | its own controller page; waveform on Overdeck |
| CDJ-1000 MK1–MK3, CDJ-2000 (pre-nexus), turntables, anything with an audio out | no (pre-nexus: no position) | DVS with a timecode CD or record | none useful; Overdeck draws the deck |
| Any Link player playing its own stick (a guest DJ) | yes | none: FOLLOW | its own; Overdeck mirrors it |

DVS is the floor: any deck with an audio out can drive a slot. A CDJ-1000's
jog (vinyl mode), pitch fader, cue and reverse all act on the timecode CD, so
they all reach the slot.

## Switching between real and virtual mid-track

- **Real deck → slot it controls:** already the HID and DVS model.
- **DVS deck → plain virtual deck:** stop or lift the timecode. The DVS code
  already hands the deck back to INT at the record's speed, and takes it back
  when the needle drops (ABS/REL).
- **FOLLOW deck → virtual (the "takeover"):** the FOLLOW slot knows the track,
  position and pitch, so it can start playing in place from that point while
  the mixer crossfades from the player's input to the slot. Not built.
- **Virtual → a CDJ playing it itself:** not possible. Entering CONTROL MODE
  drops the player's loaded track, and there is no way to load a position
  into a standalone player. Use HID instead (the CDJ becomes the controller).

## What has to be built, in order

1. **Built (2026-11-28): audio inputs in the engine** (plans/05 step 2): `[[deck]] input =
   [a, b]` picks two input channels of the output device, so they share the
   output's clock and need no resampling. The engine feeds them to the slot's
   main input port. `clap-host` already passes input ports
   (`process_with_inputs`).
2. **Built (freedj 0fb18e8): a main input on freedj's plugin, and DVS reading it.** Today the plugin
   has no main input (`main_input_channels: None`) and DVS opens a cpal input
   itself. Hosted, DVS must decode the plugin's input port instead, so the
   host owns the device and each slot gets its own pair.
3. **Several DVS decks at once:** follows from 1 and 2 (one input pair per
   slot). `OPENDECK_DVS_INPUTS` stays for the standalone app.
4. **Timecode CDs:** test a Serato control CD in a CDJ-1000 against the
   decoder (CV02.5, the same signal as the record, untested), and handle the
   CD's end the way Serato does. Serato's audio never goes in a repo. Later:
   our own timecode signal, so we depend on nobody's CD.
5. **Per-slot deck panels on Overdeck's screen** for surfaces that can't
   draw: the DECKS view's per-deck screens already exist (ALL-IN-ONE).
6. **Surface binding and live rebinding** in the host: `[[surface]]` entries
   bound to slots, and a key or panel control to rebind live.
7. **HID over LINK on real hardware:** the UDP transport (built only over the
   emulator's socket), then one real CDJ-3000 against Overdeck.
8. **FOLLOW audio and takeover:** the player's line in on its slot's mixer
   channel, then the in-place takeover above.

## Latency (from the bench, plans/11 test 1)

Overdeck's callback is not the limit (4 decks + mixer: 3 % p50, 14 % p99
of a 256-frame block). Where freedj adds latency depends on the path:

- **DVS: not the ring.** While the record drives, the output callback
  reads the track itself at the record's speed (`DvsRender::fill`, in the
  app and the plugin alike) and the ring is flushed. Hand to ear is about
  one input block + the decoder's 10 ms speed update + one output block:
  roughly 15–25 ms at 256 frames. Not yet measured end to end.
- **The jog scratch: fixed (freedj b98568f).** A paused jog or a VINYL
  scratch is now read in the output callback too (`ScrubRender`): a buffer
  behind the wheel, where it was 50 ms.
- **Still through the ring: a CDJ-mode nudge while playing.** It changes
  the stretcher's speed, so it is heard after the ring (8192 samples,
  about 3/4 full: ~64 ms) plus the stretcher's own latency. A nudge is a
  tempo move, not a scratch, so this matters less; the fix would be a
  varispeed trim in the callback on top of the stretched audio.

## Open questions

- **HID's identity.** The handshake poses as rekordbox, with the identity from
  a private, gitignored conf. It works on the emulator. Shipping it in a
  product is a licensing and trademark decision for Dan.
- **Controller pages on Link players.** Does the XDJ-1000MK2 or NXS2 give
  anything over USB beyond MIDI that could feed its screen? Unknown; until
  then their waveform lives on Overdeck.
- **CDJ-1000 MK3 MIDI.** Unverified. DVS covers it either way.
- **Inputs on another clock** (an S/PDIF input on a second interface): plans/05
  step 4 (ASRC with rubato). Not needed for line inputs on the output device.

## How we'll know

- **CDJ-1000 + Serato CD into the desktop DVS:** the deck follows play, cue,
  pitch, vinyl-mode scratching and reverse, with steady pitch (same checks as
  the turntable test).
- **Two DVS slots in Overdeck:** a CDJ-1000 on inputs 1/2 drives slot A, a
  turntable on 3/4 drives slot B, mixed on channels A/B for 10 minutes.
- **Live rebinding:** a surface moves from slot A to slot B mid-track with no
  glitch in either deck's audio.

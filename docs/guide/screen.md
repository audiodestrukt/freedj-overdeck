# The screen

The screen is `overdeck-panel`, a separate program that Overdeck starts
when `panel = true`. It talks to the host over a local socket (see
[the panel protocol](panel-protocol.md)), so it shows what the host has. It
doesn't keep state of its own. Closing it stops Overdeck.

It comes in two layouts. A handheld has a third, `overdeck-handheld`
(`screen = "handheld"`), described in [A handheld](handheld.md).

## The mixer panel (`screen = "mixer"`, the default)

The mixer panel is the mixer's controls in a window. The decks keep their
own windows. Put them side by side with `dock = true`.

## The all-in-one screen (`--aio`)

This is a 1024×600 screen, laid out as a four-channel all-in-one unit
would be. The decks draw into it rather than opening windows. Use
`--windows` to give them their windows back.

### The header

| | |
|---|---|
| Tabs | DECKS, PERFORM, MIXER, BROWSE |
| Tempo | With − and + to change it. On Link this moves the whole session |
| Beat | Where the bar is |
| Link | The number of Link peers, when Link is on |
| LEARN / LEARNED | MIDI learn status (see below) |

### DECKS

Each deck's own screen, live. A freedj deck draws its full screen here,
and a touch on it goes to that deck.

A deck with no screen of its own (a drum machine, any instrument) gets a
card instead. The card shows:
- the plugin's name;
- the bar and beat, with a dot per beat and the downbeat in amber;
- the tempo;
- its first eight parameters.

A freedj deck shows the card only until its screen arrives.

With two decks, a mixer sits under them. It has the Trim, High, Mid and Low
knobs, a CUE key, a fader and a meter for each channel, then the
crossfader and master. With four decks, the screens fill a grid and the
mixer has its own tab.

### MIXER

A full channel strip for each deck: Trim, High, Mid, Low, Filter, the
A / THRU / B assign, CUE, the fader and a meter. On the master row:
- the crossfader;
- Master, with L/R meters;
- CUE/MST and PHONES.

### PERFORM

Each deck's live three-band waveform, drawn from its actual output, and a
card with CUE and PLAY that drive the deck.

### BROWSE

Tracks to LOAD onto any deck. The list is the audio files in the folder of
the first deck's track: mp3, wav, flac, m4a, aif/aiff and ogg.

## Controls

- **Knobs:** drag up or down.
- **Faders:** drag, or click where you want the fader to be.
- **Reset:** double-click a knob or fader to set it back to its default.
- **Keys:** CUE lights amber when it's on.
- **Meters:** each shows the peak since the last frame. They're green, turn
  amber from −6 dB and red from −1 dB, and have a clip lamp that holds for
  a second. The host measures them (a deck after its inserts, the master,
  and the phones), so they work with any mixer plugin.
- **Right-click to learn:** right-click any mixer control, then move a knob
  on a MIDI controller. See [MIDI and OSC](midi-osc.md#midi-learn).

Everything on the screen moves when automation, MIDI or OSC moves it. You
can take over any control at any time.

## Picking the first tab

`OVERDECK_TAB=mixer` (or `perform`, `browse` or `decks`) sets which tab the
screen opens on. The demos and screenshots use it.

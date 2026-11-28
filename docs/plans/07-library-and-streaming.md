# 07 · Library and streaming

"Probably track library compatibility, maybe streaming services." A DJ
arrives with years of prepared tracks: cues, grids, playlists, and
sometimes stems. If Overdeck can't read them, it's a second library to
keep up, and nobody switches.

## Where it stands

- **freedj** (each deck, on its own), per freedj-3000 docs/FEATURES.md:
  - reads rekordbox USB sticks (`export.pdb`): categories, grids, hot and
    memory cues with colours, loops, phrases, previews and covers;
  - reads tracks over Pro DJ Link from players and from rekordbox
    (dbserver + NFS);
  - BROWSE and SEARCH a folder;
  - analyses untagged tracks (BPM / grid, key, phrases);
  - plays OverCue Desktop's prepared stems.
- **OneLibrary** (rekordbox's new encrypted USB library) is planned in
  freedj; today it reads the Device Library that rekordbox 7.2.11+ still
  writes alongside it.
- **Overdeck:** the aio's BROWSE lists files and LOADs them onto a deck by
  writing the deck's track into its saved state. There is no shared
  library and no search across decks.

## The plan

### Step 1: one library for the box

- Overdeck owns the **library index**; the decks don't each scan. That
  follows from "the host owns every bus".
- **Sources:**
  - folders;
  - rekordbox sticks plugged in;
  - later, the other formats below.
- One search box. Results show:
  - BPM and key (from the source's analysis, or freedj's cache);
  - compatibility with the playing track: harmonic key, BPM within the
    pitch range.
- LOAD puts the track on a deck with its cues and grid:
  - **rekordbox data:** freedj reads it from the stick itself, given the
    path, so the host only has to name the file and the stick;
  - **our own index:** the host passes the ID (needs the ODP extension,
    04, or a state field like `track`).
- **Crate:** reuse freedj's `crates/rekordbox` and `crates/db` as
  libraries. Don't write a second rekordbox reader.

### Step 2: reading other apps' libraries

| Source | Where it lives | What it has | Notes |
|---|---|---|---|
| **rekordbox** (stick) | `export.pdb`, ANLZ files | everything | done in freedj |
| **rekordbox** (desktop) | `master.db`, an encrypted SQLite (SQLCipher) | everything | the key is widely published by open-source tools (pyrekordbox). Check the legal side before shipping it. Read-only |
| **Serato** | `_Serato_/database V2`, crates, cues in file tags (GEOB) | cues, loops, colours, BPM, grid ("beatgrid" tag) | the tag formats are documented by open-source projects (Mixxx reads them) |
| **Traktor** | `collection.nml` (XML) | cues, loops, grid (one anchor + BPM), playlists | the easiest one: plain XML |
| **Engine DJ** | `Engine Library/Database2/m.db` (SQLite) | cues, loops, grid, playlists, stems | open SQLite. Mixxx exports to it |
| **Mixxx** | `mixxxdb.sqlite` | cues, grid, crates | open |
| **Apple Music / iTunes** | `Library.xml` export | playlists only | good for a laptop DJ's playlists |

- **Order, by audience and effort:**
  1. Traktor NML;
  2. Serato tags;
  3. Engine;
  4. rekordbox desktop.

  Mixxx and iTunes are cheap extras.
- **Grids differ:**
  - Traktor has one anchor and a BPM;
  - rekordbox has per-beat times;
  - Serato has markers.

  Convert to freedj's grid model on load. freedj's analysis is the
  fallback.
- **Read only, at first.** Writing back (cues set in Overdeck appearing in
  rekordbox) is a lot more risk. Plan an export later, to a rekordbox
  stick for CDJs: that's the booth use, and freedj already serves our cues
  over Link.

### Step 3: preparing tracks

- **Analysis on import,** in the background:
  - grid;
  - key;
  - phrases;
  - the waveform freedj needs.

  freedj does it at load today, with a cache. Doing it on import makes
  loads instant and the library's columns full.
- **Stems on import** for tracks without them (08), as a background queue,
  with a size limit.

### Step 4: streaming

The facts (BOOTH-HOST §2.5, as of 2026-11):
- Spotify returned to DJ software in September 2025, as a licensed
  integration in rekordbox, Serato and djay;
- on Spotify tracks there, no stems and no offline storage.

Other services offer DJ integrations through partner programmes:
- Beatport / Beatsource streaming;
- TIDAL;
- SoundCloud Go+;
- Apple Music (in some apps).

Each has its own terms on caching, stems, recording and which platforms.

**The rule:** only through a partner programme, and only what its terms
allow. Capturing a stream to split or keep it is out.

**The plan:**
1. Write to the services with DJ programmes (Beatport / Beatsource first:
   their programme is built for DJ apps, and electronic DJs are the
   audience). Ask:
   - whether a GPL app can join;
   - whether a Linux / Pi device can;
   - whether stems are allowed on their tracks.
2. Architect for it anyway. A library source is a trait: list, search,
   metadata, and a byte stream for a track. A streaming source is one
   more implementation.

Licensing will decide this, not code. The likely blocker is a GPL client
holding an API secret; partner SDKs are often closed. Find out early,
because it could rule streaming out for an open-source app entirely.

## Open questions

- **Does the laptop DJ (01 A) need library import to try Overdeck at all?**
  Probably: a folder of MP3s isn't how DJs keep music. A rekordbox stick
  works today, through freedj.
- **Is a rekordbox stick enough** for the first story? Most club DJs have
  one, but laptop DJs may not.
- **Where the library lives:** a SQLite index in `~/.local/share/overdeck/`,
  or freedj's own? Proposal: share freedj's cache format, so a track
  analysed on the iPad isn't analysed again.

## Risks

- **Reading others' databases:** they change format without notice
  (rekordbox 7's OneLibrary is the recent example). Keep the readers
  isolated and tested on fixture files, as freedj does with byte-built
  tests.
- **rekordbox desktop's encryption:** reading it is common in open-source
  tools. Still, ask before shipping it.

## How we'll know

- A Traktor user's `collection.nml` (a real one, with permission) loads
  with cues and grids that line up with Traktor's: checked on 20 tracks.
- A search over a 10,000-track library returns in under 50 ms on a Pi 5.

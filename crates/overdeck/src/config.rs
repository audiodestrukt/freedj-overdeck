//! `overdeck.toml`: which decks, where their audio goes, which hardware.
//!
//! ```toml
//! sample_rate = 48000
//! block = 256
//!
//! [[deck]]
//! plugin = "~/.clap/OpenDeck.clap"
//! track  = "~/Music/a.mp3"
//! out    = [0, 1]            # device channels (left, right)
//!
//! [[deck]]
//! plugin = "~/.clap/OpenDeck.clap"
//! track  = "~/Music/b.mp3"
//! out    = [2, 3]
//!
//! [[step]]                   # a scripted input (tests, demos)
//! at = 4.0                   # seconds after start
//! deck = 0
//! play = true                # or cue / touch (bool), jog (ticks), pitch (%)
//! ```

use anyhow::{bail, Context, Result};
use odp::{Control, Input};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_rate")]
    pub sample_rate: u32,
    #[serde(default = "default_block")]
    pub block: u32,
    /// The sound card's buffer, in frames, when it should be bigger than a
    /// block (the audio is still rendered a block at a time).  A TrimUI's
    /// dmix wants several of its 2048-frame periods.  None: `block`.
    #[serde(default)]
    pub buffer: Option<u32>,
    /// Put the decks' windows side by side (freedj's OPENDECK_TILE).  On a
    /// Wayland desktop the decks go through XWayland for it, since Wayland
    /// doesn't let a client place its windows.  A stopgap until the decks
    /// draw into Overdeck's own window (docs/ARCHITECTURE.md §3).
    #[serde(default)]
    pub dock: bool,
    /// Open the mixer's panel (`overdeck-panel`, beside this binary).
    #[serde(default)]
    pub panel: bool,
    /// The panel's screen: "mixer" (default), "handheld" (640×480, SDL, the
    /// pad: crates/handheld) or "aio", an all-in-one unit's
    /// 1024×600 screen (four decks, browse).  `overdeck run … --aio` sets it.
    #[serde(default)]
    pub screen: Option<String>,
    /// The decks draw their screens into the unit's screen (the display
    /// contract, `overdeck-display`) instead of opening windows.  `--aio`
    /// turns it on; `--windows` keeps the decks' own windows.
    #[serde(default)]
    pub display: bool,
    #[serde(rename = "deck", default)]
    pub decks: Vec<DeckCfg>,
    /// Players that come and go: a FOLLOW deck for each number listed,
    /// shown (its channel on the screen, its deck in the deck view) only
    /// while that player is on Pro DJ Link.  Plug a player in and its
    /// channel appears.  See `resolve_players`.
    pub players: Option<PlayersCfg>,
    /// `overdeck render` only: a WAV played as the device's input (its
    /// channels are the input channels `input = [a, b]` picks from), so a
    /// test can feed a deck timecode without an interface.
    pub render_input: Option<String>,
    /// The input from the network instead of a sound card: RTP L24
    /// stereo streams at 48 kHz (AES67's format), one per address,
    /// "0.0.0.0:5004" or a multicast group "239.69.0.1:5004"; one address
    /// or a list.  Stream k is input channels 2k and 2k+1, so the first
    /// is `input = [0, 1]`, the second `input = [2, 3]`: real players'
    /// audio, each sent by its player (freedj-xdj's `aes67` command on an
    /// XDJ-1000MK2, each to its own port).
    ///
    /// `"auto"`: one stream per FOLLOW deck with no `input`, on port
    /// 5002 + 2 x its player number (player 1 on 5004, 2 on 5006, ...),
    /// the port freedj-xdj sends on when given none; each such deck reads
    /// its stream (`resolve_net_auto`).
    #[serde(default, deserialize_with = "one_or_many")]
    pub net_input: Vec<String>,
    /// The rate the network input's senders send at, converted to
    /// `sample_rate` (None: they send at it).
    #[serde(default)]
    pub net_rate: Option<u32>,
    /// How much of the network input to keep queued against its jitter, ms.
    #[serde(default = "net_latency")]
    pub net_latency_ms: f64,
    #[serde(rename = "step", default)]
    pub steps: Vec<Step>,
    /// A mixer plugin the decks feed (none: each deck goes to its own `out`).
    pub mixer: Option<MixerCfg>,
    /// The host's clock (tempo, Ableton Link): every plugin's transport.
    #[serde(default)]
    pub clock: crate::clock::ClockCfg,
    /// MIDI controllers and what their controls move.
    #[serde(default)]
    pub midi: Vec<crate::control::MidiCfg>,
    /// OSC in (and out).
    #[serde(default)]
    pub osc: Option<crate::control::OscCfg>,
    /// Scripted moves of any plugin's parameter (the mixer's, mostly).
    #[serde(rename = "automate", default)]
    pub automation: Vec<Automate>,
}

/// `[players]`: the Link players that may come and go.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PlayersCfg {
    /// Their player numbers (1–6).  Each FOLLOW deck takes a Link number of
    /// its own too, and Link has six, so at most three.
    #[serde(default = "first_two_players")]
    pub numbers: Vec<u8>,
    /// The deck plugin each one gets (freedj's OpenDeck: FOLLOW).
    pub plugin: String,
    pub id: Option<String>,
}

fn first_two_players() -> Vec<u8> { vec![1, 2] }

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct MixerCfg {
    pub plugin: String,
    pub id: Option<String>,
    /// The deck feeding each of the mixer's input ports, in port order.
    #[serde(default = "first_two")]
    pub inputs: Vec<usize>,
    #[serde(default = "default_out")]
    pub out: [usize; 2],
    /// The device channels for the mixer's Phones output (its second port),
    /// if it has one: headphone cue.
    #[serde(default)]
    pub phones: Option<[usize; 2]>,
}

fn first_two() -> Vec<usize> { vec![0, 1] }

/// A parameter set (`at`) or ramped (`at` .. `to`, from `from` or wherever
/// it was) to `value`, in the parameter's own units (dB, %, 0..1).
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Automate {
    pub at: f64,
    pub to: Option<f64>,
    /// "mixer", a deck's index ("0", "1", …), or a deck's effect ("0.fx0").
    pub target: String,
    pub param: String,
    pub from: Option<f64>,
    pub value: f64,
}

fn default_rate() -> u32 { 48_000 }
fn default_block() -> u32 { 256 }

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct DeckCfg {
    pub plugin: String,
    /// The plugin's CLAP id, if the bundle has more than one.
    pub id: Option<String>,
    pub track: Option<String>,
    /// Mirror Link player N instead of playing (freedj's FOLLOW): the deck
    /// loads whatever that player loads and shows its playhead; `track` is
    /// ignored.  The real player's audio comes in on a cable.
    pub follow: Option<u8>,
    /// Device channels for left and right.  Default: [0, 1] with no mixer;
    /// with a mixer, none (the deck only feeds the mixer).
    pub out: Option<[usize; 2]>,
    #[serde(default = "one")]
    pub gain: f32,
    /// Device input channels (0-based, left and right) for the deck's audio
    /// input port: a DVS deck's timecode (a CDJ-1000 with a control CD, a
    /// turntable), or a real player's line out.  `input = [2, 3]` is inputs
    /// 3/4.  Decks without one get silence on their input ports.
    pub input: Option<[usize; 2]>,
    /// Effect plugins after the deck, in order, before it reaches the
    /// mixer (its channel's inserts): `fx = ["~/.clap/Delay.clap"]`, or
    /// `fx = [{ plugin = "…", id = "…", set = { Mix = 30 } }]` to pick a
    /// plugin in a bundle and start some parameters (in their own units).
    #[serde(default)]
    pub fx: Vec<FxCfg>,
    /// Made by `[players]`: shown only while its player is on Link.
    #[serde(skip)]
    pub hotplug: bool,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(untagged)]
pub enum FxCfg {
    Path(String),
    Full {
        plugin: String,
        id: Option<String>,
        #[serde(default)]
        set: std::collections::BTreeMap<String, f64>,
    },
}

impl FxCfg {
    pub fn plugin(&self) -> &str { match self { FxCfg::Path(p) | FxCfg::Full { plugin: p, .. } => p } }
    pub fn id(&self) -> Option<&str> { match self { FxCfg::Path(_) => None, FxCfg::Full { id, .. } => id.as_deref() } }
    pub fn set(&self) -> Vec<(String, f64)> {
        match self { FxCfg::Path(_) => Vec::new(), FxCfg::Full { set, .. } => set.iter().map(|(k, v)| (k.clone(), *v)).collect() }
    }
}

/// What an `[[automate]]` moves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target { Mixer, Deck(usize), Fx(usize, usize) }

impl Target {
    /// "mixer", a deck's index ("0"), or one of its effects ("0.fx1").
    pub fn parse(t: &str) -> Option<Target> {
        if t == "mixer" { return Some(Target::Mixer); }
        match t.split_once(".fx") {
            Some((d, k)) => Some(Target::Fx(d.parse().ok()?, k.parse().ok()?)),
            None => Some(Target::Deck(t.parse().ok()?)),
        }
    }
}

fn default_out() -> [usize; 2] { [0, 1] }
fn net_latency() -> f64 { 60.0 }

/// A string or a list of them.
fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany { One(String), Many(Vec<String>) }
    Ok(match OneOrMany::deserialize(d)? { OneOrMany::One(s) => vec![s], OneOrMany::Many(v) => v })
}

fn one() -> f32 { 1.0 }

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub at: f64,
    pub deck: u8,
    pub play: Option<bool>,
    pub cue: Option<bool>,
    pub touch: Option<bool>,
    pub jog: Option<i32>,
    pub pitch: Option<f32>,
}

impl Step {
    pub fn input(&self) -> Result<(Duration, Input)> {
        let c = match (self.play, self.cue, self.touch, self.jog, self.pitch) {
            (Some(b), None, None, None, None) => Control::Play(b),
            (None, Some(b), None, None, None) => Control::Cue(b),
            (None, None, Some(b), None, None) => Control::JogTouch(b),
            (None, None, None, Some(t), None) => Control::Jog(t),
            (None, None, None, None, Some(p)) => Control::Pitch(p),
            _ => bail!("a step at {} s needs exactly one of play / cue / touch / jog / pitch", self.at),
        };
        Ok((Duration::from_secs_f64(self.at), Input { deck: self.deck, control: c }))
    }
}

pub fn expand(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None => PathBuf::from(p),
    }
}

/// The port a player's stream comes on with `net_input = "auto"`: what
/// freedj-xdj sends on when given no port.
pub fn player_port(player: u8) -> u16 { 5002 + 2 * player as u16 }

impl Config {
    /// `[players]`: a FOLLOW deck for each number, after any `[[deck]]`s,
    /// marked to come and go with its player; each on the mixer (after the
    /// inputs given, inputs naming no deck dropped); and their audio from
    /// the network by player number (`net_input = "auto"`) unless
    /// `net_input` says otherwise.
    /// Whether the clock follows the Pro DJ Link players' beats: `[clock]
    /// follow = "prodj"`, or with `[players]` unless it says "none" (or the
    /// clock is on Ableton Link).
    pub fn follows_prodj(&self) -> bool {
        match self.clock.follow.as_deref() {
            Some(f) => f == "prodj",
            None => self.players.is_some() && !self.clock.link,
        }
    }

    pub fn resolve_players(&mut self) -> Result<()> {
        let Some(p) = self.players.clone() else { return Ok(()) };
        if p.numbers.is_empty() { bail!("[players] numbers is empty"); }
        if let Some(n) = p.numbers.iter().find(|n| !(1..=6).contains(*n)) { bail!("[players] player {n}: Link players are 1 to 6"); }
        if let Some(n) = p.numbers.iter().enumerate().find_map(|(i, n)| p.numbers[..i].contains(n).then_some(n)) { bail!("[players] player {n} is listed twice"); }
        for &n in &p.numbers {
            if self.decks.iter().any(|d| d.follow == Some(n)) { bail!("[players] player {n} already has a [[deck]] following it"); }
            self.decks.push(DeckCfg {
                plugin: p.plugin.clone(), id: p.id.clone(), track: None, follow: Some(n), out: None, gain: 1.0,
                input: None, fx: Vec::new(), hotplug: true,
            });
        }
        if let Some(m) = &mut self.mixer {
            let n = self.decks.len();
            m.inputs.retain(|&d| d < n);
            for d in 0..n {
                if self.decks[d].hotplug && !m.inputs.contains(&d) { m.inputs.push(d); }
            }
        }
        if self.net_input.is_empty() { self.net_input = vec!["auto".into()]; }
        Ok(())
    }

    /// `net_input = "auto"`: a stream for each FOLLOW deck without an
    /// `input`, on its player's port, and the deck reading it.
    pub fn resolve_net_auto(&mut self) -> Result<()> {
        if self.net_input.iter().all(|a| a != "auto") { return Ok(()); }
        if self.net_input.len() != 1 { bail!("net_input = \"auto\" goes alone, not in a list"); }
        self.net_input.clear();
        for d in &mut self.decks {
            let Some(p) = d.follow.filter(|&p| p > 0) else { continue };
            if d.input.is_some() { continue; }
            let k = self.net_input.len();
            self.net_input.push(format!("0.0.0.0:{}", player_port(p)));
            d.input = Some([2 * k, 2 * k + 1]);
        }
        if self.net_input.is_empty() { bail!("net_input = \"auto\", but no deck has `follow` (and no `input`)"); }
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let mut c: Config = toml::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        c.resolve_players()?;
        c.resolve_net_auto()?;
        if let Some(f) = c.clock.follow.as_deref().filter(|f| !matches!(*f, "prodj" | "none")) {
            bail!("[clock] follow = {f:?}: \"prodj\" (the Pro DJ Link players' beats) or \"none\"");
        }
        if c.decks.is_empty() { bail!("{}: no [[deck]]", path.display()); }
        if let Some(m) = &c.mixer {
            if m.inputs.iter().any(|&d| d >= c.decks.len()) { bail!("[mixer] inputs name a deck that isn't there"); }
            if m.inputs.len() > clap_host::MAX_INPUTS { bail!("[mixer] takes at most {} inputs", clap_host::MAX_INPUTS); }
        }
        for a in &c.automation {
            match Target::parse(&a.target) {
                Some(Target::Mixer) if c.mixer.is_none() => bail!("an [[automate]] targets the mixer, but there's no [mixer]"),
                Some(Target::Mixer) => {}
                Some(Target::Deck(d)) if d < c.decks.len() => {}
                Some(Target::Fx(d, k)) if d < c.decks.len() && k < c.decks[d].fx.len() => {}
                _ => bail!("[[automate]] target {:?}: \"mixer\", a deck's index (\"0\"), or one of its fx (\"0.fx0\")", a.target),
            }
        }
        for s in &c.steps {
            s.input()?;
            if s.deck as usize >= c.decks.len() { bail!("a step names deck {}, but there are {}", s.deck, c.decks.len()); }
        }
        Ok(c)
    }

    /// A deck's route to the device, if it has one.
    pub fn deck_out(&self, d: &DeckCfg) -> Option<[usize; 2]> {
        d.out.or(if self.mixer.is_none() { Some([0, 1]) } else { None })
    }

    /// Input channels the decks read (0: no input stream).
    pub fn input_channels(&self) -> usize {
        self.decks.iter().filter_map(|d| d.input).flatten().max().map_or(0, |m| m + 1)
    }

    /// Device channels the decks and mixer need.
    pub fn channels(&self) -> usize {
        self.decks.iter().filter_map(|d| self.deck_out(d)).chain(self.mixer.iter().flat_map(|m| std::iter::once(m.out).chain(m.phones)))
            .flatten().max().map_or(2, |m| (m + 1).max(2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_input_is_one_address_or_a_list() {
        let one: Config = toml::from_str(r#"net_input = "0.0.0.0:5004""#).unwrap();
        assert_eq!(one.net_input, ["0.0.0.0:5004"]);
        let two: Config = toml::from_str(r#"net_input = ["0.0.0.0:5004", "0.0.0.0:5006"]"#).unwrap();
        assert_eq!(two.net_input, ["0.0.0.0:5004", "0.0.0.0:5006"]);
        let none: Config = toml::from_str("").unwrap();
        assert!(none.net_input.is_empty());
    }

    /// The hot-plug demo: two players' decks, hidden until they come, on the mixer.
    #[test]
    fn handheld_players_demo_parses() {
        let mut c: Config = toml::from_str(include_str!("../../../demos/handheld-players.toml")).unwrap();
        c.resolve_players().unwrap();
        c.resolve_net_auto().unwrap();
        assert!(c.decks.iter().all(|d| d.hotplug));
        assert_eq!(c.net_input, ["0.0.0.0:5004", "0.0.0.0:5006"]);
        assert_eq!(c.mixer.unwrap().inputs, [0, 1]);
    }

    /// The two-XDJ handheld demo: each player's stream, by its number, on its own inputs.
    #[test]
    fn handheld_xdj_demo_parses() {
        let mut c: Config = toml::from_str(include_str!("../../../demos/handheld-xdj.toml")).unwrap();
        c.resolve_net_auto().unwrap();
        assert_eq!(c.net_input, ["0.0.0.0:5004", "0.0.0.0:5006"]);
        assert_eq!(c.decks.iter().map(|d| d.input).collect::<Vec<_>>(), [Some([0, 1]), Some([2, 3])]);
        assert_eq!(c.input_channels(), 4);
    }

    /// The desktop XDJ demo: player 2's stream on 5006, into deck B.
    #[test]
    fn xdj_network_demo_parses() {
        let mut c: Config = toml::from_str(include_str!("../../../demos/xdj-network.toml")).unwrap();
        c.resolve_net_auto().unwrap();
        assert_eq!(c.net_input, ["0.0.0.0:5006"]);
        assert_eq!(c.decks[1].input, Some([0, 1]));
        assert_eq!(c.sample_rate, 44100);
    }

    /// `[players]`: a hidden FOLLOW deck per number, on the mixer, its
    /// stream by player number.
    #[test]
    fn players_become_follow_decks_on_the_mixer_with_their_streams() {
        let mut c: Config = toml::from_str(r#"
            [players]
            numbers = [1, 2]
            plugin = "OpenDeck.clap"
            [mixer]
            plugin = "m"
        "#).unwrap();
        c.resolve_players().unwrap();
        c.resolve_net_auto().unwrap();
        assert_eq!(c.decks.iter().map(|d| (d.follow, d.hotplug)).collect::<Vec<_>>(), [(Some(1), true), (Some(2), true)]);
        assert_eq!(c.mixer.as_ref().unwrap().inputs, [0, 1]);
        assert_eq!(c.net_input, ["0.0.0.0:5004", "0.0.0.0:5006"]);
        assert_eq!(c.decks.iter().map(|d| d.input).collect::<Vec<_>>(), [Some([0, 1]), Some([2, 3])]);
        // One player: the default inputs [0, 1] shrink to the deck there is.
        let mut one: Config = toml::from_str("[players]\nnumbers = [2]\nplugin = \"x\"\n[mixer]\nplugin = \"m\"").unwrap();
        one.resolve_players().unwrap();
        assert_eq!(one.mixer.unwrap().inputs, [0]);
        for bad in ["numbers = [7]", "numbers = [1, 2, 1]", "numbers = []"] {
            let mut c: Config = toml::from_str(&format!("[players]\n{bad}\nplugin = \"x\"")).unwrap();
            assert!(c.resolve_players().is_err(), "{bad}");
        }
    }

    #[test]
    fn the_clock_follows_the_players_beats_with_players_unless_told_not_to() {
        let parse = |t: &str| toml::from_str::<Config>(t).unwrap();
        assert!(parse("[players]\nplugin = \"x\"").follows_prodj(), "on with [players]");
        assert!(!parse("[players]\nplugin = \"x\"\n[clock]\nfollow = \"none\"").follows_prodj());
        assert!(!parse("[players]\nplugin = \"x\"\n[clock]\nlink = true").follows_prodj(), "Ableton Link's tempo instead");
        assert!(!parse("[[deck]]\nplugin = \"x\"").follows_prodj(), "off without");
        assert!(parse("[[deck]]\nplugin = \"x\"\n[clock]\nfollow = \"prodj\"").follows_prodj());
    }

    /// "auto": a port by player number, inputs in deck order; decks that
    /// play a track, or have their own `input`, are left alone.
    #[test]
    fn net_input_auto_follows_player_numbers() {
        let mut c: Config = toml::from_str(r#"
            net_input = "auto"
            [[deck]]
            plugin = "x"
            follow = 3
            [[deck]]
            plugin = "x"
            track = "t.mp3"
            [[deck]]
            plugin = "x"
            follow = 1
        "#).unwrap();
        c.resolve_net_auto().unwrap();
        assert_eq!(c.net_input, ["0.0.0.0:5008", "0.0.0.0:5004"]);
        assert_eq!(c.decks.iter().map(|d| d.input).collect::<Vec<_>>(), [Some([0, 1]), None, Some([2, 3])]);
        let mut none: Config = toml::from_str("net_input = \"auto\"\n[[deck]]\nplugin = \"x\"").unwrap();
        assert!(none.resolve_net_auto().is_err());
    }
}

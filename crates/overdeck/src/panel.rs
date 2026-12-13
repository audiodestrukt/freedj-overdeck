//! The panel link: a local socket a panel (`overdeck-panel`) connects to.
//! The host sends what there is to show; the panel sends moves back.  One
//! JSON object a line, both ways:
//!
//! host → panel
//!   `{"kind":"params","params":[{"id":1,"name":"A Low","value":0.81,"text":"+0.0","default":0.81,"min":0,"max":1}]}`  the mixer's, on connect
//!                                                                    (a choice, like "A Assign", is 0..its last index)
//!   `{"kind":"values","values":[[1,0.81,"+0.0"], …]}`                                           ~30 times a second
//!   `{"kind":"meters","chans":[peak,…],"master":[l,r],"phones":[l,r]}`
//!                                                                    peaks since the last, ~30 times a second
//!   `{"kind":"decks","decks":[{"title":"…","playing":true,"pitch":"+2.40","elapsed":61.2,"cols":[[l,m,h],…],"present":true}]}`
//!                                                                    ~30 times a second; `cols` = waveform columns since the last;
//!                                                                    `present` false: a `[players]` deck whose player isn't on Link (hide it)
//!   `{"kind":"library","tracks":[{"path":"…","title":"…"}]}`          on connect
//!   `{"kind":"clock","bpm":126.0,"beat":37.2,"bar":4,"playing":true,"peers":1}`
//!                                                                    ~30 times a second; `peers` null off Ableton Link
//! panel → host
//!   `{"set":{"id":1,"value":0.5}}`               a mixer parameter (CLAP value)
//!   `{"deck":{"deck":0,"play":true}}`            a deck control: play / cue / touch (bool), pitch (%), jog (ticks)
//!   `{"load":{"deck":0,"path":"/music/a.mp3"}}`  load a track onto a deck
//!   `{"tempo":127.0}`                            the clock's tempo (on Link, the session's)
//!   `{"learn":1}` / `{"unlearn":true}`          MIDI learn: the next control moved drives mixer parameter 1 / stop listening
//!
//! A panel is a control surface like any other; it doesn't have to be on
//! this machine's screen (the socket could as well be TCP, for a tablet).

use crate::engine::Bands;
use clap_host::Instance;
use odp::Control;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
// The panel's socket: a Unix socket in the user's runtime dir; on Windows,
// TCP on localhost (std has no Unix sockets there), its address passed as
// the "path".
#[cfg(unix)]
use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};
#[cfg(windows)]
use std::net::{TcpListener as Listener, TcpStream as Stream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// What the screen shows of a deck.
#[derive(Serialize, Clone, Default)]
pub struct DeckView {
    pub title: String,
    /// The plugin's name.
    pub plugin: String,
    /// Up to eight of its parameters as (name, value text): what a deck
    /// with no screen of its own shows on its card.
    pub params: Vec<(String, String)>,
    pub playing: bool,
    pub pitch: String,
    /// Seconds into the track, as the host reckons it (play time × pitch);
    /// the deck's own clock comes with the ODP extension.
    pub elapsed: f64,
    /// Waveform columns not yet sent.
    pub cols: Vec<Bands>,
    /// On the screen: false for a `[players]` deck whose player isn't on
    /// Link (its channel and deck are hidden until it comes).
    pub present: bool,
}

#[derive(Serialize)]
struct ParamInfo<'a> { id: u32, name: &'a str, value: f64, text: String, default: f64, min: f64, max: f64 }

#[derive(Deserialize)]
struct Set { id: u32, value: f64 }

#[derive(Deserialize)]
struct DeckMsg { deck: u8, play: Option<bool>, cue: Option<bool>, touch: Option<bool>, pitch: Option<f32>, jog: Option<i32> }

#[derive(Deserialize)]
struct Load { deck: u8, path: String }

#[derive(Deserialize)]
struct FromPanel { set: Option<Set>, deck: Option<DeckMsg>, load: Option<Load>, tempo: Option<f64>, learn: Option<u32>, unlearn: Option<bool> }

/// What a panel asked for.
pub enum Cmd {
    Set(u32, f64),
    Deck(u8, Control),
    Load(u8, PathBuf),
    Tempo(f64),
    /// MIDI learn: the next control moved drives this mixer parameter
    /// (None: stop listening).
    Learn(Option<u32>),
}

pub struct Panel {
    listener: Listener,
    pub path: PathBuf,
    client: Option<(Stream, BufReader<Stream>)>,
    last_sent: Instant,
    /// A panel came and went (its window closed).
    pub ended: bool,
}

impl Panel {
    pub fn listen() -> std::io::Result<Panel> {
        #[cfg(unix)]
        let (listener, path) = {
            let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
            let path = dir.join(format!("overdeck-{}.sock", std::process::id()));
            let _ = std::fs::remove_file(&path);
            (Listener::bind(&path)?, path)
        };
        #[cfg(windows)]
        let (listener, path) = {
            let l = Listener::bind("127.0.0.1:0")?;
            let a = l.local_addr()?.to_string();
            (l, PathBuf::from(a))
        };
        listener.set_nonblocking(true)?;
        Ok(Panel { listener, path, client: None, last_sent: Instant::now(), ended: false })
    }

    /// Tell the panel something (a message of its own kind).
    pub fn notify(&mut self, v: &serde_json::Value) { self.send(v) }

    fn send(&mut self, v: &serde_json::Value) {
        let Some((w, _)) = &mut self.client else { return };
        let mut line = v.to_string();
        line.push('\n');
        if w.write_all(line.as_bytes()).is_err() {
            log::info!("panel: disconnected");
            self.client = None;
        }
    }

    /// Accept a panel, take its commands, and send it what's due.  Main thread.
    pub fn poll(&mut self, mixer: Option<&Instance>, clock: Option<&crate::clock::Shared>, levels: Option<&crate::levels::Levels>, decks: &mut [DeckView], library: &[(String, String)], cmds: &mut Vec<Cmd>) {
        if self.client.is_none() {
            if let Ok((s, _)) = self.listener.accept() {
                let _ = s.set_nonblocking(true);
                if let Ok(r) = s.try_clone() {
                    log::info!("panel: connected");
                    self.client = Some((s, BufReader::new(r)));
                    if let Some(m) = mixer {
                        let params: Vec<_> = m.params().iter().map(|p| {
                            let value = m.get_value(p.id).unwrap_or(p.default);
                            ParamInfo { id: p.id, name: &p.name, value, text: m.value_to_text(p.id, value).unwrap_or_default(), default: p.default, min: p.min, max: p.max }
                        }).collect();
                        self.send(&serde_json::json!({ "kind": "params", "params": params }));
                    }
                    let tracks: Vec<_> = library.iter().map(|(p, t)| serde_json::json!({ "path": p, "title": t })).collect();
                    self.send(&serde_json::json!({ "kind": "library", "tracks": tracks }));
                }
            }
        }
        let mut gone = false;
        if let Some((_, r)) = &mut self.client {
            let mut line = String::new();
            loop {
                line.clear();
                match r.read_line(&mut line) {
                    Ok(0) => { gone = true; break }
                    Ok(_) => if let Ok(m) = serde_json::from_str::<FromPanel>(&line) {
                        if let Some(s) = m.set { cmds.push(Cmd::Set(s.id, s.value)); }
                        if let Some(l) = m.load { cmds.push(Cmd::Load(l.deck, PathBuf::from(l.path))); }
                        if let Some(t) = m.tempo { cmds.push(Cmd::Tempo(t)); }
                        if let Some(id) = m.learn { cmds.push(Cmd::Learn(Some(id))); }
                        if m.unlearn == Some(true) { cmds.push(Cmd::Learn(None)); }
                        if let Some(d) = m.deck {
                            let c = match (d.play, d.cue, d.touch, d.pitch, d.jog) {
                                (Some(b), ..) => Some(Control::Play(b)),
                                (_, Some(b), ..) => Some(Control::Cue(b)),
                                (_, _, Some(b), ..) => Some(Control::JogTouch(b)),
                                (_, _, _, Some(p), _) => Some(Control::Pitch(p)),
                                (_, _, _, _, Some(t)) => Some(Control::Jog(t)),
                                _ => None,
                            };
                            if let Some(c) = c { cmds.push(Cmd::Deck(d.deck, c)); }
                        }
                    },
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => { gone = true; break }
                }
            }
        }
        if gone { log::info!("panel: disconnected"); self.client = None; self.ended = true; }
        if self.client.is_none() {
            for d in decks.iter_mut() { d.cols.clear(); }   // nobody to show them to
            return;
        }
        if self.last_sent.elapsed() >= Duration::from_millis(33) {
            self.last_sent = Instant::now();
            if let Some(m) = mixer {
                let values: Vec<_> = m.params().iter().filter_map(|p| {
                    let v = m.get_value(p.id)?;
                    Some(serde_json::json!([p.id, v, m.value_to_text(p.id, v).unwrap_or_default()]))
                }).collect();
                self.send(&serde_json::json!({ "kind": "values", "values": values }));
            }
            self.send(&serde_json::json!({ "kind": "decks", "decks": &*decks }));
            if let Some(l) = levels {
                let mut r = serde_json::to_value(l.take()).unwrap_or_default();
                r["kind"] = "meters".into();
                self.send(&r);
            }
            if let Some(c) = clock {
                self.send(&serde_json::json!({ "kind": "clock", "bpm": c.bpm(), "beat": c.beat(), "bar": c.beats_per_bar(), "playing": c.playing(), "peers": c.peers() }));
            }
            for d in decks.iter_mut() { d.cols.clear(); }
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) { let _ = std::fs::remove_file(&self.path); }
}

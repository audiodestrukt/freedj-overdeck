//! Asking the players for their audio: with `net_input = "auto"`, Overdeck
//! tells each FOLLOW deck's player to send its stream here, so nobody has to
//! point a player at the mixer by hand (freedj-xdj's `aes67 <ip>`).
//!
//! A player sends its stream to one place.  Every two seconds, to each such
//! player's address (learned from its keep-alives, and kept through the
//! gaps in them that Wi-Fi makes), a small UDP packet on port 5002,
//! unicast, which Wi-Fi retries.  Before any keep-alive has come, the
//! request is broadcast instead: a network that loses the players'
//! broadcasts on their way here (a mesh node, an access point that drops
//! them) can still carry ours to them, as it carries our keep-alives, and
//! a player answers whoever asked, so its stream comes back by unicast.
//! Every player hears a broadcast request; only the one it names acts:
//!
//! ```text
//!    0  "ODAS"                       magic (Overdeck audio stream)
//!    4  1                            version
//!    5  kind: 2 = take it, 1 = keep it, 0 = stop
//!    6  port (u16, big-endian)       where to send; 0 = by the player's number (5002 + 2 x n)
//!    8  lease (u16, big-endian, s)   how long this request holds
//!   10  player number                the player asked (others ignore it)
//!   11  0
//! ```
//!
//! "Me" is the address the request came from.  The player keeps one
//! destination and its lease:
//!
//! - take (2): it is yours now, whoever had it.  Overdeck says take for
//!   its first few requests after it starts, so the mixer started last
//!   gets the stream (the handheld picked up takes it from the R36).
//! - keep (1): renews the lease of the one who has it; from anyone else,
//!   it takes the stream only if nobody has it (its lease ran out, or its
//!   holder said stop).  So a mixer that lost the stream asks on and gets
//!   it back when the other one quits, without the two pulling it back and
//!   forth.
//! - stop (0): from the one who has it, the stream stops.
//!
//! A lease that runs out stops the stream: a mixer gone (quit, crashed,
//! unplugged) costs the player nothing after it.  `aes67 <ip>` by hand
//! sets the destination as a take with no lease.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The players listen for requests here (5002 + 2 x 0: below every stream's port).
pub const PORT: u16 = 5002;
const MAGIC: &[u8; 4] = b"ODAS";
const EVERY: Duration = Duration::from_secs(2);
/// Three requests' worth: one lost (or two) doesn't stop the stream.
const LEASE_S: u16 = 6;
/// A player's address is asked for this long after its last keep-alive
/// (Wi-Fi loses those for many seconds at a time; the requests themselves
/// go through).
const ADDRESS_HOLD: Duration = Duration::from_secs(60);

/// What a request asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Stop = 0, Keep = 1, Take = 2 }

/// Requests that say take after a start: three, so one lost doesn't leave the stream elsewhere.
const TAKES: u32 = 3;

/// A request packet, for `player`, to `port` (0: by its number).
pub fn packet(kind: Kind, player: u8, port: u16, lease_s: u16) -> [u8; 12] {
    let mut p = [0u8; 12];
    p[..4].copy_from_slice(MAGIC);
    p[4] = 1;
    p[5] = kind as u8;
    p[6..8].copy_from_slice(&port.to_be_bytes());
    p[8..10].copy_from_slice(&lease_s.to_be_bytes());
    p[10] = player;
    p
}

/// The players to ask, and the port each one's stream is wanted on.
pub struct Requests {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Requests {
    /// Ask each of `players` (number, port) for its stream until dropped.
    pub fn start(players: Vec<(u8, u16)>) -> Option<Requests> {
        if players.is_empty() { return None; }
        let addrs: Arc<Mutex<HashMap<u8, (Ipv4Addr, Instant)>>> = Arc::default();
        // The players' addresses, from their keep-alives (beside the decks' sockets on the port).
        match crate::presence::shared_socket(50000) {
            Ok(sock) => {
                let a2 = Arc::clone(&addrs);
                let _ = std::thread::Builder::new().name("overdeck-streamreq-ka".into()).spawn(move || {
                    let mut buf = [0u8; 512];
                    let mut local = HashMap::new();
                    loop {
                        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
                        let Some(p) = crate::presence::keepalive_player(&buf[..n]) else { continue };
                        let std::net::IpAddr::V4(ip) = from.ip() else { continue };
                        if crate::presence::is_local(ip, &mut local) { continue; }
                        if let Ok(mut m) = a2.lock() { m.insert(p, (ip, Instant::now())); }
                    }
                });
            }
            Err(e) => { log::warn!("stream requests: can't hear the players' keep-alives ({e}); not asking for their audio"); return None; }
        }
        let sock = match UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)) {
            Ok(s) => s,
            Err(e) => { log::warn!("stream requests: {e}"); return None; }
        };
        if let Err(e) = sock.set_broadcast(true) { log::warn!("stream requests: no broadcast ({e}): only players whose keep-alives come are asked"); }
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = Arc::clone(&stop);
        let thread = std::thread::Builder::new().name("overdeck-streamreq".into()).spawn(move || {
            // Where each player was last asked: its address, or the broadcast one.
            let mut asked: HashMap<u8, Ipv4Addr> = HashMap::new();
            let mut sent: HashMap<u8, u32> = HashMap::new();
            while !s2.load(Ordering::Relaxed) {
                let known: HashMap<u8, Ipv4Addr> = addrs.lock().map(|m| m.iter()
                    .filter(|(_, (_, at))| at.elapsed() < ADDRESS_HOLD).map(|(&p, &(ip, _))| (p, ip)).collect()).unwrap_or_default();
                for &(p, port) in &players {
                    let ip = known.get(&p).copied().unwrap_or(Ipv4Addr::BROADCAST);
                    if asked.insert(p, ip) != Some(ip) {
                        if ip.is_broadcast() { log::info!("stream requests: no keep-alive from player {p} yet: asking it for its audio on port {port} by broadcast"); }
                        else { log::info!("stream requests: asking player {p} ({ip}) for its audio on port {port}"); }
                    }
                    let n = sent.entry(p).or_insert(0);
                    let kind = if *n < TAKES { Kind::Take } else { Kind::Keep };
                    *n += 1;
                    let _ = sock.send_to(&packet(kind, p, port, LEASE_S), SocketAddrV4::new(ip, PORT));
                }
                // Sleep in small steps, so a stop is quick.
                let t = Instant::now();
                while t.elapsed() < EVERY && !s2.load(Ordering::Relaxed) { std::thread::sleep(Duration::from_millis(50)); }
            }
            for (&p, &ip) in &asked {
                let port = players.iter().find(|(n, _)| *n == p).map_or(0, |(_, port)| *port);
                let _ = sock.send_to(&packet(Kind::Stop, p, port, 0), SocketAddrV4::new(ip, PORT));
            }
            if !asked.is_empty() { log::info!("stream requests: told the players to stop"); }
        }).ok()?;
        Some(Requests { stop, thread: Some(thread) })
    }
}

impl Drop for Requests {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_names_the_player_its_port_and_its_lease() {
        let p = packet(Kind::Take, 2, 5006, 6);
        assert_eq!(&p[..4], b"ODAS");
        assert_eq!((p[4], p[5]), (1, 2));
        assert_eq!(packet(Kind::Keep, 2, 5006, 6)[5], 1);
        assert_eq!(u16::from_be_bytes([p[6], p[7]]), 5006);
        assert_eq!(u16::from_be_bytes([p[8], p[9]]), 6);
        assert_eq!(p[10], 2);
        assert_eq!(packet(Kind::Stop, 2, 5006, 0)[5], 0, "stop");
    }
}

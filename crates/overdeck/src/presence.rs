//! Which Pro DJ Link players are on the network: for `[players]`, the
//! decks that come and go with them.
//!
//! Every player broadcasts a keep-alive on UDP 50000 about every 1.5 s
//! (type 0x06: its name, its number at 0x24, its address).  A player heard
//! in the last few seconds is present; one that has gone quiet (unplugged,
//! switched off) is gone.  Our own decks announce too (a FOLLOW deck takes
//! a Link number of its own to ask the player's database), so keep-alives
//! from this machine's addresses don't count.
//!
//! The decks bind 50000 too.  A broadcast reaches every socket on the port
//! when all of them set SO_REUSEPORT (as freedj's do), so this listens
//! beside them without taking anything from them.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PORT: u16 = 50000;
const MAGIC: &[u8; 10] = b"Qspt1WmJOL";
/// Gone after this long without a keep-alive (players send one every ~1.5 s).
const GONE_AFTER: Duration = Duration::from_secs(5);

/// Players heard, by number (1–6), and when.
#[derive(Clone, Default)]
pub struct Presence {
    seen: Arc<Mutex<HashMap<u8, Instant>>>,
    /// Listening: false when the port couldn't be had (then every player counts as present).
    listening: bool,
}

/// A keep-alive's player number, if `d` is one from a player (1–6).
pub fn keepalive_player(d: &[u8]) -> Option<u8> {
    if d.len() < 0x36 || &d[..10] != MAGIC || d[0x0a] != 0x06 { return None; }
    let n = d[0x24];
    (1..=6).contains(&n).then_some(n)
}

/// Whether `ip` is one of this machine's addresses: binding to it works only if so.
pub(crate) fn is_local(ip: Ipv4Addr, cache: &mut HashMap<Ipv4Addr, bool>) -> bool {
    *cache.entry(ip).or_insert_with(|| ip.is_loopback() || UdpSocket::bind(SocketAddrV4::new(ip, 0)).is_ok())
}

/// A UDP socket on `port` that shares it (SO_REUSEADDR + SO_REUSEPORT), so
/// the decks' own sockets on it keep working.
pub(crate) fn shared_socket(port: u16) -> std::io::Result<UdpSocket> {
    #[cfg(unix)]
    unsafe {
        use std::os::fd::FromRawFd;
        // SOCK_CLOEXEC isn't on macOS: close-on-exec set after, everywhere.
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
        if fd < 0 { return Err(std::io::Error::last_os_error()); }
        let sock = UdpSocket::from_raw_fd(fd);
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        let one: libc::c_int = 1;
        for opt in [libc::SO_REUSEADDR, libc::SO_REUSEPORT, libc::SO_BROADCAST] {
            if libc::setsockopt(fd, libc::SOL_SOCKET, opt, &one as *const _ as *const libc::c_void, std::mem::size_of::<libc::c_int>() as u32) != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        // Zeroed, then filled: the BSDs (macOS) have a sin_len field Linux hasn't.
        let mut addr: libc::sockaddr_in = std::mem::zeroed();
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
        { addr.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8; }
        addr.sin_family = libc::AF_INET as libc::sa_family_t;
        addr.sin_port = port.to_be();
        if libc::bind(fd, &addr as *const _ as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_in>() as u32) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(sock)
    }
    #[cfg(not(unix))]
    { UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)) }
}

impl Presence {
    /// Start listening for keep-alives.  If the port can't be had, every
    /// player counts as present (the decks show as they would without
    /// `[players]`).
    pub fn start() -> Presence {
        let seen: Arc<Mutex<HashMap<u8, Instant>>> = Arc::default();
        let sock = match shared_socket(PORT) {
            Ok(s) => s,
            Err(e) => {
                log::warn!("presence: can't listen on UDP {PORT} ({e}); every player counts as present");
                return Presence { seen, listening: false };
            }
        };
        let s2 = Arc::clone(&seen);
        let spawned = std::thread::Builder::new().name("overdeck-presence".into()).spawn(move || {
            let mut buf = [0u8; 512];
            let mut local = HashMap::new();
            loop {
                let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
                let Some(p) = keepalive_player(&buf[..n]) else { continue };
                if let IpAddr::V4(ip) = from.ip() { if is_local(ip, &mut local) { continue; } }
                let fresh = s2.lock().map(|mut m| m.insert(p, Instant::now()).is_none_or(|t| t.elapsed() >= GONE_AFTER)).unwrap_or(false);
                if fresh { log::info!("presence: player {p} is on the network ({})", from.ip()); }
            }
        });
        if let Err(e) = spawned { log::warn!("presence: {e}; every player counts as present"); return Presence { seen, listening: false }; }
        log::info!("presence: listening for Link players on UDP {PORT}");
        Presence { seen, listening: true }
    }

    /// Whether player `n` is on the network now.
    pub fn present(&self, n: u8) -> bool {
        !self.listening || self.seen.lock().ok().and_then(|m| m.get(&n).copied()).is_some_and(|t| t.elapsed() < GONE_AFTER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keepalive(player: u8) -> Vec<u8> {
        let mut p = vec![0u8; 0x36];
        p[..10].copy_from_slice(MAGIC);
        p[0x0a] = 0x06;
        p[0x0c..0x17].copy_from_slice(b"XDJ-1000MK2");
        p[0x24] = player;
        p
    }

    #[test]
    fn a_players_keepalive_names_its_number_and_nothing_else_does() {
        assert_eq!(keepalive_player(&keepalive(2)), Some(2));
        assert_eq!(keepalive_player(&keepalive(0x11)), None, "rekordbox (17) and mixers (33) are not players");
        let mut status = keepalive(2);
        status[0x0a] = 0x0a;
        assert_eq!(keepalive_player(&status), None, "a status packet is not a keep-alive");
        assert_eq!(keepalive_player(&keepalive(2)[..0x20]), None, "short");
    }

    #[test]
    fn a_player_heard_lately_is_present_and_one_gone_quiet_is_not() {
        let p = Presence { seen: Arc::default(), listening: true };
        assert!(!p.present(2));
        p.seen.lock().unwrap().insert(2, Instant::now());
        assert!(p.present(2));
        p.seen.lock().unwrap().insert(2, Instant::now() - GONE_AFTER - Duration::from_millis(1));
        assert!(!p.present(2));
        assert!(Presence { seen: Arc::default(), listening: false }.present(5), "not listening: everyone counts");
    }

    // Windows has no SO_REUSEPORT: there the listener gives way (every player counts).
    #[cfg(unix)]
    #[test]
    fn the_listener_shares_the_port_with_a_deck_that_has_it() {
        // A deck's socket on the port first (as freedj binds it: reuse set), then ours.
        let deck = shared_socket(50999).expect("first");
        let ours = shared_socket(50999).expect("second, beside it");
        drop((deck, ours));
    }
}

//! Six-digit join codes, so a guest types `482 913` instead of a link.
//!
//! The host's relay keeps a code for each shared session and answers lookups for it: over HTTP
//! at `GET /join/<code>` on the relay's port, and over UDP on `DISCOVERY_PORT`, where a guest
//! broadcasts `writan-join 2 <code>`. Either answer is `{"session", "key", "id", "port",
//! "engine", "version"}`: the host's iroh endpoint and its UDP port, a key to ask to join with
//! (`p2p.rs`), and which engine it has, since only copies with the same edit together. The guest
//! dials that endpoint at the address the answer came from, over QUIC, and waits there for the
//! host to let them in, as over the internet. The answer holds no token, so finding a code doesn't
//! let anyone in, and nothing of the document crosses the network unencrypted.
//!
//! A code here starts with 0, and the directory's (`directory.rs`) never do, so a guest knows where
//! to look without asking both. That leaves a hundred thousand values, so wrong guesses are
//! limited to `MAX_MISSES_PER_IP` a minute per address, after which that address's lookups are
//! refused until the minute is up, without locking out legitimate guests on other addresses. A
//! guest's search reaches every Writan on the network several times, so the same code from the
//! same address counts once.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iroh::{EndpointAddr, EndpointId};
use serde::{Deserialize, Serialize};

use super::p2p::{self, Build, DirectoryEntry};

/// Where relays listen for broadcast lookups, and where a guest looks over TCP first.
pub const DISCOVERY_PORT: u16 = 47811;
/// The start of a UDP lookup. Writan 1.x before encryption asked `writan-join 1`, whose answer
/// held the relay's token.
const ASK: &str = "writan-join 2 ";
pub(crate) const WINDOW: Duration = Duration::from_secs(60);
pub(crate) const MAX_MISSES_PER_IP: usize = 20;
/// Cap on total retained miss records across all IPs so floods cannot grow memory unbounded.
#[cfg(test)]
pub(crate) const MAX_MISSES_TRACKED: usize = 4096;
/// Aggregate cap on wrong guesses over spoofable UDP broadcasts per minute (across all source IPs).
/// Legitimate guests always try TCP `GET /join/<code>` in parallel, so a spoofed UDP flood can
/// neither brute-force the 5-digit local code nor evict TCP per-IP counters.
pub(crate) const MAX_UDP_MISSES: usize = 60;
const MAX_ACTIVE_IPS: usize = 192;
const MAX_BLOCKED_IPS: usize = 256;

/// What a lookup answers.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Found {
    pub session: String,
    /// What a guest asks to join with (`p2p.rs`). It lets them ask, not in.
    pub key: String,
    /// The host's iroh endpoint, which only the host can answer for.
    pub id: EndpointId,
    /// The endpoint's UDP port.
    pub port: u16,
    /// The host's, as in `DirectoryEntry`.
    #[serde(flatten)]
    pub build: Build,
}

impl Found {
    /// The invite for `collab_connect_p2p`: the endpoint at `ip`, where the answer came from.
    pub fn invite(self, ip: Ipv4Addr) -> Result<String, String> {
        p2p::encode_invite(&DirectoryEntry {
            addr: EndpointAddr::new(self.id).with_ip_addr(SocketAddr::from((ip, self.port))),
            session: self.session,
            key: self.key,
            build: self.build,
        })
    }
}

#[derive(Default)]
pub struct Codes {
    /// Code to what a lookup answers.
    by_code: HashMap<String, Found>,
    /// Active (not yet blocked) per-IP wrong guesses in the current minute.
    per_ip: HashMap<IpAddr, Vec<(Instant, String)>>,
    /// Insertion order for `per_ip` so evicting the oldest unblocked IP is O(1).
    per_ip_order: VecDeque<IpAddr>,
    /// Addresses that hit `MAX_MISSES_PER_IP` in the current minute; never evicted by unblocked
    /// traffic so flooding from other addresses cannot reset an attacker's lockout.
    blocked: HashMap<IpAddr, Instant>,
    /// Aggregate wrong guesses received over spoofable UDP in the current minute.
    udp_misses: VecDeque<Instant>,
    /// Last global prune timestamp so expired entries are swept in O(1) amortized time.
    last_prune: Option<Instant>,
}

pub type SharedCodes = Arc<Mutex<Codes>>;

/// Whether `code` is six digits.
pub fn is_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `code` is one for the local network rather than the directory: it starts with 0.
pub fn is_local(code: &str) -> bool {
    is_code(code) && code.starts_with('0')
}

/// A 0 and five random digits.
pub(crate) fn random_code() -> Result<String, String> {
    let mut buf = [0u8; 4];
    getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
    // 2^32 isn't a multiple of 100,000, which leans toward low codes by 0.002%.
    Ok(format!("0{:05}", u32::from_le_bytes(buf) % 100_000))
}

impl Codes {
    /// A new code for a session, unlike any other here, answered with `found`.
    pub fn add(&mut self, found: Found) -> Result<String, String> {
        loop {
            let code = random_code()?;
            if !self.by_code.contains_key(&code) {
                self.by_code.insert(code.clone(), found);
                return Ok(code);
            }
        }
    }

    /// Another code for a session, never the one it had, which finds nobody any more.
    pub fn change(&mut self, found: Found) -> Result<String, String> {
        let session = found.session.clone();
        let code = self.add(found)?;
        self.by_code
            .retain(|c, f| f.session != session || *c == code);
        Ok(code)
    }

    pub fn remove_session(&mut self, session: &str) {
        self.by_code.retain(|_, f| f.session != session);
    }

    pub fn clear(&mut self) {
        self.by_code.clear();
    }

    fn prune_expired(&mut self, now: Instant) {
        while self
            .udp_misses
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= WINDOW)
        {
            self.udp_misses.pop_front();
        }
        let should_sweep = self
            .last_prune
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(1));
        if should_sweep {
            self.blocked
                .retain(|_, at| now.saturating_duration_since(*at) < WINDOW);
            self.per_ip.retain(|_, list| {
                list.retain(|(at, _)| now.saturating_duration_since(*at) < WINDOW);
                !list.is_empty()
            });
            self.per_ip_order.retain(|ip| self.per_ip.contains_key(ip));
            self.last_prune = Some(now);
        }
    }

    /// The session behind `code`, asked over TCP from `from`. `None` when there's none, or when
    /// too many wrong guesses came lately from `from`.
    pub fn lookup(&mut self, code: &str, from: IpAddr, now: Instant) -> Option<Found> {
        self.prune_expired(now);
        if let Some(&blocked_at) = self.blocked.get(&from) {
            if now.saturating_duration_since(blocked_at) < WINDOW {
                return None;
            }
            self.blocked.remove(&from);
        }
        if let Some(list) = self.per_ip.get_mut(&from) {
            list.retain(|(at, _)| now.saturating_duration_since(*at) < WINDOW);
            // Asking again for a code already missed isn't another guess.
            if list.iter().any(|(_, c)| c == code) {
                return None;
            }
            if list.len() >= MAX_MISSES_PER_IP {
                return None;
            }
        }
        let found = self.by_code.get(code).cloned();
        if found.is_none() {
            if !self.per_ip.contains_key(&from) {
                while self.per_ip.len() >= MAX_ACTIVE_IPS {
                    let Some(oldest) = self.per_ip_order.pop_front() else {
                        break;
                    };
                    self.per_ip.remove(&oldest);
                }
                self.per_ip_order.push_back(from);
            }
            let list = self.per_ip.entry(from).or_default();
            list.push((now, code.to_owned()));
            if list.len() >= MAX_MISSES_PER_IP {
                // Move into `blocked` so active lockouts cannot be evicted by other IPs' misses.
                self.per_ip.remove(&from);
                if self.blocked.len() < MAX_BLOCKED_IPS {
                    self.blocked.insert(from, now);
                }
            }
        }
        found
    }

    /// The session behind `code`, asked over spoofable UDP broadcast from `from`. Enforces both
    /// the per-IP limit and a strict aggregate wrong-guess cap (`MAX_UDP_MISSES` per minute) so
    /// spoofed source addresses cannot brute-force the 5-digit code or evict TCP counters.
    pub fn lookup_udp(&mut self, code: &str, from: IpAddr, now: Instant) -> Option<Found> {
        self.prune_expired(now);
        if self.udp_misses.len() >= MAX_UDP_MISSES {
            return None;
        }
        if let Some(&blocked_at) = self.blocked.get(&from) {
            if now.saturating_duration_since(blocked_at) < WINDOW {
                return None;
            }
        }
        let found = self.by_code.get(code).cloned();
        if found.is_none() {
            self.udp_misses.push_back(now);
        }
        found
    }

    /// How many wrong guesses are remembered, for the property tests.
    #[cfg(test)]
    pub(crate) fn miss_count(&self) -> usize {
        self.per_ip.values().map(Vec::len).sum::<usize>()
            + self.blocked.len()
            + self.udp_misses.len()
    }
}

/// An answer for `session`, for tests.
#[cfg(test)]
pub(crate) fn test_found(session: &str) -> Found {
    Found {
        session: session.to_owned(),
        key: "key".into(),
        id: iroh::SecretKey::from_bytes(&[7; 32]).public(),
        port: 47812,
        build: Build::default(),
    }
}

/// Answers `GET /join/<code>`. A request from a web page is refused, so a site can't look codes
/// up: it has an `Origin`, or, for a page that rebinds its own name to this address, a `Host`
/// that's a name rather than an address.
pub fn serve_http(mut stream: TcpStream, codes: &SharedCodes) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    let request = loop {
        let Ok(n) = stream.read(&mut chunk) else {
            return;
        };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(&buf) {
            Ok(httparse::Status::Complete(_)) => {
                let path = req.path.unwrap_or("").to_owned();
                let web = req.headers.iter().any(|h| {
                    h.name.eq_ignore_ascii_case("origin")
                        || (h.name.eq_ignore_ascii_case("host") && !is_address(h.value))
                });
                break (req.method == Some("GET"), path, web);
            }
            Ok(httparse::Status::Partial) if buf.len() < 16 * 1024 => continue,
            _ => return,
        }
    };
    let (get, path, web) = request;
    let code = path.strip_prefix("/join/").unwrap_or("");
    let from = stream
        .peer_addr()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |a| a.ip());
    let found = if get && !web && is_code(code) {
        codes.lock().unwrap().lookup(code, from, Instant::now())
    } else {
        None
    };
    let response = match found {
        Some(found) => {
            let body = serde_json::to_string(&found).unwrap_or_default();
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        }
        None if web => {
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
        }
        None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
    };
    let _ = stream.write_all(response.as_bytes());
}

/// Whether a `Host` header is an IP address (with or without a port) or localhost.
fn is_address(host: &[u8]) -> bool {
    let Ok(host) = std::str::from_utf8(host) else {
        return false;
    };
    let name = host.rsplit_once(':').map_or(host, |(name, port)| {
        if port.bytes().all(|b| b.is_ascii_digit()) {
            name
        } else {
            host
        }
    });
    name == "localhost" || name.parse::<IpAddr>().is_ok()
}

/// Answers broadcast lookups on `socket` until `stop` is set. Only a code that's here gets an
/// answer, so a guest hears from the one computer sharing it.
pub fn serve_udp(socket: UdpSocket, codes: SharedCodes, stop: Arc<AtomicBool>) {
    let _ = socket.set_read_timeout(Some(Duration::from_millis(250)));
    let mut buf = [0u8; 64];
    while !stop.load(Ordering::SeqCst) {
        let Ok((n, from)) = socket.recv_from(&mut buf) else {
            continue;
        };
        let Some(code) = std::str::from_utf8(&buf[..n])
            .ok()
            .and_then(|t| t.strip_prefix(ASK))
            .map(str::trim)
        else {
            continue;
        };
        if !is_code(code) {
            continue;
        }
        let found = codes
            .lock()
            .unwrap()
            .lookup_udp(code, from.ip(), Instant::now());
        if let Some(found) = found {
            let reply = serde_json::to_string(&found).unwrap_or_default();
            let _ = socket.send_to(reply.as_bytes(), from);
        }
    }
}

/// How long a guest looks before saying nobody has the code.
const SEARCH: Duration = Duration::from_secs(4);
/// How long one TCP connection may take on the local network.
const CONNECT: Duration = Duration::from_millis(600);
/// TCP lookups at once.
const WORKERS: usize = 48;

/// Finds the computer sharing `code` on the networks this one is on, and returns the
/// `writan-p2p://` invite to its endpoint (`Found::invite`).
///
/// It broadcasts the code over UDP, and at the same time asks `GET /join/<code>` of every
/// address in each of this computer's /24 networks on `DISCOVERY_PORT`, since some networks
/// drop broadcasts. This computer is asked too. The first answer wins. When nothing answers
/// and the system refused to reach the network (macOS before the person allows Writan on the
/// local network: the broadcast, or every address, fails with "no route to host"), the error
/// says so, so the page can wait for them. A single address that can't be reached says
/// nothing: most of a network's addresses have nobody on them. A computer whose Writan answers
/// with a token, from before sharing on the network was encrypted, isn't joined.
pub fn find(code: &str, lan: &[Ipv4Addr]) -> Result<String, String> {
    if !is_code(code) {
        return Err("A code is six digits.".into());
    }
    let (tx, rx) = channel::<(Ipv4Addr, Found)>();
    let done = Arc::new(AtomicBool::new(false));
    let refused = Arc::new(AtomicBool::new(false));
    let outdated = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + SEARCH;

    // UDP: the limited broadcast, each network's own (assuming /24), and this computer.
    {
        let (tx, done, refused) = (tx.clone(), done.clone(), refused.clone());
        let mut targets: Vec<Ipv4Addr> = vec![Ipv4Addr::BROADCAST, Ipv4Addr::LOCALHOST];
        for ip in lan {
            let [a, b, c, _] = ip.octets();
            targets.push(Ipv4Addr::new(a, b, c, 255));
        }
        let ask = format!("{ASK}{code}");
        std::thread::spawn(move || {
            let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
                return;
            };
            let _ = socket.set_broadcast(true);
            let _ = socket.set_read_timeout(Some(Duration::from_millis(200)));
            let mut buf = [0u8; 1024];
            let mut next_send = Instant::now();
            while !done.load(Ordering::SeqCst) && Instant::now() < deadline {
                if Instant::now() >= next_send {
                    for t in &targets {
                        if let Err(e) = socket.send_to(ask.as_bytes(), (*t, DISCOVERY_PORT)) {
                            // 255.255.255.255 can fail the same way for lack of a route,
                            // so only a network's own broadcast address says it's refused.
                            if !t.is_loopback() && !t.is_broadcast() && is_refusal(&e) {
                                refused.store(true, Ordering::SeqCst);
                            }
                        }
                    }
                    next_send = Instant::now() + Duration::from_secs(1);
                }
                if let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut buf) {
                    if let Ok(found) = serde_json::from_slice::<Found>(&buf[..n]) {
                        let _ = tx.send((*from.ip(), found));
                        return;
                    }
                }
            }
        });
    }

    // TCP: every address on each /24, this computer first.
    let mut hosts: Vec<Ipv4Addr> = vec![Ipv4Addr::LOCALHOST];
    for ip in lan {
        let [a, b, c, _] = ip.octets();
        for d in 1..=254u8 {
            let h = Ipv4Addr::new(a, b, c, d);
            if h != *ip && !hosts.contains(&h) {
                hosts.push(h);
            }
        }
    }
    let queue = Arc::new(Mutex::new(hosts.into_iter()));
    // Addresses on the network asked, and how many of those the system refused to reach.
    let asked = Arc::new(AtomicUsize::new(0));
    let refusals = Arc::new(AtomicUsize::new(0));
    for _ in 0..WORKERS {
        let (tx, done, queue) = (tx.clone(), done.clone(), queue.clone());
        let (asked, refusals, outdated) = (asked.clone(), refusals.clone(), outdated.clone());
        let code = code.to_owned();
        std::thread::spawn(move || loop {
            if done.load(Ordering::SeqCst) || Instant::now() >= deadline {
                return;
            }
            let Some(host) = queue.lock().unwrap().next() else {
                return;
            };
            match ask_tcp(host, &code) {
                Ok(Some(Ok(found))) => {
                    let _ = tx.send((host, found));
                    return;
                }
                Ok(Some(Err(Outdated))) => outdated.store(true, Ordering::SeqCst),
                Err(e) if !host.is_loopback() && is_refusal(&e) => {
                    refusals.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            }
            if !host.is_loopback() {
                asked.fetch_add(1, Ordering::SeqCst);
            }
        });
    }
    drop(tx);

    let answer = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    done.store(true, Ordering::SeqCst);
    match answer {
        Ok((ip, found)) => found.invite(ip),
        Err(_)
            if refused.load(Ordering::SeqCst) || {
                let asked = asked.load(Ordering::SeqCst);
                asked > 0 && refusals.load(Ordering::SeqCst) == asked
            } =>
        {
            Err("Couldn't reach the network: no route to host".into())
        }
        Err(_) if outdated.load(Ordering::SeqCst) => {
            Err("The person sharing has an older Writan. Ask them to update it.".into())
        }
        Err(_) => Err(
            "Nobody on your network is sharing with that code. Check it, and that you're both on the same network."
                .into(),
        ),
    }
}

/// macOS's "no route to host", which it gives while Writan isn't allowed on the local network.
fn is_refusal(e: &std::io::Error) -> bool {
    cfg!(target_os = "macos") && e.raw_os_error() == Some(65)
}

/// An answer from a Writan that shares on the network without encryption.
struct Outdated;

/// Asks one address for the code. `Ok(None)` when it answered without it.
fn ask_tcp(host: Ipv4Addr, code: &str) -> std::io::Result<Option<Result<Found, Outdated>>> {
    let mut s = TcpStream::connect_timeout(&(host, DISCOVERY_PORT).into(), CONNECT)?;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    s.write_all(
        format!("GET /join/{code} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )?;
    let mut out = Vec::new();
    let mut chunk = [0u8; 1024];
    while out.len() < 8192 {
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&out);
    if !text.starts_with("HTTP/1.1 200") {
        return Ok(None);
    }
    let Some((_, body)) = text.split_once("\r\n\r\n") else {
        return Ok(None);
    };
    if let Ok(found) = serde_json::from_str::<Found>(body) {
        return Ok(Some(Ok(found)));
    }
    let old = serde_json::from_str::<serde_json::Value>(body)
        .is_ok_and(|v| v.get("token").is_some() && v.get("key").is_none());
    Ok(old.then_some(Err(Outdated)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collab_codes_are_six_digits_and_unique() {
        let mut codes = Codes::default();
        let a = codes.add(test_found("s1")).unwrap();
        let b = codes.add(test_found("s2")).unwrap();
        assert!(is_local(&a) && is_local(&b));
        assert!(!is_local("123456"));
        assert_ne!(a, b);
        let ip = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));
        let now = Instant::now();
        assert_eq!(codes.lookup(&a, ip, now), Some(test_found("s1")));
        codes.remove_session("s1");
        assert_eq!(codes.lookup(&a, ip, now), None);
        assert!(codes.lookup(&b, ip, now).is_some());
        assert!(!is_code("12345") && !is_code("12345a") && !is_code("1234567"));
    }

    #[test]
    fn collab_codes_stop_answering_after_many_wrong_guesses() {
        let mut codes = Codes::default();
        let real = codes.add(test_found("s")).unwrap();
        let wrong = if real == "000000" { "000001" } else { "000000" };
        let guesser = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 66));
        let guest = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7));
        let now = Instant::now();
        // Asking for the same wrong code again, as a guest's search does, is one guess.
        for _ in 0..5 {
            assert_eq!(codes.lookup(wrong, guesser, now), None);
        }
        assert_eq!(codes.miss_count(), 1);
        let others = (500_000..)
            .map(|n| n.to_string())
            .filter(|c| *c != real)
            .take(MAX_MISSES_PER_IP - 1);
        for other in others {
            assert_eq!(codes.lookup(&other, guesser, now), None);
        }
        // The guesser is shut out, even with the right code; others aren't.
        assert_eq!(codes.lookup(&real, guesser, now), None);
        assert!(codes.lookup(&real, guest, now).is_some());
        // A minute later it may try again.
        assert!(codes.lookup(&real, guesser, now + WINDOW).is_some());
        // Spoofed/other addresses flooding misses must NOT DoS legitimate guests looking up a valid code.
        let mut codes = Codes::default();
        let real = codes.add(test_found("s")).unwrap();
        let wrong = if real == "000000" { "000001" } else { "000000" };
        for i in 0..200 {
            let ip = IpAddr::V4(Ipv4Addr::new(10, 1, (i / 250) as u8, (i % 250) as u8));
            codes.lookup(wrong, ip, now);
        }
        assert!(codes.lookup(&real, guest, now).is_some());
    }

    /// With only the old number and one more left, the new one is always the other.
    #[test]
    fn collab_another_code_is_never_the_one_before() {
        let mut codes = Codes::default();
        for n in 0..100_000 {
            codes
                .by_code
                .insert(format!("0{n:05}"), test_found("others"));
        }
        codes.by_code.remove("000007");
        let mut last = codes.add(test_found("doc")).unwrap();
        codes.by_code.remove("000008");
        for _ in 0..8 {
            let next = codes.change(test_found("doc")).unwrap();
            assert_ne!(next, last);
            assert!(!codes.by_code.contains_key(&last));
            last = next;
        }
    }
}

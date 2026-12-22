//! `ssh`'s questions, asked in the app: a password, a key's passphrase, a code, whether to trust a
//! new server. `ssh` runs this same program for each (`SSH_ASKPASS`), which sends the question to
//! the running app over a loopback socket and prints the answer.
//!
//! Only a program that was given the connection's token may ask, and the token stops working once
//! the connection is up or has failed. An answer goes from the page to `ssh` and is kept nowhere.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{mpsc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Tells `ssh`'s copy of this program where the app listens: `<port>:<token>`.
pub const VAR: &str = "WRITAN_ASKPASS";

/// A question or an answer is at most this long.
const MAX: u64 = 16 << 10;

/// A connection that may ask.
struct Connecting {
    host: String,
    /// Questions someone hasn't answered yet.
    open: usize,
    /// When it started, or when the last question ended.
    since: Instant,
}

struct Pending {
    answer: mpsc::Sender<Option<String>>,
    /// What the page is told, and whether it was: one that isn't listening yet hears it once it is.
    event: Value,
    told: bool,
}

/// How long a question waits for a page to listen.
const UNHEARD: Duration = Duration::from_secs(60);

#[derive(Default)]
struct State {
    port: Option<u16>,
    tokens: HashMap<String, Connecting>,
    questions: HashMap<String, Pending>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("random bytes");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One connection's permission to ask. It ends when this is dropped.
pub struct Asking {
    token: String,
    port: u16,
}

impl Asking {
    pub fn start(host: &str) -> Result<Asking, String> {
        let mut state = state();
        let port = match state.port {
            Some(port) => port,
            None => {
                let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                    .map_err(|e| format!("Couldn't get ready to sign in: {e}"))?;
                let port = listener.local_addr().map_err(|e| e.to_string())?.port();
                std::thread::Builder::new()
                    .name("writan-askpass".into())
                    .spawn(move || {
                        for stream in listener.incoming().flatten() {
                            std::thread::spawn(move || {
                                let _ = question(stream);
                            });
                        }
                    })
                    .map_err(|e| e.to_string())?;
                state.port = Some(port);
                port
            }
        };
        let token = token();
        let connecting = Connecting {
            host: host.to_owned(),
            open: 0,
            since: Instant::now(),
        };
        state.tokens.insert(token.clone(), connecting);
        Ok(Asking { token, port })
    }

    /// The value for `VAR`.
    pub fn var(&self) -> String {
        format!("{}:{}", self.port, self.token)
    }

    /// How long `ssh` has been on its own. `None` while it waits for an answer.
    pub fn alone(&self) -> Option<Duration> {
        let state = state();
        let c = state.tokens.get(&self.token)?;
        (c.open == 0).then(|| c.since.elapsed())
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        state().tokens.remove(&self.token);
    }
}

fn kind(text: &str, hint: &str) -> &'static str {
    match hint {
        // "Touch your security key": `ssh` ends this program when that's done.
        "none" => "notice",
        "confirm" => "yesNo",
        _ if text.contains("(yes/no") => "yesNo",
        _ => "secret",
    }
}

/// A question on its way to an answer. Its connection's time starts over when this is dropped.
struct Open(String);

impl Drop for Open {
    fn drop(&mut self) {
        if let Some(c) = state().tokens.get_mut(&self.0) {
            c.open -= 1;
            c.since = Instant::now();
        }
    }
}

/// Passes one question to the page, and its answer back.
fn question(stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX)).read_line(&mut line)?;
    let ask: Value = serde_json::from_str(&line)?;
    let given = ask["token"].as_str().unwrap_or_default();
    // A map lookup by a 256-bit random token: timing tells nothing useful.
    let host = match state().tokens.get_mut(given) {
        Some(c) => {
            c.open += 1;
            c.host.clone()
        }
        None => return Ok(()),
    };
    let _open = Open(given.to_owned());
    let text: String = ask["text"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(4000)
        .collect();
    let kind = kind(&text, ask["hint"].as_str().unwrap_or_default());
    let id = token();
    let (tx, rx) = mpsc::channel();
    let event =
        json!({ "type": "question", "question": id, "host": host, "text": text, "kind": kind });
    let pending = Pending {
        answer: tx.clone(),
        event: event.clone(),
        told: false,
    };
    state().questions.insert(id.clone(), pending);
    if super::client::tell(event) {
        if let Some(q) = state().questions.get_mut(&id) {
            q.told = true;
        }
    }
    // `ssh` gave up, or no longer needs an answer: its copy of this program is gone.
    let watched = stream.try_clone()?;
    watched.set_read_timeout(None)?;
    let gone = tx;
    std::thread::spawn(move || {
        let _ = (&watched).read(&mut [0u8; 1]);
        let _ = gone.send(None);
    });
    let answer = loop {
        match rx.recv_timeout(UNHEARD) {
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !state().questions.get(&id).is_some_and(|q| q.told) {
                    break None;
                }
            }
            answer => break answer.ok().flatten(),
        }
    };
    state().questions.remove(&id);
    super::client::tell(json!({ "type": "questionGone", "question": id }));
    if let Some(answer) = answer {
        let mut line = json!({ "answer": answer }).to_string();
        line.push('\n');
        (&stream).write_all(line.as_bytes())?;
    }
    stream.shutdown(std::net::Shutdown::Both)
}

/// Says the questions without an answer to a page that starts to listen. Holds the lock meanwhile,
/// so that a question that ends is said to be gone only after it was said here.
pub fn repeat(tell: impl Fn(Value)) {
    for q in state().questions.values_mut() {
        q.told = true;
        tell(q.event.clone());
    }
}

/// The page's answer. `None` cancels.
pub fn answer(question: &str, answer: Option<String>) {
    // Without line breaks, which would end it early.
    let answer = answer.map(|a| a.replace(['\r', '\n'], ""));
    if let Some(pending) = state().questions.get(question) {
        let _ = pending.answer.send(answer);
    }
}

/// When `ssh` started this process with a question: asks the app and prints the answer. Returns
/// the code to exit with, or `None` when this is an ordinary start.
pub fn run() -> Option<i32> {
    let var = std::env::var(VAR).ok()?;
    let text = std::env::args().nth(1).unwrap_or_default();
    let hint = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    let ask = || -> Option<String> {
        let (port, token) = var.split_once(':')?;
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse().ok()?)).ok()?;
        let mut line = json!({ "token": token, "text": text, "hint": hint }).to_string();
        line.push('\n');
        stream.write_all(line.as_bytes()).ok()?;
        let mut answer = String::new();
        BufReader::new(stream.take(MAX))
            .read_line(&mut answer)
            .ok()?;
        let answer: Value = serde_json::from_str(&answer).ok()?;
        answer["answer"].as_str().map(str::to_owned)
    };
    let Some(answer) = ask() else { return Some(1) };
    // For "confirm" ssh looks only at the exit code.
    if hint == "confirm" && answer != "yes" {
        return Some(1);
    }
    let mut out = std::io::stdout();
    let sent = writeln!(out, "{answer}").and_then(|()| out.flush());
    Some(i32::from(sent.is_err()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_ssh_asks_for() {
        let new = "The authenticity of host 'bbb' can't be established.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(kind(new, ""), "yesNo");
        assert_eq!(kind("eli@bbb's password: ", ""), "secret");
        assert_eq!(kind("Confirm user presence for key", "none"), "notice");
    }

    /// The page's code for servers may still be loading when `ssh` asks.
    #[test]
    fn a_question_nobody_hears_yet_waits_for_the_page() {
        let asking = Asking::start("early").unwrap();
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, asking.port)).unwrap();
        writeln!(
            stream,
            "{}",
            json!({ "token": asking.token, "text": "password: ", "hint": "" })
        )
        .unwrap();
        let by = Duration::from_secs(10);
        stream.set_read_timeout(Some(by)).unwrap();
        let start = std::time::Instant::now();
        let found = std::cell::RefCell::new(None);
        while found.borrow().is_none() {
            assert!(start.elapsed() < by, "the question was dropped");
            repeat(|q| {
                if q["host"] == "early" {
                    *found.borrow_mut() = q["question"].as_str().map(str::to_owned);
                }
            });
            std::thread::sleep(Duration::from_millis(5));
        }
        let question = found.take().unwrap();
        answer(&question, Some("sesame".into()));
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        assert!(line.contains("sesame"), "{line}");
    }

    #[test]
    fn a_stranger_or_a_late_question_gets_nothing() {
        let asking = Asking::start("bbb").unwrap();
        let port = asking.port;
        let token = asking.token.clone();
        drop(asking);
        for t in ["", &token] {
            let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            writeln!(s, "{}", json!({ "token": t, "text": "password" })).unwrap();
            let mut got = String::new();
            s.read_to_string(&mut got).unwrap();
            assert_eq!(got, "");
        }
    }

    #[test]
    fn the_time_alone_stops_for_a_question_and_starts_over_after_it() {
        let asking = Asking::start("bbb").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(asking.alone().unwrap() >= Duration::from_millis(300));
        let mut ssh = TcpStream::connect((Ipv4Addr::LOCALHOST, asking.port)).unwrap();
        writeln!(
            ssh,
            "{}",
            json!({ "token": asking.token, "text": "the time test" })
        )
        .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let id = loop {
            assert!(Instant::now() < until, "the question didn't come");
            let state = state();
            let mut all = state.questions.iter();
            if let Some((id, _)) = all.find(|(_, q)| q.event["text"] == "the time test") {
                break id.clone();
            }
            drop(state);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(asking.alone(), None);
        answer(&id, Some("yes".into()));
        while asking.alone().is_none() {
            assert!(Instant::now() < until, "the time didn't start over");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(asking.alone().unwrap() < Duration::from_millis(250));
    }
}

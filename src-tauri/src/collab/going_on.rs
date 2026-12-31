//! Goes on with a session whose holder can't be reached any more (`lost.rs`): asks the others about it, and has the session
//! here once enough of them agree. See `docs/internals/going-on.md`.

use super::lost::{self, Asks, Goes, Guest, Lost};
use super::relay::Next;
use super::*;

/// The sessions this computer is a guest in, with a copy that could go on.
static LOST: OnceLock<Arc<Mutex<Lost>>> = OnceLock::new();

/// One of them isn't connected.
static SOMEONE_IS: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Those, for whoever asks this computer too.
pub(super) fn all(keys: &(SecretKey, SecretKey)) -> Arc<Mutex<Lost>> {
    let new = || Lost::new(p2p::signs_with(keys.clone()), p2p::id_of);
    LOST.get_or_init(|| Arc::new(Mutex::new(new()))).clone()
}

/// What this computer knows of a later place of a session, with its seat there.
pub(super) fn at(session: &str) -> Option<Place> {
    LOST.get()?.lock().unwrap().at(session).cloned()
}

/// The holder said so itself.
pub(super) fn is_moved(session: &str, place: &Place) {
    if let Some(lost) = LOST.get() {
        lost.lock().unwrap().is_moved(session, place);
    }
}

/// Its document closed, or it's on this computer now.
pub(super) fn forget(session: &str) {
    if let Some(lost) = LOST.get() {
        lost.lock().unwrap().forget(session);
    }
}

pub(super) fn clear() {
    if let Some(lost) = LOST.get() {
        lost.lock().unwrap().clear();
    }
}

/// How others have to be able to reach this computer for those.
pub(super) fn ways() -> relay::Ways {
    LOST.get()
        .map_or_else(Default::default, |lost| lost.lock().unwrap().ways())
}

/// The same for one of them, when it's open.
pub(super) fn ways_of(session: &str) -> Option<relay::Ways> {
    LOST.get()?.lock().unwrap().ways_of(session)
}

/// The document of a copy in Shared with me (`Document::id`): its owner's address, or `own` for this person's own document
/// that someone else has, and the session.
pub(super) fn session_in(copy: &str) -> Option<(&str, &str)> {
    copy.split_once('/')
}

/// One of those sessions, for a connection into it.
#[derive(Clone)]
pub(super) struct Watched {
    lost: Arc<Mutex<Lost>>,
    pub session: String,
}

impl Watched {
    /// Its `copy` (by the id in Shared with me) is about to connect to it from here, or looks for where that is.
    pub async fn new<R: Runtime>(
        app: &AppHandle<R>,
        copy: &str,
        ways: relay::Ways,
    ) -> Option<Watched> {
        let (owner, session) = session_in(copy)?;
        let keys = identity(app).await;
        let own = (owner == "own").then(|| p2p::address(&keys, ways, session));
        let (guests, paused) = (guests(app)?, paused(app));
        let (kept, id) = (copy.to_owned(), session.to_owned());
        let known = blocking(move || {
            let at = paused.and_then(|p| p.where_now(&id));
            (guests.next(&kept), at)
        });
        let (next, from) = known.await.ok()?;
        let guest = Guest {
            copy: copy.to_owned(),
            owner: own
                .as_deref()
                .map_or_else(|| owner.parse().ok(), p2p::id_of),
            own,
            ways,
            from,
        };
        let lost = all(&keys);
        lost.lock()
            .unwrap()
            .watch(session, guest, next, lost::now());
        SOMEONE_IS.notify_one();
        Some(Watched {
            lost,
            session: session.to_owned(),
        })
    }

    /// The latest that can be proven, when that's later than what the page knows: whoever it comes to can have an older turn.
    pub fn latest(&self, at: Option<Place>) -> Option<Place> {
        let latest = self.lost.lock().unwrap().latest(&self.session);
        let later = latest.filter(|l| l.turn > at.as_ref().map_or(0, |at| at.turn));
        later.or(at)
    }

    /// The relay said something.
    pub fn hears(&self, said: &str) {
        if let Some(next) = Next::read(said) {
            self.lost.lock().unwrap().hears(&self.session, next);
        }
    }

    pub fn is_connected(&self, there: bool) {
        let mut lost = self.lost.lock().unwrap();
        lost.is_connected(&self.session, there, lost::now());
        if !there {
            SOMEONE_IS.notify_one();
        }
    }
}

/// Asks and goes on, for as long as Writan runs.
pub(super) async fn run<R: Runtime>(app: AppHandle<R>) {
    loop {
        let next = |lost: &Arc<Mutex<Lost>>| lost.lock().unwrap().next_look(lost::now());
        let next = LOST
            .get()
            .and_then(|lost| Some((lost.clone(), next(lost)?)));
        let Some((lost, next)) = next else {
            SOMEONE_IS.notified().await;
            continue;
        };
        tokio::time::sleep(Duration::from_millis(next)).await;
        let asks = lost.lock().unwrap().asks(random_number, lost::now());
        let (mut asked, since) = (tokio::task::JoinSet::new(), lost::now());
        for Asks { ask, me, others } in asks {
            let Some(host) = host_at(&me).await else {
                continue;
            };
            for (who, to) in others {
                let (host, ask) = (host.clone(), ask.clone());
                asked.spawn(async move {
                    let answer = host.ask(&to, ask.clone()).await;
                    (ask, who, answer)
                });
            }
        }
        for (ask, who, answer) in asked.join_all().await {
            // Whoever can't be reached doesn't answer.
            let Ok(answer) = answer else { continue };
            let known = {
                let mut lost = lost.lock().unwrap();
                lost.is_answered(&ask, who, answer, since)
            };
            if known {
                let _ = app.emit("collab-heard", &ask.session);
            }
        }
        let goes = lost.lock().unwrap().goes(lost::now());
        for goes in goes {
            if let Err(e) = go_on(&app, goes).await {
                eprintln!("writan: couldn't go on with a shared document: {e}");
            }
        }
    }
}

fn random_number() -> u32 {
    let mut bytes = [0; 4];
    // Without any it's only less sure that two groups that go on at once have different turns.
    let _ = getrandom::fill(&mut bytes);
    u32::from_be_bytes(bytes)
}

/// This computer's endpoint with that address, when it's there.
async fn host_at(id: &iroh::EndpointId) -> Option<Arc<P2pHost>> {
    for host in [&*P2P_HOST, &*LAN_HOST] {
        let host = host.lock().await.clone();
        if let Some(host) = host.filter(|h| h.id() == *id) {
            return Some(host);
        }
    }
    None
}

/// Has the session here.
async fn go_on<R: Runtime>(app: &AppHandle<R>, goes: Goes) -> Result<(), String> {
    let me = p2p::id_of(&goes.place.to).ok_or("this computer has no address")?;
    // Nobody could come here without it, so it waits for that.
    if host_at(&me).await.is_none() {
        return Ok(());
    }
    // An owner can still be connected to whoever has it. Nothing may come from there any more once the copy is read, or the
    // page would have more than what it goes on with.
    let into: Vec<Conn> = {
        let mut clients = CLIENTS.lock().unwrap();
        let is_into = |c: &mut Conn| matches!(c, Conn::P2p(_, Some(s)) if *s == goes.session);
        clients
            .extract_if(|_, c| is_into(c))
            .map(|(_, c)| c)
            .collect()
    };
    into.iter().for_each(Conn::close);
    let home = match goes.offer {
        Some(_) => Some(shared::way_to_owner(goes.copy.clone()).await?),
        None => None,
    };
    let (guests, bridge) = (
        guests(app).ok_or("there's no data folder")?,
        bridge(app).await?,
    );
    let session = goes.session.clone();
    blocking(move || {
        let copy = guests.contents(&goes.copy)?;
        let gone_on = bridge.go_on_without(&goes, copy, home);
        gone_on.map_err(|e| format!("{e:?}"))
    })
    .await??;
    let _ = app.emit("collab-heard", &session);
    Ok(())
}

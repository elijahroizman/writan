// A Word document's saved versions, as main shows them: Version history
// draws each version's pages beside a timeline, and restores one in place,
// names it, opens it as a copy or deletes it (VersionHistory.tsx). One
// paragraph's history (PartHistory.tsx) replaces the inspector and puts back
// just that paragraph, and resting the pointer on a paragraph for 900 ms says
// who last changed it and when (lib/partHistory.ts).
//
// Each version's paragraph hashes are kept while the document is open, at
// most MAX_HASHES of them, so the next paragraph reads no version again.
use super::*;
use office_word::view::{WordView, history as para};
use std::collections::HashMap;
use writan_history::Version;

/// Hashes kept per document, as main's MAX_PARAGRAPHS.
const MAX_HASHES: usize = 100_000;
/// How long the pointer rests before the last change shows.
pub const REST_MS: u64 = 900;

/// Who made a change.
#[derive(Clone, Debug, PartialEq)]
pub enum Who {
    You,
    Peer(String),
    App,
    Before,
}

impl Who {
    pub fn name(&self) -> String {
        match self {
            Who::You => "You".into(),
            Who::Peer(n) => n.clone(),
            Who::App => "Another app".into(),
            Who::Before => "Before Writan".into(),
        }
    }
    fn of(version: &Version) -> Who {
        match version.source.as_str() {
            "original" => Who::Before,
            "outside" => Who::App,
            _ => Who::You,
        }
    }
}

/// A paragraph's change: the version where it became what `state` says.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub version: Version,
    pub state: Option<u64>,
    pub who: Who,
}

/// Who last changed a paragraph, and when; `None` for not saved yet.
#[derive(Clone, Debug, PartialEq)]
pub struct LastChange {
    pub who: Who,
    pub at: Option<u64>,
    /// No older version is kept, so it may have changed before.
    pub since: bool,
}

/// Each version's `{ paraId: hash }`, least recently used first.
#[derive(Default)]
pub struct Hashes {
    versions: Vec<(String, std::sync::Arc<HashMap<String, u64>>)>,
    count: usize,
}

impl Hashes {
    pub fn get(&mut self, id: &str) -> Option<std::sync::Arc<HashMap<String, u64>>> {
        let i = self.versions.iter().position(|(v, _)| v == id)?;
        let entry = self.versions.remove(i);
        let out = entry.1.clone();
        self.versions.push(entry);
        Some(out)
    }
    pub fn put(&mut self, id: String, states: std::sync::Arc<HashMap<String, u64>>) {
        if self.get(&id).is_some() {
            return;
        }
        self.count += states.len();
        self.versions.push((id, states));
        while self.count > MAX_HASHES && self.versions.len() > 1 {
            let (_, gone) = self.versions.remove(0);
            self.count -= gone.len();
        }
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.count
    }
}

/// Every paragraph's hash in a version's bytes.
fn states_of(bytes: &[u8]) -> HashMap<String, u64> {
    para::paragraph_states(bytes)
        .map(|v| v.into_iter().collect())
        .unwrap_or_default()
}

/// The paragraph's changes, oldest first: each version where it became
/// something it wasn't in the version before. `versions` are newest first.
pub fn fold(versions: &[Version], states: &[Option<u64>]) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    for i in (0..versions.len()).rev() {
        let older = states.get(i + 1).copied();
        let now = states[i];
        if i + 1 >= versions.len() {
            if now.is_none() {
                continue;
            }
        } else if older == Some(now) {
            continue;
        }
        if out.is_empty() && now.is_none() {
            continue;
        }
        out.push(Change {
            version: versions[i].clone(),
            state: now,
            who: Who::of(&versions[i]),
        });
    }
    out
}

/// What others changed this session while the document was shared: by
/// paragraph id, who, when, and the paragraph's hash right after.
#[derive(Default)]
pub struct Seen(pub HashMap<String, (Who, u64, u64)>);

impl Seen {
    /// Notes what a change someone else made did, from the paragraph hashes
    /// before and after it.
    pub fn note(&mut self, before: &[(String, u64)], after: &[(String, u64)], who: Who) {
        let was: HashMap<&str, u64> = before.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let at = now_ms();
        for (id, hash) in after {
            if was.get(id.as_str()) != Some(hash) {
                self.0.insert(id.clone(), (who.clone(), at, *hash));
            }
        }
        let live: std::collections::HashSet<&str> = after.iter().map(|(k, _)| k.as_str()).collect();
        self.0.retain(|k, _| live.contains(k.as_str()));
    }
}

/// Who last changed paragraph `id`, from the versions (newest first) and
/// their hashes. `live` is the paragraph's hash now.
pub fn last_change(
    id: &str,
    live: u64,
    seen: &Seen,
    versions: &[Version],
    states: &mut dyn FnMut(&Version) -> std::sync::Arc<HashMap<String, u64>>,
) -> Option<LastChange> {
    if let Some((who, at, hash)) = seen.0.get(id)
        && *hash == live
    {
        return Some(LastChange {
            who: who.clone(),
            at: Some(*at),
            since: false,
        });
    }
    let newest = versions.first()?;
    if states(newest).get(id) != Some(&live) {
        return Some(LastChange {
            who: Who::You,
            at: None,
            since: false,
        });
    }
    let mut i = 0;
    while i + 1 < versions.len() {
        if states(&versions[i + 1]).get(id) != Some(&live) {
            break;
        }
        i += 1;
    }
    let v = &versions[i];
    let oldest = i == versions.len() - 1;
    Some(LastChange {
        who: Who::of(v),
        at: Some(v.time),
        since: oldest && v.source != "original",
    })
}

/// "You changed this today at 10:27", "Unchanged since …", as main says it.
pub fn describe(c: &LastChange) -> String {
    if c.who == Who::Before {
        return "Unchanged since before Writan first saved it".into();
    }
    let by = if c.who == Who::App {
        "Changed in another app".to_string()
    } else {
        format!("{} changed this", c.who.name())
    };
    match c.at {
        None => format!("{by}, not saved yet"),
        Some(at) if c.since => format!("Unchanged since {}", when_of(at)),
        Some(at) => format!("{by} {}", when_of(at)),
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The local time at `ms`, from the system's time zone.
fn local(ms: u64) -> Option<time::OffsetDateTime> {
    let at = time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64).ok()?;
    let offset = time::UtcOffset::from_whole_seconds(utc_offset(at.unix_timestamp())).ok()?;
    Some(at.to_offset(offset))
}

/// Seconds east of UTC at unix time `secs`, as the system's time zone has it.
#[cfg(unix)]
fn utc_offset(secs: i64) -> i32 {
    let t = secs as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`, which outlives the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return 0;
    }
    tm.tm_gmtoff as i32
}

#[cfg(windows)]
fn utc_offset(secs: i64) -> i32 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };
    // FILETIME counts 100 ns from 1601.
    let ticks = |s: i64| ((s + 11_644_473_600) * 10_000_000) as u64;
    let split = |t: u64| FILETIME {
        dwLowDateTime: t as u32,
        dwHighDateTime: (t >> 32) as u32,
    };
    let join = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    // SAFETY: each call reads and writes only the structures passed to it.
    unsafe {
        let utc_file = split(ticks(secs));
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut here: SYSTEMTIME = std::mem::zeroed();
        let mut here_file: FILETIME = std::mem::zeroed();
        if FileTimeToSystemTime(&utc_file, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut here) == 0
            || SystemTimeToFileTime(&here, &mut here_file) == 0
        {
            return 0;
        }
        ((join(here_file) as i64 - join(utc_file) as i64) / 10_000_000) as i32
    }
}

#[cfg(not(any(unix, windows)))]
fn utc_offset(_: i64) -> i32 {
    0
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// "10:27".
pub fn time_of(ms: u64) -> String {
    local(ms)
        .map(|z| format!("{}:{:02}", z.hour(), z.minute()))
        .unwrap_or_default()
}

/// "Today", "Yesterday" or "18 Nov" (with the year when it isn't this one).
pub fn day_name(ms: u64) -> String {
    let (Some(d), Some(now)) = (local(ms), local(now_ms())) else {
        return String::new();
    };
    if d.date() == now.date() {
        return "Today".into();
    }
    if now.date().previous_day() == Some(d.date()) {
        return "Yesterday".into();
    }
    let month = MONTHS[u8::from(d.month()) as usize - 1];
    if d.year() == now.year() {
        format!("{} {month}", d.day())
    } else {
        format!("{} {month} {}", d.day(), d.year())
    }
}

/// "today at 10:27", "yesterday at 9:05", "on 18 Nov at 10:39".
pub fn when_of(ms: u64) -> String {
    let day = day_name(ms);
    let at = time_of(ms);
    match day.as_str() {
        "Today" | "Yesterday" => format!("{} at {at}", day.to_lowercase()),
        _ => format!("on {day} at {at}"),
    }
}

/// Words of `was` and `now`, the ones only in one of them marked, as main's wordDiff.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Same(String),
    Was(String),
    Now(String),
}

pub fn word_diff(was: &str, now: &str) -> Vec<Piece> {
    let split = |s: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut space = None;
        for c in s.chars() {
            let is = c.is_whitespace();
            if space.is_some_and(|sp| sp != is) {
                out.push(std::mem::take(&mut cur));
            }
            space = Some(is);
            cur.push(c);
        }
        if !cur.is_empty() {
            out.push(cur)
        }
        out
    };
    let (a, b) = (split(was), split(now));
    if a.len() * b.len() > 400_000 {
        return vec![Piece::Was(was.into())];
    }
    let mut lcs = vec![vec![0u16; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut out: Vec<Piece> = Vec::new();
    let mut push = |p: Piece| match (out.last_mut(), &p) {
        (Some(Piece::Same(s)), Piece::Same(t))
        | (Some(Piece::Was(s)), Piece::Was(t))
        | (Some(Piece::Now(s)), Piece::Now(t)) => s.push_str(t),
        _ => out.push(p),
    };
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            push(Piece::Same(a[i].clone()));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            push(Piece::Was(a[i].clone()));
            i += 1;
        } else {
            push(Piece::Now(b[j].clone()));
            j += 1;
        }
    }
    for x in &a[i..] {
        push(Piece::Was(x.clone()))
    }
    for x in &b[j..] {
        push(Piece::Now(x.clone()))
    }
    out
}

/// The open Version history.
pub struct Versions {
    pub list: Vec<Version>,
    pub selected: usize,
    /// The version drawn: its id and document, or why it couldn't be read.
    pub shown: Option<(String, Result<WordView, String>)>,
    pub styles: Vec<office_engine::style::PaintStyle>,
    pub scroll: f64,
    pub renaming: Option<Entity<InputState>>,
    pub menu: bool,
}

/// One paragraph's history, in place of the inspector.
pub struct Paragraph {
    pub id: String,
    /// Its changes, oldest first, once read.
    pub changes: Option<Vec<Change>>,
    /// The change picked, newest first.
    pub index: usize,
    pub message: Option<String>,
    /// The picked version's text of the paragraph, by version id.
    pub text: Option<(String, Option<String>)>,
}

/// Who last changed the paragraph under the resting pointer.
pub struct Tip {
    pub x: f64,
    pub y: f64,
    pub text: String,
}

/// A Word tab's history state.
#[derive(Default)]
pub struct History {
    pub versions: Option<Versions>,
    pub paragraph: Option<Paragraph>,
    pub hashes: Hashes,
    pub seen: Seen,
    pub tip: Option<Tip>,
    /// Bumped by every pointer move, so a late tip for an old place is dropped.
    pub rest: u64,
}

impl Tab {
    /// The body paragraph's Word id at a point in editor pixels.
    pub fn paragraph_at(
        &mut self,
        host: &mut dyn office_engine::measure::Measurer,
        x: f64,
        y: f64,
        width: f64,
    ) -> Option<String> {
        if !self.doc.in_body() {
            return None;
        }
        let (page, px, py) = self.page_point(x, y, width)?;
        let at = self.doc.hit(host, page, px, py)?;
        self.doc.assign_para_ids();
        let p = office_engine::pos::para(self.doc.body(), &at.path)?;
        para::para_id(p).map(str::to_owned)
    }

    /// The paragraph's text now.
    fn paragraph_text(&self, id: &str) -> String {
        self.doc
            .para_path(id)
            .and_then(|path| office_engine::pos::para(self.doc.body(), &path))
            .map(|p| office_engine::text::flat(p).text)
            .unwrap_or_default()
    }

    fn live_hash(&self, id: &str) -> Option<u64> {
        self.doc
            .paragraph_states()
            .into_iter()
            .find(|(k, _)| k == id)
            .map(|(_, h)| h)
    }
}

fn root() -> Option<std::path::PathBuf> {
    crate::storage::history_dir()
}

fn read(path: &std::path::Path, id: &str) -> Result<Vec<u8>, String> {
    let root = root().ok_or("No profile directory")?;
    writan_history::read(&root, path.to_string_lossy().into_owned(), id.into())
}

fn list(path: &std::path::Path) -> Vec<Version> {
    root()
        .and_then(|r| writan_history::list(&r, path.to_string_lossy().into_owned()).ok())
        .unwrap_or_default()
}

impl Workspace {
    fn word_path(&self) -> Option<std::path::PathBuf> {
        self.tabs
            .get(self.active)
            .and_then(File::word)
            .and_then(|t| t.path.clone())
    }

    // ── Version history

    pub fn open_versions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.word_path() else {
            self.status = "Save a file first".into();
            return;
        };
        let list = list(&path);
        if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            t.history.versions = Some(Versions {
                list,
                selected: 0,
                shown: None,
                styles: vec![],
                scroll: 0.,
                renaming: None,
                menu: false,
            });
        }
        self.show_version(w);
        cx.notify()
    }

    pub fn close_versions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            t.history.versions = None;
        }
        self.focus.focus(w, cx);
        cx.notify()
    }

    /// Reads and lays out the picked version, if it isn't the one shown.
    fn show_version(&mut self, w: &mut Window) {
        let Some(path) = self.word_path() else { return };
        let Some(v) = self
            .tabs
            .get_mut(self.active)
            .and_then(File::word_mut)
            .and_then(|t| t.history.versions.as_mut())
        else {
            return;
        };
        let Some(version) = v.list.get(v.selected) else {
            v.shown = None;
            return;
        };
        if v.shown.as_ref().is_some_and(|(id, _)| id == &version.id) {
            return;
        }
        let doc = read(&path, &version.id).and_then(|bytes| {
            let mut doc = WordView::open(&bytes).map_err(|e| e.to_string())?;
            doc.layout_full(&mut Host(w.text_system().clone()));
            Ok(doc)
        });
        v.styles.clear();
        v.scroll = 0.;
        v.shown = Some((version.id.clone(), doc));
    }

    pub fn step_version(&mut self, to: isize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self
            .tabs
            .get_mut(self.active)
            .and_then(File::word_mut)
            .and_then(|t| t.history.versions.as_mut())
        {
            let last = v.list.len().saturating_sub(1) as isize;
            v.selected = to.clamp(0, last) as usize;
            v.renaming = None;
            v.menu = false;
        }
        self.show_version(w);
        cx.notify()
    }

    fn versions(&self) -> Option<&Versions> {
        self.tabs
            .get(self.active)
            .and_then(File::word)?
            .history
            .versions
            .as_ref()
    }
    fn versions_mut(&mut self) -> Option<&mut Versions> {
        self.tabs
            .get_mut(self.active)
            .and_then(File::word_mut)?
            .history
            .versions
            .as_mut()
    }

    fn refresh_versions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.word_path() else { return };
        let list = list(&path);
        if let Some(v) = self.versions_mut() {
            let id = v.list.get(v.selected).map(|x| x.id.clone());
            v.selected = id
                .and_then(|id| list.iter().position(|x| x.id == id))
                .unwrap_or(0);
            v.list = list;
            v.shown = None;
        }
        self.show_version(w);
        cx.notify()
    }

    /// Keys while Version history is open. Answers whether it took the key.
    pub fn versions_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(v) = self.versions() else {
            return false;
        };
        if let Some(r) = &v.renaming
            && r.focus_handle(cx).is_focused(w)
        {
            match key.key.as_str() {
                "enter" => self.rename_version(w, cx),
                "escape" => {
                    if let Some(v) = self.versions_mut() {
                        v.renaming = None
                    }
                    cx.notify()
                }
                _ => return false,
            }
            return true;
        }
        let i = v.selected as isize;
        let last = v.list.len() as isize - 1;
        match key.key.as_str() {
            "escape" if v.menu => {
                if let Some(v) = self.versions_mut() {
                    v.menu = false
                }
                cx.notify()
            }
            "escape" => self.close_versions(w, cx),
            // The timeline runs oldest to newest, left to right; the list is newest first.
            "left" | "up" => self.step_version(i + 1, w, cx),
            "right" | "down" => self.step_version(i - 1, w, cx),
            "home" => self.step_version(last, w, cx),
            "end" => self.step_version(0, w, cx),
            "pageup" | "pagedown" => {
                if let Some(v) = self.versions_mut() {
                    v.scroll += if key.key == "pageup" { -600. } else { 600. };
                    v.scroll = v.scroll.max(0.);
                }
                cx.notify()
            }
            _ => {}
        }
        true
    }

    /// Restores the picked version in place after asking, as main does.
    /// What the document is now stays in the history.
    fn restore_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get(self.active).and_then(File::word) else {
            return;
        };
        let Some(v) = t.history.versions.as_ref() else {
            return;
        };
        let Some(version) = v.list.get(v.selected).cloned() else {
            return;
        };
        let day = day_name(version.time);
        let when = match day.as_str() {
            "Today" | "Yesterday" => format!("{} at {}", day.to_lowercase(), time_of(version.time)),
            _ => format!("{day} at {}", time_of(version.time)),
        };
        let detail = format!(
            "The document goes back to how it was {}{when}. What it is now stays in the history, so you can come back to it.",
            if matches!(day.as_str(), "Today" | "Yesterday") {
                ""
            } else {
                "on "
            }
        );
        let mut ask = crate::prompt::Ask::confirm(
            format!("Restore this version of “{}”?", t.title()),
            Some(&detail),
            "Restore",
            false,
        );
        ask.kind = crate::prompt::Kind::Info;
        let prompt = crate::prompt::ask(ask, w, cx);
        cx.spawn_in(w, async move |this, cx| {
            if prompt.await != 1 {
                return;
            }
            let _ = this.update_in(cx, |a, w, cx| {
                if let Err(e) = a.restore_version_now(&version, &when, w, cx) {
                    a.status = e.to_string()
                }
                a.refresh_versions(w, cx);
            });
        })
        .detach()
    }

    fn restore_version_now(
        &mut self,
        version: &Version,
        when: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let path = self
            .word_path()
            .ok_or_else(|| anyhow::anyhow!("Save a file first"))?;
        let versions = self.prefs.versions();
        let index = self.active;
        if self.tabs[index].dirty(cx)
            && let Some(warning) = self.tabs[index].save(None, versions.as_deref(), cx)?
        {
            self.status = warning
        }
        let bytes = read(&path, &version.id).map_err(anyhow::Error::msg)?;
        let Some(t) = self.tabs[index].word_mut() else {
            return Ok(());
        };
        let original = std::fs::read(&path).ok().map(|b| blake3::hash(&b));
        if let Some(root) = versions.as_deref() {
            writan_history::remember_original(root, &path);
        }
        crate::document::replace(&path, original, &bytes)?;
        if let Some(root) = versions.as_deref() {
            writan_history::record(
                root,
                &path,
                &bytes,
                Some(format!("Restored from {when}")),
                writan_history::stamp(&path),
            )?;
        }
        let history = std::mem::take(&mut t.history);
        let mut fresh = crate::document::Tab::from_bytes(&path, bytes.into())?;
        fresh.history = history;
        // As main: the list again, with the restored version, newest, chosen.
        if let Some(v) = fresh.history.versions.as_mut() {
            v.list = list(&path);
            v.selected = 0;
            v.shown = None
        }
        let _ = self.tabs[index].clear_snapshot();
        self.tabs[index] = File::Word(Box::new(fresh));
        self.redraw(w, cx);
        Ok(())
    }

    fn open_version_copy(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(path), Some(v)) = (self.word_path(), self.versions()) else {
            return;
        };
        let Some(version) = v.list.get(v.selected).cloned() else {
            return;
        };
        let title = self.tabs[self.active]
            .word()
            .map(|t| t.title())
            .unwrap_or_default();
        let result = read(&path, &version.id)
            .map_err(anyhow::Error::msg)
            .and_then(|bytes| {
                let stamp = version.label.clone().unwrap_or_else(|| {
                    format!(
                        "{} {}",
                        day_name(version.time),
                        time_of(version.time).replace(':', ".")
                    )
                });
                let name = format!("{title} ({stamp}).docx");
                let mut tab =
                    crate::document::Tab::from_bytes(std::path::Path::new(&name), bytes.into())?;
                tab.path = None;
                Ok(tab)
            });
        match result {
            Ok(tab) => {
                self.close_versions(w, cx);
                self.show(File::Word(Box::new(tab)), w, cx)
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn delete_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(path), Some(v)) = (self.word_path(), self.versions()) else {
            return;
        };
        let Some(version) = v.list.get(v.selected).cloned() else {
            return;
        };
        let prompt = crate::prompt::ask(
            crate::prompt::Ask::confirm(
                "Delete this version?",
                Some("This copy is deleted for good."),
                "Delete",
                true,
            ),
            w,
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            if prompt.await != 1 {
                return;
            }
            let _ = this.update_in(cx, |a, w, cx| {
                if let Some(root) = root()
                    && let Err(e) = writan_history::delete(
                        &root,
                        path.to_string_lossy().into_owned(),
                        version.id.clone(),
                    )
                {
                    a.status = e
                }
                a.refresh_versions(w, cx)
            });
        })
        .detach()
    }

    fn begin_rename(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let label = self
            .versions()
            .and_then(|v| v.list.get(v.selected))
            .and_then(|v| v.label.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Name this version. Named versions are always kept.")
                .default_value(label)
        });
        input.focus_handle(cx).focus(w, cx);
        if let Some(v) = self.versions_mut() {
            v.renaming = Some(input);
            v.menu = false;
        }
        cx.notify()
    }

    fn rename_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(path), Some(v)) = (self.word_path(), self.versions()) else {
            return;
        };
        let (Some(version), Some(input)) = (v.list.get(v.selected), v.renaming.as_ref()) else {
            return;
        };
        let label = input.read(cx).value().trim().to_owned();
        if label != version.label.clone().unwrap_or_default()
            && let Some(root) = root()
            && let Err(e) = writan_history::label(
                &root,
                path.to_string_lossy().into_owned(),
                version.id.clone(),
                (!label.is_empty()).then_some(label),
            )
        {
            self.status = e
        }
        if let Some(v) = self.versions_mut() {
            v.renaming = None
        }
        self.refresh_versions(w, cx)
    }

    fn save_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.action("Save", w, cx);
        self.refresh_versions(w, cx);
    }

    /// Paints the shown version's pages, fitted to the width, from its scroll.
    fn paint_version(&mut self, b: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        let Some(v) = self.versions_mut() else { return };
        let Some((_, Ok(doc))) = &mut v.shown else {
            return;
        };
        let mut host = Host(w.text_system().clone());
        let sizes = doc.page_sizes();
        let widest = sizes.iter().map(|s| s.0).fold(1., f64::max);
        let width = f32::from(b.size.width) as f64;
        let height = f32::from(b.size.height) as f64;
        let z = ((width - 64.) / widest).clamp(0.1, 1.);
        let total: f64 = sizes.iter().map(|(_, h)| h * z + 16.).sum::<f64>() + 32.;
        v.scroll = v.scroll.clamp(0., (total - height).max(0.));
        let mut top = 24. - v.scroll;
        for (i, (pw, ph)) in sizes.into_iter().enumerate() {
            if top > height {
                break;
            }
            if top + ph * z > 0. {
                let origin = b.origin + point(px(((width - pw * z) / 2.) as f32), px(top as f32));
                let mut p = crate::paint::Painter {
                    window: w,
                    cx,
                    origin,
                    scale: z,
                };
                p.rect(0., 0., pw, ph, rgb(0xffffff));
                let page = doc.paint(&mut host, i);
                v.styles.extend(doc.new_styles());
                p.items(&page.items, &v.styles, &doc.doc);
            }
            top += ph * z + 16.;
        }
    }

    /// Version history over the window, while it is open.
    pub fn versions_layer(&self, cx: &Context<Self>) -> Option<Div> {
        let t = self.tabs.get(self.active).and_then(File::word)?;
        let v = t.history.versions.as_ref()?;
        let version = v.list.get(v.selected);
        let dirty = t.doc.is_dirty();
        let view = cx.entity();
        let canvas_area = match (&v.shown, v.list.is_empty()) {
            (_, true) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(tc().fg_faint)
                .child("No versions yet. Each time you save, Writan keeps a copy here.")
                .into_any_element(),
            (Some((_, Err(_))), _) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(tc().fg_faint)
                .child("This version couldn’t be read.")
                .into_any_element(),
            _ => div()
                .id("version-pages")
                .size_full()
                .on_scroll(cx.listener(|a, e: &ScrollEvent, _, cx| {
                    if let Some(v) = a.versions_mut() {
                        v.scroll -= f32::from(e.delta.pixel_delta(px(32.)).y) as f64;
                        v.scroll = v.scroll.max(0.);
                    }
                    cx.notify()
                }))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, cx| {
                            view.update(cx, |a, cx| a.paint_version(b, w, cx));
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        };
        let title: SharedString = match (version, &v.renaming) {
            (Some(x), _) => x
                .label
                .clone()
                .unwrap_or_else(|| {
                    let day = day_name(x.time);
                    format!("{day} at {}", time_of(x.time))
                })
                .into(),
            (None, _) => t.title().into(),
        };
        let facts: Vec<String> = version
            .map(|x| {
                let i = v.selected;
                let mut f = vec![];
                if x.label.is_some() {
                    f.push(format!("{} at {}", day_name(x.time), time_of(x.time)));
                }
                if i == 0 {
                    f.push("Latest".into());
                }
                match x.source.as_str() {
                    "original" => f.push("Before Writan first saved it".into()),
                    "outside" => f.push("Changed in another app".into()),
                    _ => {}
                }
                if i + 1 == v.list.len() {
                    f.push("Oldest kept".into())
                }
                f
            })
            .unwrap_or_default();
        let can_restore = version.is_some() && !(v.selected == 0 && !dirty);
        let pill = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px(px(12.))
                .h(px(30.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .cursor_pointer()
                .child(label)
        };
        let mut head = row().gap(px(8.)).p(px(12.)).child(
            div().flex_1().min_w_0().child(match &v.renaming {
                Some(input) => div().child(Input::new(input)).into_any_element(),
                None => col()
                    .child(
                        div()
                            .id("Name version")
                            .cursor_pointer()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .truncate()
                            .child(title)
                            .when(version.is_some(), |d| {
                                d.on_click(cx.listener(|a, _, w, cx| a.begin_rename(w, cx)))
                            }),
                    )
                    .when(!facts.is_empty(), |c| {
                        c.child(
                            div()
                                .text_size(px(12.))
                                .text_color(tc().fg_faint)
                                .child(facts.join(", ")),
                        )
                    })
                    .into_any_element(),
            }),
        );
        if version.is_some() {
            head = head
                .child(
                    div()
                        .id("Version menu")
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(7.))
                        .cursor_pointer()
                        .hover(|s| s.bg(tc().hover))
                        .child(icon("Menu"))
                        .on_click(cx.listener(|a, _, _, cx| {
                            if let Some(v) = a.versions_mut() {
                                v.menu = !v.menu
                            }
                            cx.notify()
                        })),
                )
                .child(
                    pill("Restore version", "Restore")
                        .map(|d| {
                            if can_restore {
                                d.bg(tc().accent).text_color(tc().accent_fg)
                            } else {
                                d.bg(tc().press).text_color(tc().fg_faint)
                            }
                        })
                        .when(can_restore, |d| {
                            d.on_click(cx.listener(|a, _, w, cx| a.restore_version(w, cx)))
                        }),
                );
        }
        head = head.child(
            div()
                .id("Close versions")
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .cursor_pointer()
                .hover(|s| s.bg(tc().hover))
                .child(icon("X"))
                .on_click(cx.listener(|a, _, w, cx| a.close_versions(w, cx))),
        );
        // The timeline: oldest on the left, one tick a version, grouped by day.
        let mut timeline = div().flex().flex_wrap().items_end().gap(px(10.)).flex_1();
        let mut day = String::new();
        let mut group = row().gap(px(3.));
        let n = v.list.len();
        for k in 0..n {
            let i = n - 1 - k;
            let x = &v.list[i];
            let label = day_name(x.time);
            if label != day && !day.is_empty() {
                timeline = timeline.child(
                    col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(tc().fg_faint)
                                .child(day.clone()),
                        )
                        .child(group),
                );
                group = row().gap(px(3.));
            }
            day = label;
            let on = i == v.selected;
            group = group.child(
                div()
                    .id(("version-tick", i))
                    .w(px(if on { 4. } else { 3. }))
                    .h(px(if x.label.is_some() { 20. } else { 14. }))
                    .rounded(px(2.))
                    .cursor_pointer()
                    .bg(if on { tc().accent } else { tc().press })
                    .tooltip({
                        let tip = format!(
                            "{} at {}{}",
                            day_name(x.time),
                            time_of(x.time),
                            x.label
                                .as_ref()
                                .map(|l| format!(" · {l}"))
                                .unwrap_or_default()
                        );
                        move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |a, _, w, cx| a.step_version(i as isize, w, cx))),
            );
        }
        if n > 0 {
            timeline = timeline.child(
                col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(tc().fg_faint)
                            .child(day),
                    )
                    .child(group),
            );
        }
        let step = |id: &'static str, name: &'static str, to: isize| {
            div()
                .id(id)
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(tc().hover))
                .child(icon(name))
                .on_click(cx.listener(move |a, _, w, cx| a.step_version(to, w, cx)))
        };
        let i = v.selected as isize;
        let foot = row()
            .gap(px(8.))
            .p(px(12.))
            .border_t_1()
            .border_color(tc().line)
            .when(n > 0, |r| {
                r.child(step("Older version", "ArrowLeft", i + 1))
                    .child(timeline)
                    .child(step("Newer version", "ArrowRight", i - 1))
            })
            .when(dirty, |r| {
                r.child(spacer()).child(
                    pill("Save version", "Save version")
                        .bg(tc().field)
                        .on_click(cx.listener(|a, _, w, cx| a.save_version(w, cx))),
                )
            });
        let menu = v.menu.then(|| {
            let entry = |id: &'static str, label: String| {
                div()
                    .id(id)
                    .h(px(28.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(tc().field))
                    .child(label)
            };
            col()
                .absolute()
                .top(px(52.))
                .right(px(110.))
                .w(px(200.))
                .p(px(5.))
                .rounded(px(9.))
                .bg(tc().raised)
                .shadow_lg()
                .occlude()
                .child(
                    entry(
                        "Rename version",
                        if version.is_some_and(|x| x.label.is_some()) {
                            "Rename…".into()
                        } else {
                            "Name this version…".into()
                        },
                    )
                    .on_click(cx.listener(|a, _, w, cx| a.begin_rename(w, cx))),
                )
                .child(
                    entry("Open version copy", "Open as a copy".into())
                        .on_click(cx.listener(|a, _, w, cx| a.open_version_copy(w, cx))),
                )
                .child(div().h(px(1.)).my(px(4.)).bg(tc().selected))
                .child(
                    entry("Delete version", "Delete version".into())
                        .text_color(tc().danger)
                        .on_click(cx.listener(|a, _, w, cx| a.delete_version(w, cx))),
                )
        });
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(tc().scrim)
                .p(px(24.))
                .child(
                    col()
                        .size_full()
                        .relative()
                        .rounded(px(12.))
                        .bg(tc().raised)
                        .shadow_lg()
                        .overflow_hidden()
                        .child(div().flex_1().min_h_0().bg(tc().panel).child(canvas_area))
                        .child(
                            col()
                                .border_t_1()
                                .border_color(tc().line)
                                .child(head)
                                .child(foot),
                        )
                        .children(menu),
                ),
        )
    }

    // ── One paragraph's history

    /// Opens the history of the paragraph with Word id `id`, in place of the inspector.
    pub fn open_paragraph_history(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.word_path() else { return };
        let index = self.active;
        if !self.visible(w.viewport_size().width)[1] {
            self.prefs.panels[1] = true;
            self.save_preferences();
        }
        let Some(t) = self.tabs.get_mut(index).and_then(File::word_mut) else {
            return;
        };
        t.history.paragraph = Some(Paragraph {
            id: id.clone(),
            changes: None,
            index: 0,
            message: None,
            text: None,
        });
        let versions = list(&path);
        // Versions already read come from the cache; the rest are read away from the window.
        let known: Vec<Option<std::sync::Arc<HashMap<String, u64>>>> = versions
            .iter()
            .map(|v| t.history.hashes.get(&v.id))
            .collect();
        let task = cx.background_executor().spawn({
            let versions = versions.clone();
            async move {
                versions
                    .iter()
                    .zip(known)
                    .map(|(v, k)| {
                        k.unwrap_or_else(|| {
                            std::sync::Arc::new(
                                read(&path, &v.id)
                                    .map(|b| states_of(&b))
                                    .unwrap_or_default(),
                            )
                        })
                    })
                    .collect::<Vec<_>>()
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let all = task.await;
            let _ = this.update_in(cx, |a, w, cx| {
                let Some(t) = a.tabs.get_mut(index).and_then(File::word_mut) else {
                    return;
                };
                for (v, s) in versions.iter().zip(&all) {
                    t.history.hashes.put(v.id.clone(), s.clone());
                }
                let Some(p) = t.history.paragraph.as_mut().filter(|p| p.id == id) else {
                    return;
                };
                let states: Vec<Option<u64>> = all.iter().map(|s| s.get(&id).copied()).collect();
                p.changes = Some(fold(&versions, &states));
                p.index = 0;
                a.load_paragraph_text(w, cx);
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }

    pub fn close_paragraph_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) {
            t.history.paragraph = None;
        }
        self.focus.focus(w, cx);
        cx.notify()
    }

    /// Reads the picked version's text of the paragraph.
    fn load_paragraph_text(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {
        let Some(path) = self.word_path() else { return };
        let Some(p) = self
            .tabs
            .get_mut(self.active)
            .and_then(File::word_mut)
            .and_then(|t| t.history.paragraph.as_mut())
        else {
            return;
        };
        let Some(changes) = &p.changes else { return };
        let Some(change) = changes.iter().rev().nth(p.index) else {
            return;
        };
        if p.text
            .as_ref()
            .is_some_and(|(id, _)| id == &change.version.id)
        {
            return;
        }
        let text = read(&path, &change.version.id)
            .ok()
            .and_then(|b| para::paragraph_text(&b, &p.id).ok().flatten());
        p.text = Some((change.version.id.clone(), text));
    }

    fn pick_change(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self
            .tabs
            .get_mut(self.active)
            .and_then(File::word_mut)
            .and_then(|t| t.history.paragraph.as_mut())
        {
            let last = p.changes.as_ref().map_or(0, |c| c.len().saturating_sub(1));
            p.index = index.min(last);
            p.message = None;
        }
        self.load_paragraph_text(w, cx);
        cx.notify()
    }

    /// Puts back the paragraph as the picked version had it, as one undoable change.
    fn restore_paragraph(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.word_path() else { return };
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        let Some(p) = t.history.paragraph.as_ref() else {
            return;
        };
        let Some(change) = p.changes.as_ref().and_then(|c| c.iter().rev().nth(p.index)) else {
            return;
        };
        let id = p.id.clone();
        let message = match read(&path, &change.version.id) {
            Err(e) => Some(e),
            Ok(bytes) => {
                t.stamp();
                match t.doc.restore_paragraph(&bytes, &id) {
                    Ok(_) => None,
                    Err(para::RestoreError::NotInDocument) => {
                        Some("This paragraph isn’t in the document any more.".into())
                    }
                    Err(para::RestoreError::HasParts) => Some(
                        "It had a chart, diagram or video that changed since. Open the whole version from Version History instead.".into(),
                    ),
                    Err(para::RestoreError::NotInVersion) => {
                        Some("That version hasn’t got this paragraph.".into())
                    }
                }
            }
        };
        if let Some(p) = t.history.paragraph.as_mut() {
            p.message = message.clone();
        }
        if message.is_none() {
            self.focus.focus(w, cx);
        }
        self.text_input_changed(w, cx)
    }

    /// The paragraph's history card, in place of the inspector.
    pub(super) fn paragraph_history(&self, t: &Tab, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let p = t.history.paragraph.as_ref()?;
        let mut body = card("Paragraph history").relative().child(
            div().absolute().top(px(6.)).right(px(6.)).child(tool(
                "Close paragraph history",
                "X",
                cx,
            )),
        );
        match &p.changes {
            None => {
                body = body.child(
                    div()
                        .px(px(6.))
                        .text_color(tc().fg_faint)
                        .child("Reading versions…"),
                )
            }
            Some(changes) if changes.is_empty() => {
                body = body.child(
                    div()
                        .px(px(6.))
                        .text_color(tc().fg_faint)
                        .child("No saved version has this paragraph yet."),
                )
            }
            Some(changes) => {
                let n = changes.len();
                let change = &changes[n - 1 - p.index.min(n - 1)];
                let now_text = t.paragraph_text(&p.id).replace('\u{fffc}', "▫");
                let is_now = change.state.is_some() && change.state == t.live_hash(&p.id);
                let preview = match (&change.state, &p.text) {
                    (None, _) => div()
                        .text_color(tc().fg_faint)
                        .child("Not in this version."),
                    (_, Some((id, Some(was)))) if id == &change.version.id => {
                        let was = was.replace('\u{fffc}', "▫");
                        let mut runs = vec![];
                        for piece in word_diff(&was, &now_text) {
                            runs.push(match piece {
                                Piece::Same(s) => div().child(s),
                                // What comes back on restore, and what goes.
                                Piece::Was(s) => div().bg(rgba(0x3ecf8e40)).child(s),
                                Piece::Now(s) => {
                                    div().text_color(tc().danger).line_through().child(s)
                                }
                            })
                        }
                        div().flex().flex_wrap().children(runs)
                    }
                    (_, Some((_, None))) => div()
                        .text_color(tc().fg_faint)
                        .child("This version couldn’t be read."),
                    _ => div().text_color(tc().fg_faint).child("Reading…"),
                };
                let who = match &change.who {
                    Who::Before => "Before Writan first saved it".to_string(),
                    Who::App => "Changed in another app".to_string(),
                    w => w.name(),
                };
                let mut ticks = row().gap(px(3.)).flex_wrap();
                for k in 0..n {
                    let i = n - 1 - k;
                    let on = i == p.index;
                    ticks = ticks.child(
                        div()
                            .id(("change-tick", i))
                            .w(px(if on { 4. } else { 3. }))
                            .h(px(14.))
                            .rounded(px(2.))
                            .cursor_pointer()
                            .bg(if on { tc().accent } else { tc().press })
                            .on_click(cx.listener(move |a, _, w, cx| a.pick_change(i, w, cx))),
                    );
                }
                let can = change.state.is_some() && !is_now;
                body = body
                    .child(
                        div()
                            .mx(px(6.))
                            .p(px(8.))
                            .rounded(px(7.))
                            .bg(tc().field)
                            .max_h(px(240.))
                            .overflow_hidden()
                            .child(preview),
                    )
                    .child(
                        row()
                            .px(px(6.))
                            .gap(px(6.))
                            .text_size(px(12.))
                            .child(format!(
                                "{} at {}",
                                day_name(change.version.time),
                                time_of(change.version.time)
                            ))
                            .child(div().text_color(tc().fg_faint).child(who)),
                    )
                    .child(div().px(px(6.)).child(ticks))
                    .child(
                        row().px(px(6.)).child(spacer()).child(
                            div()
                                .id("Restore paragraph")
                                .px(px(12.))
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .rounded(px(7.))
                                .map(|d| {
                                    if can {
                                        d.bg(tc().accent)
                                            .text_color(tc().accent_fg)
                                            .cursor_pointer()
                                    } else {
                                        d.bg(tc().press).text_color(tc().fg_faint)
                                    }
                                })
                                .child("Restore")
                                .when(is_now, |d| {
                                    d.tooltip(|w, cx| {
                                        gpui_component::tooltip::Tooltip::new(
                                            "This is how the paragraph is now",
                                        )
                                        .build(w, cx)
                                    })
                                })
                                .when(can, |d| {
                                    d.on_click(
                                        cx.listener(|a, _, w, cx| a.restore_paragraph(w, cx)),
                                    )
                                }),
                        ),
                    );
            }
        }
        if let Some(msg) = &p.message {
            body = body.child(
                div()
                    .px(px(6.))
                    .text_size(px(12.))
                    .text_color(tc().danger)
                    .child(msg.clone()),
            );
        }
        Some(
            col()
                .id("paragraph-history")
                .w(px(272.))
                .h_full()
                .overflow_y_scroll()
                .py(px(8.))
                .pr(px(8.))
                .child(body),
        )
    }

    // ── Who last changed the paragraph under the pointer

    /// The pointer moved over the pages: hide the tip, and after 900 ms at
    /// rest show who last changed the paragraph there.
    pub fn rest_pointer(&mut self, x: f64, y: f64, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let history = self.prefs.history;
        let width: f64 = f32::from(self.bounds.size.width).into();
        let Some(t) = self.tabs.get_mut(index).and_then(File::word_mut) else {
            return;
        };
        if let Some(tip) = &t.history.tip {
            if (tip.x - x).hypot(tip.y - y) < 4. {
                return;
            }
            t.history.tip = None;
            cx.notify();
        }
        t.history.rest += 1;
        let Some(path) = t.path.clone().filter(|_| history) else {
            return;
        };
        let rest = t.history.rest;
        cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(REST_MS))
                .await;
            let _ = this.update_in(cx, |a, w, cx| {
                let menu_open = !a.menu.is_empty() || a.dialog.is_some();
                let Some(t) = a.tabs.get_mut(index).and_then(File::word_mut) else {
                    return;
                };
                if t.history.rest != rest || menu_open || t.menu.is_some() || t.hover.is_some() {
                    return;
                }
                let mut host = Host(w.text_system().clone());
                let Some(id) = t.paragraph_at(&mut host, x, y, width) else {
                    return;
                };
                let Some(live) = t.live_hash(&id) else { return };
                let versions = list(&path);
                let hashes = &mut t.history.hashes;
                let mut states = |v: &Version| {
                    hashes.get(&v.id).unwrap_or_else(|| {
                        let s = std::sync::Arc::new(
                            read(&path, &v.id)
                                .map(|b| states_of(&b))
                                .unwrap_or_default(),
                        );
                        hashes.put(v.id.clone(), s.clone());
                        s
                    })
                };
                if let Some(c) = last_change(&id, live, &t.history.seen, &versions, &mut states) {
                    t.history.tip = Some(Tip {
                        x,
                        y,
                        text: describe(&c),
                    });
                    cx.notify()
                }
            });
        })
        .detach()
    }

    /// The last-change tip, drawn over the pages.
    pub fn last_change_tip(&self, t: &Tab) -> Option<Div> {
        let tip = t.history.tip.as_ref()?;
        Some(
            div()
                .absolute()
                .left(px(tip.x as f32 + 12.))
                .top(px(tip.y as f32 + 16.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(rgb(0x2b2b30))
                .text_color(white())
                .text_size(px(12.))
                .child(tip.text.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn times_read_in_the_system_time_zone() {
        let now = now_ms();
        assert!(when_of(now).starts_with("today at "), "{}", when_of(now));
        assert_eq!(day_name(now - 86_400_000 * 400).split(' ').count(), 3);
        let at = time_of(now);
        let (h, m) = at.split_once(':').unwrap();
        assert!(h.parse::<u8>().unwrap() < 24 && m.len() == 2);
        // Whole minutes east of UTC, within a day.
        let offset = utc_offset((now / 1000) as i64);
        assert!(offset.abs() < 86_400);
    }

    fn version(id: &str, time: u64, source: &str) -> Version {
        Version {
            id: id.into(),
            hash: String::new(),
            time,
            size: 0,
            label: None,
            source: source.into(),
        }
    }

    #[test]
    fn changes_fold_to_the_versions_where_the_paragraph_changed() {
        // Newest first: the paragraph was 2 in the two newest, 1 before, absent first.
        let versions = [
            version("d", 4, "save"),
            version("c", 3, "save"),
            version("b", 2, "save"),
            version("a", 1, "original"),
        ];
        let states = [Some(2), Some(2), Some(1), None];
        let changes = fold(&versions, &states);
        let ids: Vec<&str> = changes.iter().map(|c| c.version.id.as_str()).collect();
        assert_eq!(ids, ["b", "c"]);
        assert_eq!(changes[0].state, Some(1));
    }

    #[test]
    fn the_last_change_says_who_and_when() {
        let versions = [version("b", 2_000, "save"), version("a", 1_000, "original")];
        let mut hashes: HashMap<&str, HashMap<String, u64>> = HashMap::new();
        hashes.insert("b", [("p".to_string(), 7)].into());
        hashes.insert("a", [("p".to_string(), 7)].into());
        let mut states = |v: &Version| std::sync::Arc::new(hashes[v.id.as_str()].clone());
        let seen = Seen::default();
        // Unchanged since the original.
        let c = last_change("p", 7, &seen, &versions, &mut states).unwrap();
        assert_eq!(c.who, Who::Before);
        assert_eq!(describe(&c), "Unchanged since before Writan first saved it");
        // Changed since the last save.
        let c = last_change("p", 8, &seen, &versions, &mut states).unwrap();
        assert_eq!((c.who.clone(), c.at), (Who::You, None));
        assert!(describe(&c).ends_with("not saved yet"));
        // Someone else changed it this session.
        let mut seen = Seen::default();
        seen.note(
            &[("p".into(), 7)],
            &[("p".into(), 9)],
            Who::Peer("Ann".into()),
        );
        let c = last_change("p", 9, &seen, &versions, &mut states).unwrap();
        assert_eq!(c.who, Who::Peer("Ann".into()));
    }

    #[test]
    fn the_cache_keeps_its_limit() {
        let mut h = Hashes::default();
        let big: HashMap<String, u64> = (0..60_000).map(|i| (i.to_string(), i)).collect();
        h.put("a".into(), big.clone().into());
        h.put("b".into(), big.into());
        assert!(h.len() <= MAX_HASHES);
        assert!(h.get("a").is_none() && h.get("b").is_some());
    }

    #[test]
    fn words_diff_as_main_does() {
        assert_eq!(
            word_diff("the old text", "the new text"),
            vec![
                Piece::Same("the ".into()),
                Piece::Was("old".into()),
                Piece::Now("new".into()),
                Piece::Same(" text".into()),
            ]
        );
    }

    #[test]
    fn paragraph_hashes_follow_saved_versions() {
        let mut v = WordView::blank();
        v.insert_text("first");
        v.enter();
        v.insert_text("second");
        let one = v.save().unwrap();
        let s1 = states_of(&one);
        assert_eq!(s1.len(), 2);
        let mut v = WordView::open(&one).unwrap();
        v.insert_text("changed ");
        let two = v.save().unwrap();
        let s2 = states_of(&two);
        let changed: Vec<_> = s1.iter().filter(|(k, h)| s2.get(*k) != Some(h)).collect();
        assert_eq!(changed.len(), 1);
    }
}

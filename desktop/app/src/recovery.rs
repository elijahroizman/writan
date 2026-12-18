// One atomically replaced file per dirty tab. Lock a separate file so that
// replacing a snapshot never opens a race with a second running instance.
// A Word tab writes its whole file once, then appends each pause's changes,
// the engine's journal, to `.journal` beside it, as main's recovery.ts does,
// instead of writing the whole file again. The journal starts with the hash
// of the file it follows, so a journal left from an older copy is never
// replayed onto a newer one.
//
// The model is serialized on the UI thread, which owns it. The writes and
// their fsyncs run on a background thread, one round at a time, in order.
use crate::{App, Context, File, Model, Window, Workspace, storage};
use anyhow::{Result, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

/// Write the whole file again after this many appended changes, or bytes.
const JOURNAL_OPS: usize = 64;
const JOURNAL_BYTES: usize = 512 * 1024;

struct Snapshot {
    path: PathBuf,
    lock: fs::File,
    /// Held while the copy is written or removed, so a background write
    /// never lands in a folder being removed.
    io: std::sync::Arc<std::sync::Mutex<()>>,
}
impl Snapshot {
    fn create(root: &Path, name: &str) -> Result<Self> {
        ensure!(
            Path::new(name).file_name() == Some(name.as_ref()) && name != ".lock",
            "Invalid name"
        );
        fs::create_dir_all(root)?;
        let folder = tempfile::Builder::new()
            .prefix("pending-")
            .tempdir_in(root)?;
        let lock = fs::File::create_new(folder.path().join(".lock"))?;
        lock.try_lock()?;
        Ok(Self {
            path: folder.keep().join(name),
            lock,
            io: Default::default(),
        })
    }
    #[cfg(test)]
    fn write(&self, bytes: &[u8]) -> Result<()> {
        Steps::new(self, vec![Step::Whole(bytes.to_vec())]).run()
    }
    fn journal(&self) -> PathBuf {
        journal_of(&self.path)
    }
    /// The changes to replay onto the file, when its journal follows it.
    fn changes(&self, bytes: &[u8]) -> Vec<serde_json::Value> {
        let Ok(text) = fs::read_to_string(self.journal()) else {
            return vec![];
        };
        let mut lines = text.lines();
        if lines.next() != Some(blake3::hash(bytes).to_hex().as_str()) {
            return vec![];
        }
        // A line cut short by a crash ends the journal.
        lines.map_while(|l| serde_json::from_str(l).ok()).collect()
    }
    fn remove(self) -> Result<()> {
        let _io = self.io.lock().unwrap_or_else(|e| e.into_inner());
        let dir = self.path.parent().unwrap();
        if self.path.try_exists()? {
            fs::remove_file(&self.path)?
        }
        if self.journal().try_exists()? {
            fs::remove_file(self.journal())?
        }
        drop(self.lock);
        fs::remove_file(dir.join(".lock"))?;
        fs::remove_dir(dir)?;
        Ok(())
    }
}
fn journal_of(copy: &Path) -> PathBuf {
    copy.with_file_name(".journal")
}

/// One write to a recovery copy.
enum Step {
    /// The whole file.
    Whole(Vec<u8>),
    /// A new journal after the file that hashes so.
    Journal(blake3::Hash),
    /// A line added to the journal.
    Append(String),
}
/// A tab's writes for one checkpoint, run in order off the UI thread.
pub(crate) struct Steps {
    copy: PathBuf,
    io: std::sync::Arc<std::sync::Mutex<()>>,
    steps: Vec<Step>,
}
impl Steps {
    fn new(snapshot: &Snapshot, steps: Vec<Step>) -> Self {
        Self {
            copy: snapshot.path.clone(),
            io: snapshot.io.clone(),
            steps,
        }
    }
    pub(crate) fn run(self) -> Result<()> {
        let _io = self.io.lock().unwrap_or_else(|e| e.into_inner());
        let dir = self.copy.parent().unwrap();
        // Removed meanwhile: the tab was saved or closed.
        if !dir.try_exists()? {
            return Ok(());
        }
        for step in self.steps {
            match step {
                Step::Whole(bytes) => {
                    let mut tmp = tempfile::Builder::new()
                        .prefix(".partial-")
                        .tempfile_in(dir)?;
                    tmp.write_all(&bytes)?;
                    tmp.as_file().sync_all()?;
                    tmp.persist(&self.copy)?;
                }
                Step::Journal(hash) => {
                    let mut tmp = tempfile::Builder::new()
                        .prefix(".partial-")
                        .tempfile_in(dir)?;
                    writeln!(tmp, "{}", hash.to_hex())?;
                    tmp.as_file().sync_all()?;
                    tmp.persist(journal_of(&self.copy))?;
                }
                Step::Append(line) => {
                    let mut f = fs::File::options()
                        .append(true)
                        .open(journal_of(&self.copy))?;
                    f.write_all(format!("{line}\n").as_bytes())?;
                    f.sync_data()?;
                }
            }
        }
        Ok(())
    }
}

fn pending(root: &Path) -> Result<Vec<Snapshot>> {
    let mut out = vec![];
    if !root.try_exists()? {
        return Ok(out);
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir()
            || !entry.file_name().to_string_lossy().starts_with("pending-")
        {
            continue;
        }
        let dir = entry.path();
        let Ok(lock) = fs::File::options()
            .read(true)
            .write(true)
            .open(dir.join(".lock"))
        else {
            continue;
        };
        if lock.try_lock().is_err() {
            continue;
        }
        for file in fs::read_dir(dir)? {
            let file = file?;
            if file.file_type()?.is_file()
                && file.file_name() != ".lock"
                && file.path().extension().is_some()
            {
                out.push(Snapshot {
                    path: file.path(),
                    lock,
                    io: Default::default(),
                });
                break;
            }
        }
    }
    Ok(out)
}

#[derive(Default)]
pub struct Draft {
    file: Option<Snapshot>,
    recovered: bool,
    revision: Option<Revision>,
    journal: Journal,
    pub(crate) autosave: crate::ui::autosave::Track,
}
impl Draft {
    /// Forgets the recovery copy. Autosave's last result stays on show.
    fn clear(&mut self) -> Result<()> {
        let autosave = std::mem::take(&mut self.autosave);
        let draft = std::mem::replace(
            self,
            Draft {
                autosave,
                ..Draft::default()
            },
        );
        if let Some(snapshot) = draft.file {
            snapshot.remove()?
        }
        Ok(())
    }
}
/// What a Word tab's journal holds since its file was last written whole.
#[derive(Default)]
struct Journal {
    ops: usize,
    bytes: usize,
    /// The Excel links when the file was written; they aren't in the engine's journal.
    links: Option<blake3::Hash>,
    /// An append failed after the engine handed its changes over: write the file whole.
    broken: bool,
}
/// Tells a tab's edits apart. Equal revisions mean the same contents.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Revision {
    Office(u64),
    Deck([u64; 5]),
    Source(u64),
    Picture(u64),
}
fn root() -> Result<PathBuf> {
    Ok(storage::profile()
        .ok_or_else(|| anyhow::anyhow!("Missing application data directory"))?
        .join("recovery"))
}
impl File {
    fn draft(&self) -> &Draft {
        match self {
            File::Word(t) => &t.draft,
            File::Other(n) => &n.draft,
        }
    }
    fn draft_mut(&mut self) -> &mut Draft {
        match self {
            File::Word(t) => &mut t.draft,
            File::Other(n) => &mut n.draft,
        }
    }
    pub fn autosave(&self) -> &crate::ui::autosave::Track {
        &self.draft().autosave
    }
    pub fn autosave_mut(&mut self) -> &mut crate::ui::autosave::Track {
        &mut self.draft_mut().autosave
    }
    pub fn require_save_as(&mut self) {
        self.draft_mut().recovered = true;
    }
    pub fn recovered(&self) -> bool {
        self.draft().recovered
    }
    pub fn clear_snapshot(&mut self) -> Result<()> {
        self.draft_mut().clear()
    }
    pub(crate) fn revision(&self, _cx: &App) -> Revision {
        match self {
            File::Word(t) => Revision::Office(t.doc.revision()),
            File::Other(n) => match &n.model {
                Model::Sheet(v) => Revision::Office(v.revision()),
                Model::Slides(v) => Revision::Deck(v.versions()),
                // Counted, not hashed: this runs at every frame.
                Model::Source { edits, .. } => Revision::Source(edits.get()),
                Model::Picture(p) => Revision::Picture(p.revision),
            },
        }
    }
    /// The tab's recovery copy brought up to date: what to write, which the
    /// caller runs off the UI thread. Serializing stays here, with the model.
    pub(crate) fn checkpoint(&mut self, cx: &App) -> Result<Option<Steps>> {
        if let File::Word(t) = self {
            return checkpoint_word(t, &root()?);
        }
        if !self.dirty(cx) {
            self.clear_snapshot()?;
            return Ok(None);
        }
        let revision = self.revision(cx);
        if self.draft().revision.as_ref() == Some(&revision) {
            return Ok(None);
        }
        let bytes = self.committed_bytes(cx)?;
        if self.draft().file.is_none() {
            let snapshot = Snapshot::create(&root()?, self.name())?;
            self.draft_mut().file = Some(snapshot)
        }
        let snapshot = self.draft().file.as_ref().unwrap();
        let steps = Steps::new(snapshot, vec![Step::Whole(bytes)]);
        self.draft_mut().revision = Some(revision);
        Ok(Some(steps))
    }
    /// A background write of the copy at `copy` failed: the next checkpoint
    /// writes the whole file again. Answers whether the tab still keeps that copy.
    fn checkpoint_failed(&mut self, copy: &Path) -> bool {
        let draft = self.draft_mut();
        if draft.file.as_ref().is_none_or(|f| f.path != copy) {
            return false;
        }
        draft.revision = None;
        draft.journal.broken = true;
        true
    }
}
/// A Word tab's checkpoint: its changes since the last one go into the
/// journal, or the whole file is written when there is no journal to add to.
pub(crate) fn checkpoint_word(t: &mut crate::document::Tab, root: &Path) -> Result<Option<Steps>> {
    use office_engine::collab::JournalTake;
    if !(t.doc.is_dirty() || t.draft.recovered) {
        t.draft.clear()?;
        return Ok(None);
    }
    let revision = Revision::Office(t.doc.revision());
    if t.draft.revision.as_ref() == Some(&revision) {
        return Ok(None);
    }
    let links = t.links.digest();
    let j = &mut t.draft.journal;
    if let Some(snapshot) = &t.draft.file
        && !j.broken
        && j.links == Some(links)
    {
        match t.doc.recovery_take() {
            JournalTake::Empty => {
                t.draft.revision = Some(revision);
                return Ok(None);
            }
            JournalTake::Delta(op) => {
                let line = op.to_string();
                if j.ops < JOURNAL_OPS && j.bytes + line.len() <= JOURNAL_BYTES {
                    j.ops += 1;
                    j.bytes += line.len();
                    t.draft.revision = Some(revision);
                    return Ok(Some(Steps::new(snapshot, vec![Step::Append(line)])));
                }
            }
            JournalTake::Invalidated => {}
        }
    }
    // The whole file, and a new journal after it.
    t.doc.recovery_start();
    let bytes = t.bytes()?;
    if t.draft.file.is_none() {
        t.draft.file = Some(Snapshot::create(root, &t.name)?);
    }
    let snapshot = t.draft.file.as_ref().unwrap();
    let hash = blake3::hash(&bytes);
    let steps = Steps::new(snapshot, vec![Step::Whole(bytes), Step::Journal(hash)]);
    t.draft.journal = Journal {
        links: Some(links),
        ..Journal::default()
    };
    t.draft.revision = Some(revision);
    Ok(Some(steps))
}

/// Replays a Word snapshot's journal onto the tab opened from it.
fn replay(t: &mut crate::document::Tab, snapshot: &Snapshot) -> Result<Journal> {
    let bytes = fs::read(&snapshot.path)?;
    let changes = snapshot.changes(&bytes);
    for op in &changes {
        if !t.doc.recovery_apply(op) {
            break;
        }
    }
    // The next checkpoint writes the file whole, with a journal that follows it.
    Ok(Journal {
        broken: true,
        ..Journal::default()
    })
}

/// A recovered file that opened later, as a locked PDF does after its
/// password: it keeps its recovery copy and needs Save As, as `recover` does.
pub(crate) fn adopt(file: &mut File, path: &Path, cx: &App) -> bool {
    let (Ok(root), Some(dir)) = (root(), path.parent()) else {
        return false;
    };
    if !path.starts_with(&root) {
        return false;
    }
    let Ok(lock) = fs::File::options()
        .read(true)
        .write(true)
        .open(dir.join(".lock"))
    else {
        return false;
    };
    if lock.try_lock().is_err() {
        return false;
    }
    match file {
        File::Word(t) => t.path = None,
        File::Other(t) => t.path = None,
    }
    *file.draft_mut() = Draft {
        file: Some(Snapshot {
            path: path.to_owned(),
            lock,
            io: Default::default(),
        }),
        recovered: true,
        revision: Some(file.revision(cx)),
        // Only Word tabs keep a journal; a locked PDF is written whole.
        journal: Journal::default(),
        autosave: Default::default(),
    };
    true
}

impl Workspace {
    pub fn recover(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let mut count = 0;
        let mut errors = vec![];
        for snapshot in pending(&root()?)? {
            let name = snapshot.path.file_name().unwrap().to_string_lossy();
            let mut file = match File::open(Some(&snapshot.path), &name, w, cx) {
                Ok(file) => file,
                Err(e) => {
                    errors.push(format!("{name} · {e}"));
                    continue;
                }
            };
            // Require Save As. The original could have been edited elsewhere.
            match &mut file {
                File::Word(t) => t.path = None,
                File::Other(t) => t.path = None,
            }
            let mut journal = Journal::default();
            if let File::Word(t) = &mut file {
                journal = replay(t, &snapshot)?;
            }
            *file.draft_mut() = Draft {
                file: Some(snapshot),
                recovered: true,
                revision: Some(file.revision(cx)),
                journal,
                autosave: Default::default(),
            };
            self.show(file, w, cx);
            count += 1
        }
        if count > 0 {
            let kind = if count == 1 { "file" } else { "files" };
            self.status = format!("Recovered {count} unsaved {kind} · Save As to keep a copy")
        }
        ensure!(errors.is_empty(), "Could not reopen {}", errors.join(", "));
        Ok(())
    }
    pub fn clear_clean_snapshots(&mut self, cx: &mut Context<Self>) -> bool {
        for t in &mut self.tabs {
            if t.dirty(cx) {
                return false;
            }
            if let Err(error) = t.clear_snapshot() {
                self.status = format!("Could not clear recovery file · {error}");
                cx.notify();
                return false;
            }
        }
        true
    }
    pub fn schedule_recovery(&mut self, cx: &mut Context<Self>) {
        if self.checkpoint_pending {
            return;
        }
        if !self.tabs.iter().any(|t| {
            if t.dirty(cx) {
                t.draft().revision.as_ref() != Some(&t.revision(cx))
            } else {
                t.draft().file.is_some()
            }
        }) {
            return;
        }
        self.checkpoint_pending = true;
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let Ok(writes) = weak.update(cx, |a, cx| {
                let mut writes = vec![];
                for t in &mut a.tabs {
                    match t.checkpoint(cx) {
                        Ok(Some(steps)) => writes.push((t.id(), steps)),
                        Ok(None) => {}
                        Err(error) => {
                            a.status = format!("Recovery failed for {} · {error}", t.name());
                            cx.notify()
                        }
                    }
                }
                writes
            }) else {
                return;
            };
            // One round at a time: the next waits for this one's writes.
            let failed = cx
                .background_executor()
                .spawn(async move {
                    writes
                        .into_iter()
                        .filter_map(|(id, steps)| {
                            let copy = steps.copy.clone();
                            steps.run().err().map(|e| (id, copy, e))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = weak.update(cx, |a, cx| {
                for (id, copy, error) in failed {
                    if let Some(t) = a.tab_mut(id)
                        && t.checkpoint_failed(&copy)
                    {
                        a.status = format!("Recovery failed for {} · {error}", t.name());
                        cx.notify()
                    }
                }
                a.checkpoint_pending = false;
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(steps: Option<Steps>) -> Result<()> {
        steps.map_or(Ok(()), Steps::run)
    }
    #[test]
    fn only_abandoned_snapshots_reopen() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        assert!(Snapshot::create(root, "../file.txt").is_err());
        let first = Snapshot::create(root, "draft.txt")?;
        first.write(b"old")?;
        first.write(b"new")?;
        let second = Snapshot::create(root, "draft.txt")?;
        second.write(b"also unsaved")?;
        assert!(pending(root)?.is_empty());
        drop(first);
        let mut found = pending(root)?;
        assert_eq!(found.len(), 1);
        assert_eq!(fs::read(&found[0].path)?, b"new");
        found.pop().unwrap().remove()?;
        second.remove()?;
        assert!(pending(root)?.is_empty());
        Ok(())
    }

    #[test]
    fn a_word_tab_appends_its_changes_and_recovers_them() -> Result<()> {
        use crate::document::Tab;
        use office_core::model::blocks_text;
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut t = Tab::blank();
        t.doc.insert_text("First ");
        run(checkpoint_word(&mut t, root)?)?;
        let path = t.draft.file.as_ref().unwrap().path.clone();
        let whole = fs::read(&path)?;
        t.doc.insert_text("second ");
        run(checkpoint_word(&mut t, root)?)?;
        t.doc.insert_text("third");
        run(checkpoint_word(&mut t, root)?)?;
        // The file stays as it was; the changes went into the journal.
        assert_eq!(fs::read(&path)?, whole);
        assert_eq!(t.draft.journal.ops, 2);
        let want = blocks_text(t.doc.body());
        assert!(want.contains("First second third"));

        // The app stops: its lock goes with it, and the next run finds the copy.
        drop(t.draft.file.take());
        let snapshot = pending(root)?.pop().unwrap();
        let mut back = Tab::open(&snapshot.path)?;
        replay(&mut back, &snapshot)?;
        assert_eq!(blocks_text(back.doc.body()), want);

        // A journal that follows an older copy of the file is never replayed.
        snapshot.write(&whole[..whole.len() - 1])?;
        assert!(snapshot.changes(&fs::read(&snapshot.path)?).is_empty());
        snapshot.write(&whole)?;
        assert_eq!(snapshot.changes(&whole).len(), 2);

        // Saved again, the copy and its journal go.
        let mut back = Tab::open(&snapshot.path)?;
        back.draft.file = Some(snapshot);
        back.draft.clear()?;
        assert!(pending(root)?.is_empty());
        Ok(())
    }

    /// Every real Word file in tests/stress/samples that opens: edits, an
    /// equation, a crash copy with its journal, recovery, and a save that
    /// reopens with the same text.
    #[test]
    fn real_documents_recover_and_round_trip() -> Result<()> {
        use crate::document::Tab;
        use office_core::model::blocks_text;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/stress/samples");
        let mut opened = 0;
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_none_or(|e| e != "docx") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            // Broken, encrypted and renamed files refuse to open; none may panic.
            let Ok(mut t) = Tab::open(&path) else {
                continue;
            };
            opened += 1;
            let temp = tempfile::tempdir()?;
            let root = temp.path();
            t.finish_progressive(&mut office_engine::measure::FixedMeasurer::default());
            t.doc.insert_text("Recovered edit ");
            run(checkpoint_word(&mut t, root)?)?;
            let spec = crate::word_commands::Spec {
                latex: "x^2+1".into(),
                display: false,
                font_size_pt: 11.,
                color: "#C00000".into(),
            };
            let _ = crate::word_commands::equation(&mut t.doc, &spec, false);
            t.doc.insert_text(" and more");
            run(checkpoint_word(&mut t, root)?)?;
            let want = blocks_text(t.doc.body());
            assert!(want.contains("Recovered edit"), "{name}");
            let saved = t.bytes()?;

            drop(t.draft.file.take());
            let snapshot = pending(root)?.pop().unwrap();
            let mut back = Tab::open(&snapshot.path)?;
            replay(&mut back, &snapshot)?;
            assert_eq!(blocks_text(back.doc.body()), want, "{name} recovered");
            snapshot.remove()?;

            let again = Tab::from_bytes(Path::new(&name), saved.into())?;
            assert_eq!(blocks_text(again.doc.body()), want, "{name} saved");
        }
        assert!(opened >= 10, "only {opened} samples opened");
        Ok(())
    }

    #[test]
    fn many_changes_write_the_word_file_whole_again() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut t = crate::document::Tab::blank();
        t.doc.insert_text("a");
        run(checkpoint_word(&mut t, temp.path())?)?;
        for _ in 0..JOURNAL_OPS {
            t.doc.insert_text("b");
            run(checkpoint_word(&mut t, temp.path())?)?;
        }
        assert_eq!(t.draft.journal.ops, JOURNAL_OPS);
        t.doc.insert_text("c");
        run(checkpoint_word(&mut t, temp.path())?)?;
        assert_eq!(t.draft.journal.ops, 0);
        let snapshot = t.draft.file.as_ref().unwrap();
        let bytes = fs::read(&snapshot.path)?;
        assert!(snapshot.changes(&bytes).is_empty());
        let back = crate::document::Tab::open(&snapshot.path)?;
        assert!(
            office_core::model::blocks_text(back.doc.body())
                .ends_with(&format!("a{}c", "b".repeat(JOURNAL_OPS)))
        );
        Ok(())
    }
}

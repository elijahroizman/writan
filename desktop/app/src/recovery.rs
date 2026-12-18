// One atomically replaced file per dirty tab. Lock a separate file so that
// replacing a snapshot never opens a race with a second running instance.
use crate::{App, Context, File, Model, Window, Workspace, storage};
use anyhow::{Result, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

struct Snapshot {
    path: PathBuf,
    lock: fs::File,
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
        })
    }
    fn write(&self, bytes: &[u8]) -> Result<()> {
        let mut tmp = tempfile::Builder::new()
            .prefix(".partial-")
            .tempfile_in(self.path.parent().unwrap())?;
        tmp.write_all(bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        Ok(())
    }
    fn remove(self) -> Result<()> {
        let dir = self.path.parent().unwrap();
        if self.path.try_exists()? {
            fs::remove_file(&self.path)?
        }
        drop(self.lock);
        fs::remove_file(dir.join(".lock"))?;
        fs::remove_dir(dir)?;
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
}
#[derive(PartialEq)]
pub(crate) enum Revision {
    Office(u64),
    Deck([u64; 5]),
    Source(blake3::Hash),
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
    pub fn require_save_as(&mut self) {
        self.draft_mut().recovered = true;
    }
    pub fn recovered(&self) -> bool {
        self.draft().recovered
    }
    pub fn clear_snapshot(&mut self) -> Result<()> {
        let draft = std::mem::take(self.draft_mut());
        if let Some(snapshot) = draft.file {
            snapshot.remove()?
        }
        Ok(())
    }
    pub(crate) fn revision(&self, cx: &App) -> Revision {
        match self {
            File::Word(t) => Revision::Office(t.doc.revision()),
            File::Other(n) => match &n.model {
                Model::Sheet(v) => Revision::Office(v.revision()),
                Model::Slides(v) => Revision::Deck(v.versions()),
                Model::Source { state, .. } => {
                    Revision::Source(blake3::hash(state.read(cx).value().as_bytes()))
                }
                Model::Picture(p) => Revision::Picture(p.revision),
            },
        }
    }
    pub fn checkpoint(&mut self, cx: &App) -> Result<()> {
        if !self.dirty(cx) {
            return self.clear_snapshot();
        }
        let revision = self.revision(cx);
        if self.draft().revision.as_ref() == Some(&revision) {
            return Ok(());
        }
        let bytes = self.bytes(cx)?;
        if self.draft().file.is_none() {
            let snapshot = Snapshot::create(&root()?, self.name())?;
            self.draft_mut().file = Some(snapshot)
        }
        self.draft().file.as_ref().unwrap().write(&bytes)?;
        self.draft_mut().revision = Some(revision);
        Ok(())
    }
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
        }),
        recovered: true,
        revision: Some(file.revision(cx)),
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
            *file.draft_mut() = Draft {
                file: Some(snapshot),
                recovered: true,
                revision: Some(file.revision(cx)),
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
            let _ = weak.update(cx, |a, cx| {
                for t in &mut a.tabs {
                    if let Err(error) = t.checkpoint(cx) {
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
}

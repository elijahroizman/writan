//! Reading, listing and saving files, the same for the app's own disk and for a server's.

use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PathInfo {
    pub exists: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: u64,
}

/// Whether two paths lead to one file: through a link, a hard link, or another way of writing the
/// name. Paths that don't lead to a file don't.
pub fn same_file(a: impl AsRef<Path>, b: impl AsRef<Path>) -> bool {
    same_file::is_same_file(a, b).unwrap_or(false)
}

/// What `path` is. One that isn't there or can't be looked at counts as missing.
pub fn info_of(path: impl AsRef<Path>) -> PathInfo {
    match fs::metadata(path) {
        Ok(meta) => PathInfo {
            exists: true,
            is_dir: meta.is_dir(),
            size: meta.len(),
            modified_ms: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
        },
        Err(_) => PathInfo::default(),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

/// Folders a document app has no business listing: hidden ones, version control, dependencies.
fn skipped(name: &str) -> bool {
    name.starts_with('.') || never_listed(name)
}

/// Whether the system keeps `entry` out of its own file manager: on Windows, `desktop.ini`, the
/// "My Music" link in Documents that nobody may open, and the `~$` file beside a document open in
/// Word.
fn marked_hidden(entry: &fs::DirEntry) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 2;
        // Already read with the folder.
        entry
            .metadata()
            .is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
    }
    #[cfg(not(windows))]
    {
        let _ = entry;
        false
    }
}

/// The ones left out also when someone asks for hidden files.
fn never_listed(name: &str) -> bool {
    matches!(
        name,
        "node_modules" | "__pycache__" | "target" | "$RECYCLE.BIN" | "System Volume Information"
    )
}

/// A folder's contents: subfolders first, then files, each by name. With `hidden`, also the ones
/// whose names start with a dot or that Windows hides.
pub fn list_dir_sync(path: &str, hidden: bool) -> Result<Vec<DirEntry>, String> {
    let mut entries: Vec<DirEntry> = fs::read_dir(path)
        .map_err(|e| format!("Couldn't open the folder “{}”: {e}", display_name(path)))?
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name();
            let name_cow = file_name.to_string_lossy();
            if never_listed(&name_cow)
                || (!hidden && (name_cow.starts_with('.') || marked_hidden(&entry)))
            {
                return None;
            }
            // Check dirent file_type first to avoid an extra stat() syscall per entry;
            // only stat symlinks (or unknown types) so symlinked folders still open like folders.
            let is_dir = match entry.file_type() {
                Ok(ft) if !ft.is_symlink() => ft.is_dir(),
                _ => fs::metadata(entry.path())
                    .map(|m| m.is_dir())
                    .unwrap_or(false),
            };
            Some(DirEntry {
                path: entry.path().to_string_lossy().into_owned(),
                name: name_cow.into_owned(),
                is_dir,
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
    Ok(entries)
}

#[inline]
fn extension_matches(name: &str, extensions: &[String]) -> bool {
    let Some(ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    if ext.is_ascii() {
        extensions.iter().any(|want| ext.eq_ignore_ascii_case(want))
    } else {
        extensions.contains(&ext.to_lowercase())
    }
}

pub fn walk_dir_sync(root: &str, extensions: &[String], limit: usize) -> Vec<String> {
    walk_dir_where(root, extensions, limit, |_| false)
}

/// `walk_dir_sync` that doesn't go into the folders `skip` names.
pub fn walk_dir_where(
    root: &str,
    extensions: &[String],
    limit: usize,
    skip: impl Fn(&Path) -> bool,
) -> Vec<String> {
    let extensions: Vec<String> = extensions.iter().map(|e| e.to_lowercase()).collect();
    let mut out = Vec::new();
    let mut stack = vec![(PathBuf::from(root), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs = Vec::new();
        for entry in read.flatten() {
            let file_name = entry.file_name();
            let name = file_name.to_string_lossy();
            if skipped(&name) || marked_hidden(&entry) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < 20 && !skip(&entry.path()) {
                    subdirs.push(entry.path());
                }
            } else if extension_matches(&name, &extensions) {
                out.push(entry.path().to_string_lossy().into_owned());
                if out.len() >= limit {
                    return out;
                }
            }
        }
        subdirs.sort();
        stack.extend(subdirs.into_iter().rev().map(|d| (d, depth + 1)));
    }
    out
}

/// A document found by `documents_sync`.
#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub path: String,
    /// 0 when it isn't known.
    pub modified_ms: u64,
}

/// How long `documents_sync` looks.
const LOOK: Duration = Duration::from_secs(3);

/// What only a folder of software has: a project, a build's output or an installed toolchain. Not
/// `.git` or a `Makefile`, which someone's notes or thesis can have too.
fn marks_software(name: &str) -> bool {
    matches!(
        name,
        "CACHEDIR.TAG"
            | "CMakeCache.txt"
            | "CMakeLists.txt"
            | "Cargo.toml"
            | "Directory.Build.props"
            | "Gemfile"
            | "build.gradle"
            | "build.gradle.kts"
            | "composer.json"
            | "go.mod"
            | "package.json"
            | "pom.xml"
            | "pyproject.toml"
            | "pyvenv.cfg"
            | "setup.py"
            | "texmf-dist"
    ) || [".csproj", ".sln", ".uproject", ".xcodeproj"]
        .iter()
        .any(|end| name.ends_with(end))
}

/// The files under `root` with one of `extensions` that a person may want to read, for opening one
/// from another computer. It leaves out the folders of software under `root`, whose readmes and
/// test files would bury everything else. `root` itself was chosen, so it may be one.
///
/// The folders nearest to `root` come first, since it stops after `limit` files or `LOOK`. `hides`
/// names folders to leave out, and `reach` says whether what a link leads to may be known. Links to
/// folders are followed only right in `root`.
pub fn documents_sync(
    root: &Path,
    extensions: &[String],
    limit: usize,
    hides: impl Fn(&Path) -> bool,
    reach: impl Fn(&Path) -> bool,
) -> Vec<Document> {
    let start = Instant::now();
    let extensions: Vec<String> = extensions.iter().map(|e| e.to_lowercase()).collect();
    let mut out = Vec::new();
    let mut queue = VecDeque::from([(root.to_path_buf(), 0usize)]);
    while let Some((dir, depth)) = queue.pop_front() {
        if start.elapsed() > LOOK {
            break;
        }
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut folders = Vec::new();
        let mut files = Vec::new();
        let mut software = false;
        for entry in read.flatten() {
            let file_name = entry.file_name();
            let name = file_name.to_string_lossy();
            if depth > 0 && marks_software(&name) {
                software = true;
                break;
            }
            if skipped(&name) || marked_hidden(&entry) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            // `~/Documents` is often a link to another disk. Only links in `root` itself are
            // followed, so a link can't lead around in circles.
            let linked = depth == 0 && kind.is_symlink() && path.is_dir() && reach(&path);
            if kind.is_dir() || linked {
                if depth < 20 && !hides(&path) {
                    folders.push(path);
                }
            } else if extension_matches(&name, &extensions) && (!kind.is_symlink() || reach(&path))
            {
                files.push(entry);
            }
        }
        if software {
            continue;
        }
        for file in files {
            if out.len() == limit {
                return out;
            }
            let path = file.path();
            let info = info_of(&path);
            if info.exists && !info.is_dir {
                out.push(Document {
                    path: path.to_string_lossy().into_owned(),
                    modified_ms: info.modified_ms,
                });
            }
        }
        folders.sort();
        queue.extend(folders.into_iter().map(|d| (d, depth + 1)));
    }
    out
}

/// "file2" before "file10", ignoring case, with zero heap allocations.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        let (x, y) = (ab[i], bb[j]);
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let i_start = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let j_start = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let mut ta = &ab[i_start..i];
            while let Some((&b'0', rest)) = ta.split_first() {
                ta = rest;
            }
            let mut tb = &bb[j_start..j];
            while let Some((&b'0', rest)) = tb.split_first() {
                tb = rest;
            }
            let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else if x < 0x80 && y < 0x80 {
            let ord = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        } else {
            let ca = a[i..].chars().next().unwrap();
            let cb = b[j..].chars().next().unwrap();
            let ord = ca.to_lowercase().cmp(cb.to_lowercase());
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            i += ca.len_utf8();
            j += cb.len_utf8();
        }
    }
    (ab.len() - i).cmp(&(bb.len() - j))
}

#[cfg(test)]
fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    atomic_write_with(path, false, |file| file.write_all(bytes), || Ok(()))
}

fn new_temp_in(dir: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    let builder = tempfile::Builder::new();
    // Match ordinary new-file creation: the kernel applies the process umask.
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::PermissionsExt;
        let mut builder = builder;
        builder.permissions(fs::Permissions::from_mode(0o666));
        builder
    };
    builder.tempfile_in(dir)
}

fn sync_dir(dir: &Path) {
    // So the rename itself survives a power cut.
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// A file's size, times and place on its disk, as text: different when anything saved it since.
/// `None` when it can't be looked at.
pub fn stamp_text(path: &Path) -> Option<String> {
    fs::metadata(path).ok().map(|m| stamp_of(&m))
}

pub fn stamp_of(meta: &fs::Metadata) -> String {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!(
            "{}-{modified}-{}.{}-{}",
            meta.len(),
            meta.ctime(),
            meta.ctime_nsec(),
            meta.ino()
        )
    }
    #[cfg(not(unix))]
    format!("{}-{modified}", meta.len())
}

/// `path` for what calls Windows without the standard library, as `tempfile` does: past about 260
/// characters Windows takes only one that starts with `\\?\`, and says the folder isn't there.
#[cfg(windows)]
fn any_length(path: &Path) -> PathBuf {
    // Short enough, also with a temporary file's name.
    if path.as_os_str().len() < 240 {
        return path.to_path_buf();
    }
    match (fs::canonicalize(parent_dir(path)), path.file_name()) {
        (Ok(dir), Some(name)) => dir.join(name),
        _ => path.to_path_buf(),
    }
}

#[cfg(not(windows))]
fn any_length(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// Keeps the file's owner and group when this account may, as root saving someone else's file.
#[cfg(unix)]
fn keep_owner(tmp: &fs::File, meta: &fs::Metadata) {
    use std::os::unix::fs::{fchown, MetadataExt};
    let Ok(new) = tmp.metadata() else { return };
    if new.uid() != meta.uid() || new.gid() != meta.gid() {
        let all = fchown(tmp, Some(meta.uid()), Some(meta.gid()));
        if all.is_err() {
            let _ = fchown(tmp, None, Some(meta.gid()));
        }
    }
}

/// Writes a temporary file beside `path` with `write`, and puts it in place in one step. With
/// `create`, only as a new file. `ready` runs once the new file is complete, right before that, and
/// can still stop it.
pub(crate) fn atomic_write_with(
    path: &Path,
    create: bool,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
    ready: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    // Saving through a symlink changes the file it points to and keeps the link.
    let linked = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let resolved = if linked {
        Some(fs::canonicalize(path)?)
    } else {
        None
    };
    let path = &any_length(resolved.as_deref().unwrap_or(path));
    // Replacing the file would succeed on a Mac or Linux, since only its folder needs to be
    // writable, but a read-only file is one someone meant not to change.
    if fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the file is read-only. Use Save As to save a copy",
        ));
    }
    let dir = parent_dir(path);
    // A separate, exclusively created file for each save. A predictable name can be a symlink
    // to another document, or be shared by two saves in progress.
    let mut tmp = new_temp_in(dir)?;
    write(tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    if create {
        ready()?;
        tmp.persist_noclobber(path).map_err(|e| e.error)?;
        sync_dir(dir);
        return Ok(());
    }
    if let Ok(meta) = fs::metadata(path) {
        #[cfg(unix)]
        keep_owner(tmp.as_file(), &meta);
        tmp.as_file().set_permissions(meta.permissions())?;
    }
    ready()?;
    // NamedTempFile removes partial writes and failed replacements when it is dropped.
    tmp.persist(path).map_err(|e| e.error)?;
    sync_dir(dir);
    Ok(())
}

/// Writes `bytes` to a brand-new `path` using a directory-local temp file and `persist_noclobber`
/// so concurrent exports cannot race past an existence check and overwrite an existing destination.
pub fn atomic_write_noclobber(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    atomic_write_with(path, true, |file| file.write_all(bytes), || Ok(()))
}

/// `path` with its file called `name` instead.
pub fn renamed(path: &str, name: &str) -> String {
    let start = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    format!("{}{name}", &path[..start])
}

/// Whether `name` can be a file's, and nothing else: no other folder, and on Windows no stream or
/// device.
fn is_file_name(name: &str) -> bool {
    let anywhere = !matches!(name, "" | "." | "..") && !name.contains(['/', '\\', '\0']);
    if !cfg!(windows) {
        return anywhere;
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let device = ["con", "prn", "aux", "nul"]
        .iter()
        .any(|d| stem.eq_ignore_ascii_case(d))
        || (stem.len() == 4
            && ["com", "lpt"]
                .iter()
                .any(|d| stem[..3].eq_ignore_ascii_case(d))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    anywhere
        && !device
        && !name.contains(['<', '>', ':', '"', '|', '?', '*'])
        && !name.contains(|c: char| c.is_control())
        && !name.ends_with(['.', ' '])
}

/// Moves a file to a name in the same folder, unless something has that name.
#[cfg(not(windows))]
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    // It isn't a temporary file: it must stay if this doesn't work.
    let mut file = tempfile::TempPath::try_from_path(from)?;
    file.disable_cleanup(true);
    match file.persist_noclobber(to) {
        Ok(()) => Ok(()),
        // Not every disk can do that in one step, such as a USB stick on a Mac.
        Err(e)
            if e.error.kind() != std::io::ErrorKind::AlreadyExists
                && fs::symlink_metadata(to).is_err() =>
        {
            fs::rename(from, to)
        }
        Err(e) => Err(e.error),
    }
}

/// Moves a file to a name in the same folder, unless something has that name. `fs::rename` replaces
/// what's there, and `tempfile` changes the file's attributes, even when it then fails.
#[cfg(windows)]
fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(&any_length(from)), wide(&any_length(to)));
    // SAFETY: both are strings that end in a zero and outlive the call, which only reads them.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Calls the file at `from` `name`, in the same folder. Never over another file.
pub fn rename(from: &Path, name: &str) -> Result<(), String> {
    if !is_file_name(name) {
        return Err(format!("A file can't be called “{name}”."));
    }
    let to = from.with_file_name(name);
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::AlreadyExists => {
            format!("There's already a file called “{name}” there.")
        }
        std::io::ErrorKind::NotFound => {
            format!(
                "“{}” isn't there anymore.",
                display_name(&from.to_string_lossy())
            )
        }
        _ if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) => {
            "It's open in another app. Close it there, then try again.".into()
        }
        _ => format!("It couldn't be renamed: {e}"),
    };
    if from == to {
        return Ok(());
    }
    if fs::symlink_metadata(from).map_err(failed)?.is_dir() {
        return Err("It's a folder.".into());
    }
    // Only its capitals change, where the disk takes both for one name.
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    if lower(from) == lower(&to) && same_file(from, &to) {
        return fs::rename(from, &to).map_err(failed);
    }
    move_new(from, &to).map_err(failed)
}

/// Why a save failed, in words; the original file is untouched in every case.
pub fn save_error(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION: another app (Word, Excel) has the file open.
    if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) {
        return "it's open in another app. Close it there, then save again".into();
    }
    match e.kind() {
        ErrorKind::StorageFull => "the disk is full. Free up some space, then save again".into(),
        ErrorKind::ReadOnlyFilesystem => "the disk it's on is read-only. Use Save As to save a copy elsewhere".into(),
        ErrorKind::PermissionDenied if e.get_ref().is_some() => e.to_string(),
        ErrorKind::PermissionDenied if cfg!(windows) => "Windows didn't allow it. The file may be read-only or open in another app".into(),
        ErrorKind::PermissionDenied => "Writan isn't allowed to change files in that folder. Use Save As to save a copy elsewhere".into(),
        ErrorKind::NotFound => "its folder is gone. Use Save As to choose another place".into(),
        _ => e.to_string(),
    }
}

/// What a save fails with when the file isn't the one it expected, for the app to tell it apart.
pub const CONFLICT: &str = "__WRITAN_CONFLICT__";

/// With `expected`, fails with `CONFLICT` unless the file on disk still has that digest.
/// Returns its stamp from just before it was read.
pub fn check_unchanged(path: &Path, expected: Option<&str>) -> Result<Option<String>, String> {
    let Some(expected) = expected else {
        return Ok(None);
    };
    let look = || -> std::io::Result<(String, String)> {
        let stamp = stamp_of(&fs::metadata(path)?);
        Ok((stamp, crate::history::sha256_file(path)?))
    };
    // A file that changed or went away is a conflict the app asks about. One that can't be
    // read stops the save: Writan can't tell what it would replace.
    match look() {
        Ok((stamp, actual)) if actual.eq_ignore_ascii_case(expected) => Ok(Some(stamp)),
        Ok(_) => Err(CONFLICT.into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(CONFLICT.into()),
        Err(e) => Err(format!(
            "Couldn't check “{}” before saving: {e}",
            display_name(&path.to_string_lossy())
        )),
    }
}

pub fn not_kept(why: impl std::fmt::Display) -> String {
    format!("Couldn't keep the version that's there now, so nothing was replaced: {why}")
}

/// The last thing before a save replaces the file: with `keep_in`, keeps it in the version history
/// there. Then fails with `__WRITAN_CONFLICT__` if it isn't the file that was `expected` or kept.
fn before_replace(
    path: &Path,
    mut expected: Option<String>,
    keep_in: Option<&Path>,
) -> Result<(), String> {
    if let Some(root) = keep_in {
        let kept = crate::history::keep_current(root, path).map_err(not_kept)?;
        let now = check_unchanged(path, Some(&kept))?;
        if expected.is_some() && expected != now {
            return Err(CONFLICT.into());
        }
        expected = now;
    }
    if expected.is_some() && stamp_text(path) != expected {
        return Err(CONFLICT.into());
    }
    Ok(())
}

/// Writes `bytes` to `path` atomically; with `no_clobber`, only as a new file. Otherwise
/// `before_replace` has the last word. Returns the digest.
pub fn save_local(
    path: &Path,
    bytes: &[u8],
    no_clobber: bool,
    expected: Option<String>,
    keep_in: Option<&Path>,
) -> Result<String, String> {
    let mut refused = None;
    let written = if no_clobber {
        atomic_write_noclobber(path, bytes)
    } else {
        atomic_write_with(
            path,
            false,
            |file| file.write_all(bytes),
            || {
                before_replace(path, expected, keep_in).map_err(|why| {
                    refused = Some(why);
                    std::io::Error::other("refused")
                })
            },
        )
    };
    if let Some(why) = refused {
        return Err(why);
    }
    written.map_err(|e| {
        if no_clobber && e.kind() == std::io::ErrorKind::AlreadyExists {
            "Choose a new file name for the OCR copy.".into()
        } else {
            format!(
                "Couldn't save “{}”: {}.",
                display_name(&path.to_string_lossy()),
                save_error(&e)
            )
        }
    })?;
    Ok(crate::history::sha256_hex(bytes))
}

pub fn display_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_leaves_out_software_but_not_a_chosen_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for file in [
            "todo.md",
            "reports/2026/q4.docx",
            "reports/build.log",
            "notes/.git/HEAD",
            "notes/idea.md",
            "app/package.json",
            "app/README.md",
            "app/docs/guide.md",
            "tl/2026/texmf-dist/doc/manual.pdf",
        ] {
            let file = root.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"x").unwrap();
        }
        let find = |root: &Path, limit| -> Vec<String> {
            let extensions = ["md", "docx", "pdf"].map(String::from);
            documents_sync(root, &extensions, limit, |_| false, |_| true)
                .into_iter()
                .inspect(|d| assert_ne!(d.modified_ms, 0))
                .map(|d| d.path[root.to_string_lossy().len() + 1..].replace('\\', "/"))
                .collect()
        };
        assert_eq!(
            find(root, 10),
            ["todo.md", "notes/idea.md", "reports/2026/q4.docx"]
        );
        assert_eq!(find(root, 1), ["todo.md"]);
        assert_eq!(find(&root.join("app"), 10), ["README.md", "docs/guide.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn documents_follows_a_link_in_the_folder_only_where_it_may() {
        let dir = tempfile::tempdir().unwrap();
        let (home, disk) = (dir.path().join("home"), dir.path().join("disk"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&disk).unwrap();
        fs::write(disk.join("a.md"), b"x").unwrap();
        std::os::unix::fs::symlink(&disk, home.join("Documents")).unwrap();
        std::os::unix::fs::symlink(&home, disk.join("round")).unwrap();
        std::os::unix::fs::symlink(disk.join("a.md"), home.join("linked.md")).unwrap();
        let find = |may| documents_sync(&home, &["md".into()], 10, |_| false, |_| may).len();
        assert_eq!((find(true), find(false)), (2, 0));
    }

    #[test]
    fn a_replace_keeps_what_it_replaces_or_stops() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("history");
        let file = dir.path().join("notes.md");
        fs::write(&file, b"theirs").unwrap();
        let shown = crate::history::sha256_hex(b"theirs");
        let seen = check_unchanged(&file, Some(&shown)).unwrap();
        save_local(&file, b"mine", false, seen, Some(&root)).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"mine");
        assert_eq!(
            crate::history::read_object(&root, &shown).unwrap(),
            b"theirs"
        );

        // History that can't be written: a file is where its folder should be.
        let blocked = dir.path().join("blocked");
        fs::write(&blocked, b"").unwrap();
        let error = save_local(&file, b"more", false, None, Some(&blocked)).unwrap_err();
        assert!(error.contains("nothing was replaced"), "{error}");
        assert_eq!(fs::read(&file).unwrap(), b"mine");
    }

    /// A sync tool changes the file while the save writes its own copy, the slow part.
    #[test]
    fn a_change_during_the_write_is_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("history");
        let file = dir.path().join("notes.md");
        for keep_in in [None, Some(root.as_path())] {
            for replaced in [false, true] {
                fs::write(&file, b"first").unwrap();
                let before = check_unchanged(&file, Some(&crate::history::sha256_hex(b"first")))
                    .unwrap()
                    .unwrap();
                let mut refused = None;
                atomic_write_with(
                    &file,
                    false,
                    |tmp| {
                        if replaced {
                            let other = dir.path().join("synced");
                            fs::write(&other, b"later")?;
                            fs::rename(&other, &file)?;
                        } else {
                            fs::write(&file, b"later, longer")?;
                        }
                        tmp.write_all(b"mine")
                    },
                    || {
                        before_replace(&file, Some(before.clone()), keep_in).map_err(|why| {
                            refused = Some(why);
                            std::io::Error::other("refused")
                        })
                    },
                )
                .unwrap_err();
                assert_eq!(refused.as_deref(), Some(CONFLICT));
                assert!(fs::read(&file).unwrap().starts_with(b"later"));
            }
        }
        // Nothing half-written is left beside it.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn new_saves_follow_umask_and_existing_saves_keep_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ordinary = dir.path().join("ordinary.txt");
        fs::write(&ordinary, b"ordinary").unwrap();
        let saved = dir.path().join("saved.txt");
        atomic_write(&saved, b"new").unwrap();
        assert_eq!(
            fs::metadata(&saved).unwrap().permissions().mode() & 0o777,
            fs::metadata(&ordinary).unwrap().permissions().mode() & 0o777
        );
        fs::set_permissions(&saved, fs::Permissions::from_mode(0o640)).unwrap();
        atomic_write(&saved, b"replacement").unwrap();
        assert_eq!(
            fs::metadata(&saved).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[test]
    fn partial_write_failure_keeps_original_and_removes_temp() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.md");
        fs::write(&file, b"original").unwrap();
        let err = atomic_write_with(
            &file,
            false,
            |tmp| {
                tmp.write_all(b"partial")?;
                Err(std::io::Error::from(std::io::ErrorKind::StorageFull))
            },
            || Ok(()),
        )
        .unwrap_err();
        assert!(save_error(&err).contains("disk is full"));
        assert_eq!(fs::read(&file).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn concurrent_saves_never_mix_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.md");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let workers: Vec<_> = (0u8..8)
            .map(|i| {
                let file = file.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    atomic_write(&file, &vec![i; 128 * 1024]).unwrap();
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        let saved = fs::read(&file).unwrap();
        assert_eq!(saved.len(), 128 * 1024);
        assert!(saved.iter().all(|b| *b == saved[0]));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn predictable_temp_symlink_cannot_overwrite_another_file() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("other.md");
        let file = dir.path().join("notes.md");
        fs::write(&victim, b"other document").unwrap();
        let trap = dir.path().join(".notes.md.workspace-saving");
        std::os::unix::fs::symlink(&victim, &trap).unwrap();
        atomic_write(&file, b"new document").unwrap();
        assert_eq!(fs::read(&victim).unwrap(), b"other document");
        assert_eq!(fs::read(&file).unwrap(), b"new document");
        assert!(fs::symlink_metadata(trap).unwrap().file_type().is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn saves_through_symlinks() {
        let dir = std::env::temp_dir().join(format!("workspace-test-link-{}", std::process::id()));
        fs::create_dir_all(dir.join("real")).unwrap();
        let target = dir.join("real/a.md");
        let link = dir.join("a.md");
        fs::write(&target, b"one").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        atomic_write(&link, b"two").unwrap();
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read(&target).unwrap(), b"two");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_gets_another_name_but_never_another_files() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::write(at("a.docx"), b"a").unwrap();
        fs::write(at("b.docx"), b"b").unwrap();
        rename(&at("a.docx"), "Plan.docx").unwrap();
        assert!(!at("a.docx").exists());
        assert_eq!(fs::read(at("Plan.docx")).unwrap(), b"a");
        // Only its capitals.
        rename(&at("Plan.docx"), "plan.docx").unwrap();
        let names = || {
            let mut all: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            all.sort();
            all
        };
        assert_eq!(names(), ["b.docx", "plan.docx"]);
        assert!(rename(&at("plan.docx"), "b.docx").is_err());
        assert!(rename(&at("gone.docx"), "c.docx").is_err());
        for bad in ["", "..", "sub/c.docx"] {
            assert!(rename(&at("plan.docx"), bad).is_err(), "{bad:?}");
        }
        assert_eq!(names(), ["b.docx", "plan.docx"]);
        assert_eq!(fs::read(at("b.docx")).unwrap(), b"b");
        assert_eq!(fs::read(at("plan.docx")).unwrap(), b"a");
        assert_eq!(renamed(r"C:\Docs\a.docx", "b.docx"), r"C:\Docs\b.docx");
    }

    #[test]
    fn atomic_write_noclobber_rejects_existing_destination() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("copy.pdf");
        atomic_write_noclobber(&file, b"first").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"first");
        let err = atomic_write_noclobber(&file, b"second").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&file).unwrap(), b"first");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn list_dir_and_walk_dir_handle_symlinks_and_mixed_case_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub10");
        let sub2 = dir.path().join("sub2");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&sub2).unwrap();
        fs::create_dir_all(dir.path().join(".hidden")).unwrap();
        fs::write(dir.path().join("Notes10.MD"), b"a").unwrap();
        fs::write(dir.path().join("notes2.md"), b"b").unwrap();
        fs::write(sub.join("Deck.PPTX"), b"c").unwrap();
        fs::write(dir.path().join("ignored.bin"), b"d").unwrap();
        #[cfg(unix)]
        {
            let target = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(target.path(), dir.path().join("linked_dir")).unwrap();
            let entries = list_dir_sync(dir.path().to_str().unwrap(), false).unwrap();
            let linked = entries.iter().find(|e| e.name == "linked_dir").unwrap();
            assert!(
                linked.is_dir,
                "symlinked directory must be reported as is_dir"
            );
        }
        let entries = list_dir_sync(dir.path().to_str().unwrap(), false).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert!(!names.contains(&".hidden"));
        let pos_sub2 = names.iter().position(|&n| n == "sub2").unwrap();
        let pos_sub10 = names.iter().position(|&n| n == "sub10").unwrap();
        let pos_n2 = names.iter().position(|&n| n == "notes2.md").unwrap();
        let pos_n10 = names.iter().position(|&n| n == "Notes10.MD").unwrap();
        assert!(pos_sub2 < pos_sub10 && pos_sub10 < pos_n2 && pos_n2 < pos_n10);

        let walked = walk_dir_sync(
            dir.path().to_str().unwrap(),
            &["md".to_string(), "pptx".to_string()],
            10,
        );
        assert_eq!(walked.len(), 3);
        let pruned = walk_dir_where(
            dir.path().to_str().unwrap(),
            &["md".to_string(), "pptx".to_string()],
            10,
            |d| d.ends_with("sub10"),
        );
        assert_eq!(pruned.len(), 2, "{pruned:?}");
    }
}

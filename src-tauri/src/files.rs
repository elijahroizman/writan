use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use tauri::ipc::{InvokeBody, Request, Response};
pub(crate) use writan_server::files::*;

/// Returns the file's bytes as a raw IPC response (no JSON/base64 round trip),
/// so opening a 50 MB PDF costs one copy.
///
/// Commands that touch the disk are `async`: Tauri runs plain commands on the main thread, so
/// reading a big file there would freeze the window, and several reads would queue behind each other.
///
/// A path on another computer (`remote:<id>:<path>`) is read there (`remote/`). With `hold`, its
/// server keeps the version it sends, for a document someone is about to edit.
#[tauri::command(async)]
pub fn read_file(path: String, hold: Option<bool>) -> Result<Response, String> {
    if let Some((id, there)) = crate::remote::split(&path) {
        let bytes = crate::remote::client::block(crate::remote::client::read(
            id.into(),
            there.into(),
            hold.unwrap_or(false),
        ))?;
        crate::remote::delta::remember(&path, &bytes);
        return Ok(Response::new(bytes));
    }
    fs::read(&path)
        .map(Response::new)
        .map_err(|e| format!("Couldn't open “{}”: {e}", display_name(&path)))
}

struct HistoryJob {
    root: PathBuf,
    path: PathBuf,
    bytes: Option<Vec<u8>>,
    _pin: Option<crate::history::ObjectPin>,
    size: u64,
    hash: String,
    label: Option<String>,
    disk: Option<crate::history::Stamp>,
}

fn history_worker() -> &'static std::sync::mpsc::SyncSender<HistoryJob> {
    static TX: LazyLock<std::sync::mpsc::SyncSender<HistoryJob>> = LazyLock::new(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<HistoryJob>(8);
        let _ = std::thread::Builder::new()
            .name("writan-history".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    if let Err(e) = crate::history::record_with_hash_opt(
                        &job.root,
                        &job.path,
                        job.bytes.as_deref(),
                        job.size,
                        job.hash,
                        job.label,
                        job.disk,
                    ) {
                        eprintln!("version history: {e}");
                    }
                }
            });
        tx
    });
    &TX
}

/// Receives raw bytes as the request body and the destination path in the
/// percent-encoded `x-path` header. Writes atomically: a crash or full disk
/// mid-save leaves the original file untouched. Returns the saved file's
/// hex SHA-256 digest.
///
/// With `x-expected-sha256`, verifies the existing on-disk file first and
/// fails with `__WRITAN_CONFLICT__` if it changed externally, up to the moment it's replaced.
/// With `x-keep-current`, the file on disk goes into version history first, whether or not
/// history is on, and nothing is saved if it can't be kept.
/// With an `x-history` header the save is also kept in version history (see history.rs),
/// named by the percent-encoded `x-history-label` if there is one. With `x-hold`, a server keeps the
/// saved version for the edits made after it.
#[tauri::command(async)]
pub fn write_file<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    request: Request<'_>,
) -> Result<String, String> {
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
    let encoded = header("x-path").ok_or("Missing destination path")?;
    let path = PathBuf::from(percent_decode(encoded)?);
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected raw file bytes".into());
    };
    let no_clobber = header("x-no-clobber").is_some();
    let expected = header("x-expected-sha256");
    let keep_current = header("x-keep-current").is_some();
    // Another computer's file is saved there, and its versions are kept there.
    if let Some((id, there)) = crate::remote::split(&path.to_string_lossy()) {
        let save = writan_server::proto::Save {
            path: there.into(),
            expected: expected.map(str::to_owned),
            create: no_clobber,
            history: header("x-history").is_some(),
            label: header("x-history-label").map(percent_decode).transpose()?,
            keep_current,
            ..Default::default()
        };
        let saved = crate::remote::client::block(crate::remote::client::write(
            id.into(),
            save,
            bytes.clone(),
            header("x-hold").is_some(),
        ))?;
        crate::remote::delta::remember(&path.to_string_lossy(), bytes);
        return Ok(saved);
    }
    let seen = check_unchanged(&path, expected.filter(|_| !no_clobber))?;
    let history = header("x-history").and_then(|_| crate::history::history_root(&app));
    let label = header("x-history-label").map(percent_decode).transpose()?;
    let keep_in = if keep_current {
        Some(
            crate::history::history_root(&app)
                .ok_or_else(|| not_kept("Writan's data folder is missing"))?,
        )
    } else {
        if let Some(root) = &history {
            crate::history::remember_original(root, &path);
        }
        None
    };
    let digest = save_local(&path, bytes, no_clobber, seen, keep_in.as_deref())?;
    if let Some(root) = history {
        let disk = crate::history::stamp(&path);
        // Pin an already-stored object under history's lock so GC cannot delete it while queued,
        // allowing us to skip cloning the full file buffer safely.
        let pin = crate::history::try_pin_existing_object(&root, &digest);
        let payload = pin.is_none().then(|| bytes.clone());
        // Bounded FIFO worker keeps saves responsive while capping queued buffers.
        let _ = history_worker().send(HistoryJob {
            root,
            path,
            bytes: payload,
            _pin: pin,
            size: bytes.len() as u64,
            hash: digest.clone(),
            label,
            disk,
        });
    }
    Ok(digest)
}

/// Lets the frontend verify at runtime that `write_file` enforces `x-expected-sha256`
/// (browser stress tests mock `__TAURI_INTERNALS__` without implementing CAS headers).
#[tauri::command]
pub fn write_file_supports_cas() -> bool {
    true
}

/// Downloads a small public resource (a video's thumbnail image) for embedding in a
/// presentation. Only https URLs, capped at 10 MB.
#[tauri::command]
pub async fn fetch_bytes(url: String) -> Result<Response, String> {
    if !url.starts_with("https://") {
        return Err("Only https links are supported".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut response = http_agent().get(&url).call().map_err(|e| e.to_string())?;
        let bytes = response
            .body_mut()
            .with_config()
            .limit(10 * 1024 * 1024)
            .read_to_vec()
            .map_err(|e| e.to_string())?;
        Ok(Response::new(bytes))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `ureq` is built with `default-features = false, features = ["native-tls"]`,
/// but `ureq::get` still defaults to `TlsProvider::Rustls` and panics on any
/// `https://` connection unless the agent explicitly selects `NativeTls`.
/// The timeout keeps a stalled download from blocking the video insert, which
/// waits for the poster.
pub(crate) fn http_agent() -> &'static ureq::Agent {
    static AGENT: LazyLock<ureq::Agent> =
        LazyLock::new(|| agent(Some(Duration::from_secs(15)), None));
    &AGENT
}

/// For large transfers (plugins, updates and consented report uploads): 15 s to connect, 30 s
/// for the reply to start, and 15 minutes for the body, enough for 100 MB on a slow line, so a
/// stalled transfer still ends.
pub(crate) fn download_agent() -> &'static ureq::Agent {
    static AGENT: LazyLock<ureq::Agent> =
        LazyLock::new(|| agent(None, Some(Duration::from_secs(15 * 60))));
    &AGENT
}

fn agent(global: Option<Duration>, body: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(global)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_send_body(Some(Duration::from_secs(15 * 60)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(body)
        .build()
        .new_agent()
}

#[tauri::command(async)]
pub fn path_info(path: String) -> Result<PathInfo, String> {
    if let Some((id, there)) = crate::remote::split(&path) {
        let (id, there) = (id.to_owned(), there.to_owned());
        return crate::remote::client::block(crate::remote::client::info(id, there));
    }
    Ok(info_of(&path))
}

/// Whether two paths lead to one file: through a link, a hard link, or another way of writing the
/// name. On another computer, that computer looks; paths on two computers, or one there and one
/// here, don't, and neither do paths that don't lead to a file.
#[tauri::command(async)]
pub fn same_file(a: String, b: String) -> bool {
    match (crate::remote::split(&a), crate::remote::split(&b)) {
        (None, None) => writan_server::files::same_file(&a, &b),
        (Some((id, a)), Some((other, b))) if id == other => crate::remote::client::block(
            crate::remote::client::same_file(id.to_owned(), a.to_owned(), b.to_owned()),
        )
        .unwrap_or(false),
        _ => false,
    }
}

/// A folder's contents for the folder sidebar: subfolders first, then files, each by name
/// (natural order, ignoring case). Hidden files are left out unless `hidden`.
#[tauri::command]
pub async fn list_dir(path: String, hidden: Option<bool>) -> Result<Vec<DirEntry>, String> {
    let hidden = hidden.unwrap_or(false);
    if let Some((id, there)) = crate::remote::split(&path) {
        return crate::remote::client::run(crate::remote::client::list(
            id.into(),
            there.into(),
            hidden,
        ))
        .await;
    }
    tauri::async_runtime::spawn_blocking(move || list_dir_sync(&path, hidden))
        .await
        .map_err(|e| e.to_string())?
}

/// Every file under `root` with one of `extensions`, for searching a folder by name. Stops after
/// `limit` files or 20 folders deep, so pointing it at a home folder can't run away.
#[tauri::command]
pub async fn walk_dir(
    root: String,
    extensions: Vec<String>,
    limit: usize,
) -> Result<Vec<String>, String> {
    if let Some((id, there)) = crate::remote::split(&root) {
        return crate::remote::client::run(crate::remote::client::walk(
            id.into(),
            there.into(),
            extensions,
            limit,
        ))
        .await;
    }
    tauri::async_runtime::spawn_blocking(move || walk_dir_sync(&root, &extensions, limit))
        .await
        .map_err(|e| e.to_string())
}

pub(crate) fn percent_decode(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            // Exactly two hex digits follow, or it isn't an encoded path: `from_str_radix` alone
            // would take `%+1`, and a `%` cut off at the end would go through as itself.
            let hex = |b: u8| char::from(b).to_digit(16);
            let (Some(hi), Some(lo)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            ) else {
                return Err("Invalid path encoding".into());
            };
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "Invalid path encoding".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_unicode_paths() {
        assert_eq!(
            percent_decode("%2FUsers%2Fe%2FR%C3%A9sum%C3%A9.docx").unwrap(),
            "/Users/e/Résumé.docx"
        );
        assert_eq!(percent_decode("plain").unwrap(), "plain");
    }

    #[test]
    fn same_file_sees_through_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        fs::write(path("signed.pdf"), b"one").unwrap();
        fs::write(path("other.pdf"), b"one").unwrap();
        assert!(same_file(path("signed.pdf"), path("signed.pdf")));
        // The same bytes don't make the same file.
        assert!(!same_file(path("signed.pdf"), path("other.pdf")));
        assert!(!same_file(path("signed.pdf"), path("missing.pdf")));
        assert!(!same_file(
            "remote:pc:/a.pdf".into(),
            "remote:pc:/a.pdf".into()
        ));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(path("signed.pdf"), path("link.pdf")).unwrap();
            fs::hard_link(path("signed.pdf"), path("hard.pdf")).unwrap();
            assert!(same_file(path("link.pdf"), path("signed.pdf")));
            assert!(same_file(path("hard.pdf"), path("signed.pdf")));
            // Changed by another app since: still the same file.
            fs::write(path("signed.pdf"), b"two").unwrap();
            assert!(same_file(path("link.pdf"), path("signed.pdf")));
        }
    }

    #[test]
    fn https_agent_uses_native_tls_without_panicking() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let _ = listener.accept();
        });
        // Calling `ureq::get` here panics because `ureq` defaults to `TlsProvider::Rustls`
        // while only the `native-tls` feature is enabled. `http_agent()` should instead
        // attempt a native-tls handshake and return a normal `Err` when the peer closes.
        let result = http_agent()
            .get(&format!("https://127.0.0.1:{}/", addr.port()))
            .call();
        assert!(result.is_err());
    }
}

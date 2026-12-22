//! `writan-server`: the helper Writan's app runs on a server over SSH. It answers requests on
//! standard input and output until they close: no port, no service, no settings.
//!
//! `writan-server mcp` is for AI agents on that server (`agents.rs`).

#[cfg(target_os = "linux")]
mod agents;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::Semaphore;
use writan_server::mux;
use writan_server::proto::{self, Request, MAX_REQUEST};
use writan_server::save::State;
use writan_server::serve::{self, Account};

/// Requests one connection may have going at once.
const AT_ONCE: usize = 16;

/// The app sends `Ping` every minute. Without a request for this long it's gone, even if this end
/// of the connection hasn't noticed.
const IDLE: Duration = Duration::from_secs(5 * 60);

const KEEP_HELPERS: Duration = Duration::from_secs(60 * 24 * 3600);

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let done = match args.as_slice() {
        [serve] if serve == "serve" => run(),
        #[cfg(target_os = "linux")]
        [mcp] if mcp == "mcp" => data_folder().and_then(|(_, data)| run_mcp(data)),
        // As the command for agents starts it (`agents::install_command`).
        #[cfg(target_os = "linux")]
        [mcp, data] if mcp == "mcp" => run_mcp(data.into()),
        _ => {
            eprintln!("Writan runs this over SSH to open files on this computer. There's nothing to start by hand.");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("writan-server: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Removes helpers no app has started for two months, and marks this one as used. Another app
/// version's helper stays while that app still comes by.
fn clear_old_helpers(bin: &Path) {
    let Some(mine) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .filter(|dir| dir.parent() == Some(bin))
    else {
        return;
    };
    let _ = std::fs::File::open(&mine).and_then(|dir| dir.set_modified(SystemTime::now()));
    for entry in std::fs::read_dir(bin).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|a| a > KEEP_HELPERS));
        if old && name.len() == 64 && entry.path() != mine {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The account's home folder, and Writan's folder in it.
fn data_folder() -> Result<(PathBuf, PathBuf), String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .ok_or("This account has no home folder.")?;
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"))
        .join("writan-server");
    Ok((home, data))
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn run_mcp(data: PathBuf) -> Result<(), String> {
    let runtime = runtime()?;
    runtime.block_on(agents::serve(data));
    runtime.shutdown_background();
    Ok(())
}

fn run() -> Result<(), String> {
    let (home, data) = data_folder()?;
    let state =
        State::open(data.clone()).map_err(|e| format!("couldn't use {}: {e}", data.display()))?;
    clear_old_helpers(&data.join("bin"));
    // Without it, files still open and save.
    #[cfg(target_os = "linux")]
    let _ = agents::install_command(&data);
    let access = Arc::new(Account::signed_in(home, state));
    let runtime = runtime()?;
    // Everything before this line is the login shell's own output, which the app skips.
    let mut out = std::io::stdout();
    out.write_all(b"\nWRITAN-SERVER ready\n")
        .and_then(|()| out.flush())
        .map_err(|e| e.to_string())?;
    let start = Instant::now();
    let last = Arc::new(AtomicU64::new(0));
    let busy = Arc::new(Semaphore::new(AT_ONCE));
    runtime.block_on(async {
        let io = tokio::io::join(tokio::io::stdin(), tokio::io::stdout());
        let serving = mux::server(io, |stream| {
            last.store(start.elapsed().as_secs(), Ordering::Relaxed);
            let (access, busy, data) = (access.clone(), busy.clone(), data.clone());
            tokio::spawn(async move {
                let Ok(one) = busy.acquire_owned().await else {
                    return;
                };
                let (mut recv, mut send) = tokio::io::split(stream);
                let Ok(req) = proto::read_json(&mut recv, MAX_REQUEST).await else {
                    return;
                };
                // These two stay open and finish nothing, so they don't keep a helper whose app is
                // gone.
                let _one = (!matches!(req, Request::Watch { .. } | Request::Bridge)).then_some(one);
                #[cfg(target_os = "linux")]
                if let Request::Bridge = req {
                    return agents::bridge(&data, &mut recv, &mut send).await;
                }
                let _ = &data;
                serve::request(req, &mut recv, &mut send, &access).await;
            });
        });
        let idle = async {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let quiet = start.elapsed().as_secs() - last.load(Ordering::Relaxed);
                if quiet > IDLE.as_secs() && busy.available_permits() == AT_ONCE {
                    break;
                }
            }
        };
        tokio::select! {
            () = serving => {}
            () = idle => {}
        }
        // A save whose bytes have all arrived finishes.
        let _ =
            tokio::time::timeout(Duration::from_secs(30), busy.acquire_many(AT_ONCE as u32)).await;
    });
    // Standard input may still be waited for on a thread, which would keep the process.
    runtime.shutdown_background();
    Ok(())
}

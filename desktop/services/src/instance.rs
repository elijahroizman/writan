//! One app per user, as main's single-instance plugin kept it: a second launch (a double-click
//! in the file manager, its right-click actions, `writan file`) hands its arguments to the
//! running app and exits, and the running app opens them and comes to the front.
//!
//! The running app listens on `app.sock` next to `app.pid` in the data folder, or on Windows a
//! named pipe named after that folder, which only this user can write to. A second launch sends
//! one line of JSON with its arguments and folder, and the app answers `ok`.

use crate::cli::{opens_from_args, OpenRequest};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};

#[derive(Serialize, Deserialize)]
struct Handoff {
    args: Vec<String>,
    cwd: String,
}

/// A launch's arguments are short; anything longer isn't one.
const LIMIT: u64 = 1 << 20;
const ACK: &[u8; 3] = b"ok\n";

fn data_dir() -> Option<std::path::PathBuf> {
    Some(dirs::data_dir()?.join(crate::IDENTIFIER))
}

fn message(args: &[String], cwd: &str) -> Vec<u8> {
    let handoff = Handoff {
        args: args.to_vec(),
        cwd: cwd.to_owned(),
    };
    let mut line = serde_json::to_vec(&handoff).unwrap_or_default();
    line.push(b'\n');
    line
}

/// Reads one launch's request and answers it. None when it isn't one.
fn answer(stream: impl Read + Write) -> Option<Vec<OpenRequest>> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.by_ref().take(LIMIT).read_line(&mut line).ok()?;
    let handoff: Handoff = serde_json::from_str(&line).ok()?;
    reader.get_mut().write_all(ACK).ok()?;
    Some(opens_from_args(&handoff.args, &handoff.cwd))
}

/// Sends this launch's arguments to the running app. True when it took them, so this
/// launch can exit.
pub fn hand_off(args: &[String], cwd: &str) -> bool {
    let Some(mut stream) = connect() else {
        return false;
    };
    let mut ack = [0u8; 3];
    stream.write_all(&message(args, cwd)).is_ok()
        && stream.read_exact(&mut ack).is_ok()
        && &ack == ACK
}

#[cfg(unix)]
fn socket() -> Option<std::path::PathBuf> {
    Some(data_dir()?.join("app.sock"))
}

#[cfg(unix)]
fn connect() -> Option<std::os::unix::net::UnixStream> {
    let stream = std::os::unix::net::UnixStream::connect(socket()?).ok()?;
    let wait = Some(std::time::Duration::from_secs(3));
    stream.set_read_timeout(wait).ok()?;
    stream.set_write_timeout(wait).ok()?;
    Some(stream)
}

/// Listens for later launches on a thread of its own. `on_open` gets each one's files, or
/// none when it only asked for the window.
#[cfg(unix)]
pub fn listen(on_open: impl Fn(Vec<OpenRequest>) + Send + 'static) {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = socket() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // An app that crashed leaves its socket behind, refusing connections.
    if std::os::unix::net::UnixStream::connect(&path).is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let Ok(listener) = std::os::unix::net::UnixListener::bind(&path) else {
        return;
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    let _ = std::thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(3)));
                if let Some(files) = answer(stream) {
                    on_open(files)
                }
            }
        });
}

/// Called when the app quits.
#[cfg(unix)]
pub fn stop() {
    if let Some(path) = socket() {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(windows)]
fn pipe() -> Option<String> {
    use sha2::{Digest, Sha256};
    let dir = data_dir()?.to_string_lossy().to_lowercase();
    let digest = Sha256::digest(dir.as_bytes());
    let id: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    Some(format!(r"\\.\pipe\writan-{id}"))
}

#[cfg(windows)]
fn connect() -> Option<std::fs::File> {
    // The window this launch hands over to may come to the front.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe()?)
        .ok()
}

/// Listens for later launches on a thread of its own. `on_open` gets each one's files, or
/// none when it only asked for the window.
#[cfg(windows)]
pub fn listen(on_open: impl Fn(Vec<OpenRequest>) + Send + 'static) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
    use tokio::net::windows::named_pipe::ServerOptions;
    let Some(name) = pipe() else { return };
    let _ = std::thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_io()
                .build()
            else {
                return;
            };
            runtime.block_on(async move {
                // Fails when another copy already listens.
                let Ok(mut server) = ServerOptions::new()
                    .first_pipe_instance(true)
                    .reject_remote_clients(true)
                    .create(&name)
                else {
                    return;
                };
                loop {
                    if server.connect().await.is_err() {
                        return;
                    }
                    let Ok(next) = ServerOptions::new()
                        .reject_remote_clients(true)
                        .create(&name)
                    else {
                        return;
                    };
                    let mut conn = std::mem::replace(&mut server, next);
                    let mut line = String::new();
                    let read = tokio::io::BufReader::new(&mut conn)
                        .take(LIMIT)
                        .read_line(&mut line)
                        .await;
                    let Some(handoff) = read
                        .ok()
                        .and_then(|_| serde_json::from_str::<Handoff>(&line).ok())
                    else {
                        continue;
                    };
                    let _ = conn.write_all(ACK).await;
                    on_open(opens_from_args(&handoff.args, &handoff.cwd));
                }
            });
        });
}

/// Called when the app quits.
#[cfg(windows)]
pub fn stop() {}

#[cfg(test)]
mod tests {
    use super::{answer, message, ACK};
    use std::io::{Cursor, Read, Write};

    /// A stream that reads what a launch sent and keeps the answer.
    struct Pipe {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }
    impl Read for Pipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }
    impl Write for Pipe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.output.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_second_launch_hands_over_its_files() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["report.pdf", "notes.md"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        let cwd = dir.path().to_string_lossy().into_owned();
        let args = [
            "writan",
            "--as",
            "docx",
            "report.pdf",
            "notes.md",
            "gone.md",
        ]
        .map(String::from);
        let mut pipe = Pipe {
            input: Cursor::new(message(&args, &cwd)),
            output: vec![],
        };
        let files = answer(&mut pipe).unwrap();
        assert_eq!(pipe.output, ACK);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].as_format.as_deref(), Some("docx"));
        assert!(files[1].path.ends_with("notes.md"));
        // A launch without files only asks for the window.
        let mut pipe = Pipe {
            input: Cursor::new(message(&["writan".into()], &cwd)),
            output: vec![],
        };
        assert_eq!(answer(&mut pipe).unwrap().len(), 0);
        // Anything else gets no answer.
        let mut pipe = Pipe {
            input: Cursor::new(b"hello\n".to_vec()),
            output: vec![],
        };
        assert!(answer(&mut pipe).is_none() && pipe.output.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_running_app_takes_a_launch_over_its_socket() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let (sent, got) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let stream = listener.incoming().next().unwrap().unwrap();
            sent.send(answer(stream)).unwrap();
        });
        std::fs::write(dir.path().join("a.docx"), b"x").unwrap();
        let cwd = dir.path().to_string_lossy().into_owned();
        let mut stream = std::os::unix::net::UnixStream::connect(&path).unwrap();
        stream
            .write_all(&message(&["writan".into(), "a.docx".into()], &cwd))
            .unwrap();
        let mut ack = [0u8; 3];
        stream.read_exact(&mut ack).unwrap();
        assert_eq!(&ack, ACK);
        let files = got.recv().unwrap().unwrap();
        assert!(files[0].path.ends_with("a.docx"));
    }
}

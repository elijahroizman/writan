//! One WebSocket's life as an async task, for both the relay's connections and the app's own.
//!
//! `tokio-tungstenite` drives both reads and queued writes with `tokio::select!`, so outgoing
//! frames flush immediately (no polling interval) and idle connections perform zero wakeups.

use std::sync::LazyLock;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::runtime::{Handle, Runtime, RuntimeFlavor};
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;
use tokio_tungstenite::WebSocketStream;
use tungstenite::{Bytes, Error, Message, Utf8Bytes};

/// A write that makes no progress for this long means the other end is gone.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long to wait for the other end to answer a close before hanging up anyway.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

/// Maximum queued frames fed into one flush turn so a flood of outgoing messages cannot starve reads.
const MAX_BATCH: usize = 64;

/// What other tasks ask of a connection.
pub enum Cmd {
    Text(Utf8Bytes),
    Binary(Bytes),
    /// Send what's queued so far, then close.
    Close,
}

/// One incoming WebSocket frame delivered by [`pump`].
pub enum Incoming {
    Text(Utf8Bytes),
    Binary(Bytes),
}

/// Shared multi-threaded runtime fallback for callers outside a multi-threaded Tokio context
/// (standalone relay binary, synchronous desktop commands, and unit tests).
static FALLBACK_RT: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("collab-ws")
        .enable_all()
        .build()
        .expect("collab async runtime")
});

/// Returns the ambient multi-threaded Tokio runtime when available, or the shared fallback runtime.
pub(crate) fn runtime() -> Handle {
    if let Ok(handle) = Handle::try_current() {
        if handle.runtime_flavor() == RuntimeFlavor::MultiThread {
            return handle;
        }
    }
    FALLBACK_RT.handle().clone()
}

/// Flushes buffered frames within `WRITE_TIMEOUT`, returning an error string if the connection failed.
async fn flush_with_timeout<S>(
    ws: &mut WebSocketStream<S>,
    reason: &Option<String>,
) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    match tokio::time::timeout(WRITE_TIMEOUT, ws.flush()).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(Error::ConnectionClosed | Error::AlreadyClosed)) => {
            Err(reason.clone().unwrap_or_else(|| "closed".into()))
        }
        Ok(Err(e)) => Err(reason.clone().unwrap_or_else(|| e.to_string())),
        Err(_) => Err(reason
            .clone()
            .unwrap_or_else(|| "The other side stopped reading.".into())),
    }
}

/// Runs the connection until it ends and says why. `on_frame` gets each text or binary frame.
/// When `first_by` is set, a connection that has sent nothing by then is closed.
pub async fn pump<S>(
    ws: &mut WebSocketStream<S>,
    queue: &mut UnboundedReceiver<Cmd>,
    first_by: Option<Instant>,
    mut on_frame: impl FnMut(Incoming),
) -> String
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut heard = false;
    let mut closing: Option<Instant> = None;
    let mut reason: Option<String> = None;

    loop {
        let first_deadline = async {
            match (closing, heard, first_by) {
                (None, false, Some(by)) => tokio::time::sleep_until(by).await,
                _ => std::future::pending().await,
            }
        };
        let close_deadline = async {
            match closing {
                Some(by) => tokio::time::sleep_until(by).await,
                None => std::future::pending().await,
            }
        };

        tokio::select! {
            cmd = queue.recv(), if closing.is_none() => {
                let mut should_close = false;
                let mut fed = false;
                let mut next = cmd;
                for i in 0..MAX_BATCH {
                    match next {
                        Some(Cmd::Text(text)) => {
                            match tokio::time::timeout(WRITE_TIMEOUT, ws.feed(Message::Text(text))).await {
                                Ok(Ok(())) => fed = true,
                                Ok(Err(e)) => return reason.unwrap_or_else(|| e.to_string()),
                                Err(_) => return reason.unwrap_or_else(|| "The other side stopped reading.".into()),
                            }
                        }
                        Some(Cmd::Binary(data)) => {
                            match tokio::time::timeout(WRITE_TIMEOUT, ws.feed(Message::Binary(data))).await {
                                Ok(Ok(())) => fed = true,
                                Ok(Err(e)) => return reason.unwrap_or_else(|| e.to_string()),
                                Err(_) => return reason.unwrap_or_else(|| "The other side stopped reading.".into()),
                            }
                        }
                        Some(Cmd::Close) | None => {
                            should_close = true;
                            break;
                        }
                    }
                    if i + 1 == MAX_BATCH {
                        break;
                    }
                    match queue.try_recv() {
                        Ok(more) => next = Some(more),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            should_close = true;
                            break;
                        }
                    }
                }
                if fed {
                    if let Err(err) = flush_with_timeout(ws, &reason).await {
                        return err;
                    }
                }
                if should_close {
                    // Frames queued just before the close (a session's `end`, for one) were
                    // flushed above; now send the WebSocket close frame and wait briefly for reply.
                    let _ = tokio::time::timeout(WRITE_TIMEOUT, ws.send(Message::Close(None))).await;
                    closing = Some(Instant::now() + CLOSE_GRACE);
                }
            }
            msg = ws.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        heard = true;
                        if closing.is_none() {
                            on_frame(Incoming::Text(text));
                        }
                    }
                    Some(Ok(Message::Binary(data))) => {
                        heard = true;
                        if closing.is_none() {
                            on_frame(Incoming::Binary(data));
                        }
                    }
                    Some(Ok(Message::Ping(_))) => {
                        // tungstenite queued the Pong internally; flush it right away.
                        if let Err(err) = flush_with_timeout(ws, &reason).await {
                            return err;
                        }
                    }
                    // tungstenite answers the close itself; flush it and wait for EOF.
                    Some(Ok(Message::Close(frame))) => {
                        reason = Some(match frame {
                            Some(f) if !f.reason.is_empty() => f.reason.to_string(),
                            _ => "closed".into(),
                        });
                        let _ = tokio::time::timeout(WRITE_TIMEOUT, ws.flush()).await;
                        if closing.is_none() {
                            closing = Some(Instant::now() + CLOSE_GRACE);
                        }
                    }
                    Some(Ok(_)) => {}
                    None | Some(Err(Error::ConnectionClosed | Error::AlreadyClosed)) => {
                        return reason.unwrap_or_else(|| "closed".into());
                    }
                    Some(Err(e)) => return reason.unwrap_or_else(|| e.to_string()),
                }
            }
            () = first_deadline => {
                reason = Some("said nothing".into());
                let _ = tokio::time::timeout(WRITE_TIMEOUT, ws.send(Message::Close(None))).await;
                closing = Some(Instant::now() + CLOSE_GRACE);
            }
            () = close_deadline => {
                return reason.unwrap_or_else(|| "closed".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::{TcpListener, TcpStream};

    #[test]
    fn pump_delivers_prequeued_burst_past_batch_limit_before_close() {
        runtime().block_on(async {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let addr = listener.local_addr().unwrap();

            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                let mut got = Vec::new();
                while let Some(msg) = ws.next().await {
                    match msg.unwrap() {
                        Message::Text(t) => got.push(t.as_str().to_owned()),
                        Message::Close(_) => {
                            let _ = ws.flush().await;
                            break;
                        }
                        _ => {}
                    }
                }
                got
            });

            let stream = TcpStream::connect(addr).await.unwrap();
            let (mut ws, _) = tokio_tungstenite::client_async(format!("ws://{addr}/"), stream)
                .await
                .unwrap();

            // Pre-queue MAX_BATCH + 1 text frames plus Close before `pump` starts so the first
            // loop turn deterministically hits the MAX_BATCH boundary.
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let count = MAX_BATCH + 1;
            for i in 0..count {
                tx.send(Cmd::Text(Utf8Bytes::from(format!("msg-{i}"))))
                    .unwrap();
            }
            tx.send(Cmd::Close).unwrap();

            let reason = pump(&mut ws, &mut rx, None, |_| {}).await;
            assert_eq!(reason, "closed");

            let got = server.await.unwrap();
            let expected: Vec<String> = (0..count).map(|i| format!("msg-{i}")).collect();
            assert_eq!(got, expected);
        });
    }
}

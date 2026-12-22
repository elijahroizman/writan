//! Many streams over one pipe: what iroh does for paired computers, for ssh's standard input and
//! output. Each request gets a stream of its own, so a big file doesn't hold up a small answer.

use futures_util::future::poll_fn;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use yamux::{Config, Connection, Mode};

pub type Stream = Compat<yamux::Stream>;

/// Opens streams on a connection the app started. Clones share it.
#[derive(Clone)]
pub struct Opener(mpsc::Sender<oneshot::Sender<Result<Stream, String>>>);

impl Opener {
    pub async fn open(&self) -> Result<Stream, String> {
        let (tx, rx) = oneshot::channel();
        let closed = || "The connection closed.".to_owned();
        self.0.send(tx).await.map_err(|_| closed())?;
        rx.await.map_err(|_| closed())?
    }

    pub fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    /// Waits until the connection ends.
    pub async fn closed(&self) {
        self.0.closed().await;
    }
}

/// The app's end of `io`. The connection works only while the returned future is polled, and ends
/// when the pipe does or the last `Opener` is dropped.
pub fn client<T>(io: T) -> (Opener, impl std::future::Future<Output = ()>)
where
    T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::channel::<oneshot::Sender<Result<Stream, String>>>(16);
    let mut conn = Connection::new(io.compat(), Config::default(), Mode::Client);
    let drive = async move {
        let mut asked: Option<oneshot::Sender<Result<Stream, String>>> = None;
        poll_fn(|cx| {
            use std::task::Poll;
            loop {
                if asked.is_none() {
                    match rx.poll_recv(cx) {
                        Poll::Ready(Some(ask)) => asked = Some(ask),
                        Poll::Ready(None) => return Poll::Ready(()),
                        Poll::Pending => {}
                    }
                }
                if asked.is_some() {
                    if let Poll::Ready(opened) = conn.poll_new_outbound(cx) {
                        let ended = opened.is_err();
                        let _ = asked
                            .take()
                            .expect("asked")
                            .send(opened.map(|s| s.compat()).map_err(|e| e.to_string()));
                        if ended {
                            return Poll::Ready(());
                        }
                        continue;
                    }
                }
                match conn.poll_next_inbound(cx) {
                    // The helper opens no streams.
                    Poll::Ready(Some(Ok(_))) => {}
                    Poll::Ready(_) => return Poll::Ready(()),
                    Poll::Pending => return Poll::Pending,
                }
            }
        })
        .await;
        // Whatever still waits hears that it's over.
        rx.close();
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            poll_fn(|cx| conn.poll_close(cx)),
        )
        .await;
    };
    (Opener(tx), drive)
}

/// The helper's end of `io`: hands each stream the app opens to `serve`, until the pipe ends.
pub async fn server<T>(io: T, mut serve: impl FnMut(Stream))
where
    T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut conn = Connection::new(io.compat(), Config::default(), Mode::Server);
    while let Some(Ok(stream)) = poll_fn(|cx| conn.poll_next_inbound(cx)).await {
        serve(stream.compat());
    }
}

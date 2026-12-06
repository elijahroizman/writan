//! The app's own connection to a relay. The web view's content security policy blocks
//! WebSockets to arbitrary hosts, so the page talks to relays through this.
//!
//! The host's app uses it too, over 127.0.0.1, so sharing and joining run the same code.

use std::time::Duration;

use tokio::net::TcpStream;
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Bytes, Utf8Bytes};

pub use super::socket::Incoming;
use super::socket::{pump, runtime, Cmd};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// A welcome holds the document and the whole edit log, so it can be much bigger than one of
/// the frames the relay accepts. This only guards against a relay sending endless data.
pub(super) const MAX_INCOMING: usize = 1 << 30;

/// A connection that's open but not yet reading, so the caller can file it away before the
/// first message or the close can arrive.
pub struct Pending {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

/// A running connection. Dropping it closes the connection.
pub struct Client {
    queue: UnboundedSender<Cmd>,
}

/// Connects asynchronously to `ws://` or `wss://` and performs the WebSocket handshake. A query
/// string (an invite link's token) isn't sent: the token goes in the hello.
pub async fn connect_async(url: &str) -> Result<Pending, String> {
    let url = url.split(['?', '#']).next().unwrap_or_default();
    let request = url.into_client_request().map_err(|e| e.to_string())?;
    let uri = request.uri();
    let tls = match uri.scheme_str() {
        Some("ws") => false,
        Some("wss") => true,
        _ => return Err(format!("{url} isn't a ws:// or wss:// address.")),
    };
    let host = uri
        .host()
        .ok_or_else(|| format!("{url} has no host."))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = uri.port_u16().unwrap_or(if tls { 443 } else { 80 });

    let addrs: Vec<std::net::SocketAddr> = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    .map_err(|_| format!("Timed out finding {host}."))?
    .map_err(|e| e.to_string())?
    .collect();

    let mut last = format!("Couldn't find {host}.");
    let mut connected = None;
    for addr in addrs {
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(s)) => {
                connected = Some(s);
                break;
            }
            Ok(Err(e)) => last = e.to_string(),
            Err(_) => last = "Connection timed out.".into(),
        }
    }
    let stream = connected.ok_or(last)?;
    stream.set_nodelay(true).map_err(|e| e.to_string())?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_INCOMING))
        .max_frame_size(Some(MAX_INCOMING));
    let (ws, _) = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        tokio_tungstenite::client_async_tls_with_config(request, stream, Some(config), None),
    )
    .await
    .map_err(|_| "WebSocket handshake timed out.".to_owned())?
    .map_err(|e| e.to_string())?;
    Ok(Pending { ws })
}

/// Synchronous wrapper around [`connect_async`] for tests and non-async callers.
pub fn connect(url: &str) -> Result<Pending, String> {
    runtime().block_on(connect_async(url))
}

impl Pending {
    /// Starts reading on an async task. `on_frame` gets each text or binary frame; `on_closed`
    /// gets why the connection ended, once, after the last frame.
    pub fn run_frames(
        self,
        mut on_frame: impl FnMut(Incoming) + Send + 'static,
        on_closed: impl FnOnce(String) + Send + 'static,
    ) -> Result<Client, String> {
        let (queue, mut rx) = mpsc::unbounded_channel();
        let mut ws = self.ws;
        runtime().spawn(async move {
            let reason = pump(&mut ws, &mut rx, None, &mut on_frame).await;
            on_closed(reason);
        });
        Ok(Client { queue })
    }

    /// Starts reading text frames on an async task (convenience wrapper for text-only callers).
    pub fn run(
        self,
        mut on_text: impl FnMut(&str) + Send + 'static,
        on_closed: impl FnOnce(String) + Send + 'static,
    ) -> Result<Client, String> {
        self.run_frames(
            move |frame| {
                if let Incoming::Text(text) = frame {
                    on_text(text.as_str());
                }
            },
            on_closed,
        )
    }
}

impl Client {
    /// Queues a text frame. False once the connection has ended.
    pub fn send(&self, text: String) -> bool {
        self.queue.send(Cmd::Text(Utf8Bytes::from(text))).is_ok()
    }

    /// Queues a binary envelope frame. False once the connection has ended.
    pub fn send_binary(&self, data: Bytes) -> bool {
        self.queue.send(Cmd::Binary(data)).is_ok()
    }

    /// Sends what's queued, then closes.
    pub fn close(&self) {
        let _ = self.queue.send(Cmd::Close);
    }
}

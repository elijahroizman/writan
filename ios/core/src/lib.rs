//! Native clients for the existing Writan desktop protocols. The Swift owner drops
//! a connection when its folder browser or document closes.
use iroh::{
    endpoint::{presets, Connection, RecvStream, SendStream},
    Endpoint, EndpointAddr, EndpointId, SecretKey,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::timeout};

#[allow(dead_code)]
#[path = "../../../src-tauri/src/remote/proto.rs"]
mod wire;
use wire::{read_frame, read_json, write_frame, write_json};
uniffi::setup_scaffolding!();

const DIAL: Duration = Duration::from_secs(20);
const APPROVAL: Duration = Duration::from_secs(75);
const LIMIT: usize = 64 << 20;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum Failure {
    #[error("{message}")]
    Rejected { message: String },
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Rejected { message }
    }
}
impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        message.to_string().into()
    }
}

#[derive(Deserialize)]
struct PairInvite {
    addr: EndpointAddr,
    pair: bool,
    key: String,
}
#[derive(Deserialize)]
struct Approved {
    ok: bool,
    name: String,
    host: Option<EndpointId>,
    addr: Option<EndpointAddr>,
    error: String,
}

async fn identity(key: &[u8]) -> Result<Endpoint, Failure> {
    let secret = SecretKey::from_bytes(key.try_into().map_err(|_| "Invalid device identity.")?);
    let endpoint = || Endpoint::builder(presets::N0).secret_key(secret.clone());
    match endpoint().bind().await {
        // Some networks and simulators deny the UDP sockets for direct paths.
        // Keep the same identity and iroh relay transport in that case.
        Err(iroh::endpoint::BindError::Sockets { .. }) => endpoint()
            .clear_ip_transports()
            .bind()
            .await
            .map_err(|e| e.to_string().into()),
        result => result.map_err(|e| e.to_string().into()),
    }
}
async fn connect(
    ep: &Endpoint,
    addr: EndpointAddr,
    protocol: &[u8],
) -> Result<Connection, Failure> {
    timeout(DIAL, ep.connect(addr, protocol))
        .await
        .map_err(|_| "Connection timed out.")?
        .map_err(|_| "Couldn’t reach the computer. Check that Writan is open.".into())
}
async fn open(conn: &Connection) -> Result<(SendStream, RecvStream), Failure> {
    conn.open_bi().await.map_err(|e| e.to_string().into())
}

#[derive(uniffi::Object)]
pub struct Pairing {
    _endpoint: Endpoint,
    _connection: Connection,
    stream: Mutex<Option<SendStream>>,
    record: String,
}
#[uniffi::export(async_runtime = "tokio")]
pub async fn pair(key: Vec<u8>, entry: String, name: String) -> Result<Arc<Pairing>, Failure> {
    let invite: PairInvite =
        serde_json::from_str(&entry).map_err(|_| "Use a computer pairing code.")?;
    if !invite.pair {
        return Err("Use a computer pairing code.".into());
    }
    let ep = identity(&key).await?;
    let host = SecretKey::from_bytes(&Sha256::digest(&key).into()).public();
    let conn = connect(&ep, invite.addr, b"writan/pair/1").await?;
    let (mut send, mut recv) = open(&conn).await?;
    write_json(
        &mut send,
        &json!({"key":invite.key,"name":name,"client":ep.id(),"host":host}),
    )
    .await?;
    let reply: Approved = timeout(APPROVAL, read_json(&mut recv, 16 << 10))
        .await
        .map_err(|_| "Pairing timed out.")??;
    if !reply.ok {
        return Err(reply.error.into());
    }
    let id = reply.host.ok_or("Missing computer ID.")?;
    let addr = reply.addr.unwrap_or_else(|| EndpointAddr::new(id));
    if addr.id != id {
        return Err("Unexpected computer ID.".into());
    }
    let record = json!({"name":reply.name,"id":id.to_string(),"addr":addr}).to_string();
    Ok(Arc::new(Pairing {
        _endpoint: ep,
        _connection: conn,
        stream: Mutex::new(Some(send)),
        record,
    }))
}
#[uniffi::export(async_runtime = "tokio")]
impl Pairing {
    pub fn record(&self) -> String {
        self.record.clone()
    }
    pub async fn confirm(&self, saved: bool) -> Result<(), Failure> {
        let mut send = self
            .stream
            .lock()
            .await
            .take()
            .ok_or("Already confirmed.")?;
        write_json(&mut send, &json!({"saved":saved})).await?;
        let _ = send.finish();
        let _ = timeout(Duration::from_secs(2), send.stopped()).await;
        Ok(())
    }
}

#[derive(uniffi::Object)]
pub struct Computer {
    _endpoint: Endpoint,
    connection: Connection,
}
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_computer(key: Vec<u8>, record: String) -> Result<Arc<Computer>, Failure> {
    #[derive(Deserialize)]
    struct Machine {
        id: EndpointId,
        addr: EndpointAddr,
    }
    let machine: Machine =
        serde_json::from_str(&record).map_err(|_| "Pair this computer again.")?;
    if machine.id != machine.addr.id {
        return Err("Unexpected computer ID.".into());
    }
    let ep = identity(&key).await?;
    let conn = connect(&ep, machine.addr, wire::ALPN).await?;
    Ok(Arc::new(Computer {
        _endpoint: ep,
        connection: conn,
    }))
}

impl Computer {
    async fn response(&self, request: wire::Request) -> Result<(Value, RecvStream), Failure> {
        let (mut send, mut recv) = open(&self.connection).await?;
        let data = serde_json::to_vec(&request).map_err(|_| "Invalid request.")?;
        if data.len() > wire::MAX_REQUEST {
            return Err("Path is too long.".into());
        }
        write_frame(&mut send, &data).await?;
        let _ = send.finish();
        let reply: wire::Response = read_json(&mut recv, wire::MAX_ANSWER).await?;
        if let Some(error) = reply.error {
            return Err(error.into());
        }
        Ok((reply.value, recv))
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Computer {
    pub async fn request(&self, operation: String, path: String) -> Result<Vec<u8>, Failure> {
        let request = match operation.as_str() {
            "hello" => wire::Request::Hello,
            "list" => wire::Request::List { path },
            _ => return Err("Unknown operation.".into()),
        };
        let (answer, _) = timeout(Duration::from_secs(90), self.response(request))
            .await
            .map_err(|_| "Transfer timed out.")??;
        Ok(answer.to_string().into_bytes())
    }

    // The Swift caller owns a unique temporary directory, removed on error or cancellation.
    pub async fn read_to_file(&self, path: String, destination: String) -> Result<(), Failure> {
        use tokio::io::AsyncWriteExt;
        timeout(Duration::from_secs(90), async {
            let (size, mut recv) = self.response(wire::Request::Read { path }).await?;
            let size = size.as_u64().ok_or("Invalid file size.")?;
            if size > LIMIT as u64 {
                return Err("Choose a file under 64 MB.".into());
            }
            let mut header = [0; 4];
            recv.read_exact(&mut header)
                .await
                .map_err(|_| "Transfer interrupted.")?;
            if u32::from_be_bytes(header) as u64 != size {
                return Err("Incorrect file size.".into());
            }
            let mut file = tokio::fs::File::create_new(destination)
                .await
                .map_err(|_| "Could not create a local copy.")?;
            let mut left = size as usize;
            let mut buffer = vec![0; left.min(64 * 1024)];
            while left > 0 {
                let count = left.min(buffer.len());
                recv.read_exact(&mut buffer[..count])
                    .await
                    .map_err(|_| "Incomplete transfer.")?;
                file.write_all(&buffer[..count])
                    .await
                    .map_err(|_| "Could not save a local copy.")?;
                left -= count;
            }
            file.flush()
                .await
                .map_err(|_| Failure::from("Could not finish saving."))
        })
        .await
        .map_err(|_| "Transfer timed out.")?
    }
}

#[derive(uniffi::Object)]
pub struct Guest {
    _endpoint: Endpoint,
    connection: Connection,
    writer: Mutex<SendStream>,
    reader: Mutex<RecvStream>,
    token: String,
    seat: String,
}
#[uniffi::export(async_runtime = "tokio")]
pub async fn join_room(
    entry: String,
    name: String,
    seat: Option<String>,
    resume: bool,
) -> Result<Arc<Guest>, Failure> {
    #[derive(Deserialize)]
    struct Invite {
        addr: EndpointAddr,
        session: String,
        key: String,
    }
    let invite: Invite = serde_json::from_str(&entry).map_err(|_| "Use a document invitation.")?;
    let ep = Endpoint::bind(presets::N0)
        .await
        .map_err(|e| e.to_string())?;
    let connection = connect(&ep, invite.addr, b"writan/collab/1").await?;
    let (mut send, mut recv) = open(&connection).await?;
    let mut hello = json!({"name":name,"key":invite.key,"session":invite.session});
    if let Some(id) = seat {
        hello["seat"] = json!(id)
    }
    if resume {
        hello["resume"] = json!(true)
    }
    write_json(&mut send, &hello).await?;
    let mut wait = DIAL;
    loop {
        let answer: Value = timeout(wait, read_json(&mut recv, 4096))
            .await
            .map_err(|_| "The host didn’t respond.")??;
        if answer["ok"] == true {
            return Ok(Arc::new(Guest {
                _endpoint: ep,
                connection,
                writer: Mutex::new(send),
                reader: Mutex::new(recv),
                token: answer["token"].as_str().unwrap_or_default().into(),
                seat: answer["seat"].as_str().unwrap_or_default().into(),
            }));
        }
        if answer["waiting"] != true {
            return Err(answer["message"]
                .as_str()
                .unwrap_or("Couldn’t join.")
                .into());
        }
        wait = APPROVAL;
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl Guest {
    pub fn seat(&self) -> String {
        self.seat.clone()
    }
    pub fn token(&self) -> String {
        self.token.clone()
    }
    pub async fn next(&self, first: bool) -> Result<Vec<u8>, Failure> {
        read_frame(
            &mut *self.reader.lock().await,
            if first { wire::MAX_FILE } else { LIMIT },
        )
        .await?
        .ok_or_else(|| "Connection closed.".into())
    }
    pub async fn write(&self, text: String) -> Result<(), Failure> {
        if text.len() > LIMIT {
            return Err("Message too large.".into());
        }
        timeout(
            Duration::from_secs(30),
            write_frame(&mut *self.writer.lock().await, text.as_bytes()),
        )
        .await
        .map_err(|_| "The host stopped responding.")??;
        Ok(())
    }
    pub async fn close(&self) {
        let mut send = self.writer.lock().await;
        let _ = send.finish();
        let _ = timeout(Duration::from_secs(2), send.stopped()).await;
        self.connection.close(0u32.into(), b"");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn join_wait_resume_and_leave() {
        let host = Endpoint::builder(presets::N0)
            .alpns(vec![b"writan/collab/1".to_vec()])
            .bind()
            .await
            .unwrap();
        let entry = json!({"addr":host.addr(),"session":"doc","key":"code"}).to_string();
        let serve = tokio::spawn(async move {
            for resume in [false, true] {
                let conn = host.accept().await.unwrap().await.unwrap();
                let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                let hello: Value = read_json(&mut recv, wire::MAX_REQUEST).await.unwrap();
                assert_eq!(hello["session"], "doc");
                if resume {
                    assert_eq!(hello["resume"], true);
                    assert_eq!(hello["seat"], "saved-seat");
                } else {
                    assert_eq!(hello["key"], "code");
                    write_json(&mut send, &json!({"waiting":true}))
                        .await
                        .unwrap();
                }
                write_json(
                    &mut send,
                    &json!({"ok":true,"token":"room","seat":"saved-seat"}),
                )
                .await
                .unwrap();
                write_frame(&mut send, &[1, 2, 3]).await.unwrap();
                assert_eq!(
                    read_frame(&mut recv, 1024).await.unwrap().unwrap(),
                    b"change"
                );
                write_frame(&mut send, b"saved").await.unwrap();
                assert!(read_frame(&mut recv, 1024).await.unwrap().is_none());
            }
        });
        let mut seat = None;
        for resume in [false, true] {
            let guest = join_room(entry.clone(), "Phone".into(), seat, resume)
                .await
                .unwrap();
            assert_eq!(guest.token(), "room");
            seat = Some(guest.seat());
            assert_eq!(guest.next(true).await.unwrap(), [1, 2, 3]);
            guest.write("change".into()).await.unwrap();
            assert_eq!(guest.next(false).await.unwrap(), b"saved");
            guest.close().await;
        }
        timeout(Duration::from_secs(5), serve)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn pair_reconnect_browse_and_read() {
        let host = Endpoint::builder(presets::N0)
            .alpns(vec![b"writan/pair/1".to_vec(), wire::ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let invite = json!({"addr":host.addr(),"key":"test","pair":true}).to_string();
        let serve = tokio::spawn(async move {
            let first = host.accept().await.unwrap().await.unwrap();
            let (mut send, mut recv) = first.accept_bi().await.unwrap();
            let hello: Value = read_json(&mut recv, wire::MAX_REQUEST).await.unwrap();
            assert_eq!(hello["key"], "test");
            assert_eq!(hello["client"], json!(first.remote_id()));
            write_json(&mut send, &json!({"ok":true,"name":"Test Mac","host":host.id(),"addr":host.addr(),"error":""})).await.unwrap();
            send.finish().unwrap();
            let saved: Value = read_json(&mut recv, 1024).await.unwrap();
            assert_eq!(saved["saved"], true);
            let second = host.accept().await.unwrap().await.unwrap();
            assert_eq!(first.remote_id(), second.remote_id());
            let (mut send, mut recv) = second.accept_bi().await.unwrap();
            let op: wire::Request = read_json(&mut recv, wire::MAX_REQUEST).await.unwrap();
            assert!(matches!(op, wire::Request::Hello));
            let roots = wire::Hello {
                name: "Test Mac".into(),
                folders: vec!["/Projects".into(), "/Reports".into()],
                version: "1".into(),
            };
            write_json(&mut send, &json!({"value": roots}))
                .await
                .unwrap();
            send.finish().unwrap();

            let (mut send, mut recv) = second.accept_bi().await.unwrap();
            let op: wire::Request = read_json(&mut recv, wire::MAX_REQUEST).await.unwrap();
            assert!(matches!(op, wire::Request::List { path } if path == "/Projects"));
            let item = json!({"name":"Demo.txt","path":"/Projects/Demo.txt","isDir":false});
            write_json(&mut send, &json!({"value": [item]}))
                .await
                .unwrap();
            send.finish().unwrap();

            let (mut send, mut recv) = second.accept_bi().await.unwrap();
            let op: wire::Request = read_json(&mut recv, wire::MAX_REQUEST).await.unwrap();
            assert!(matches!(op, wire::Request::Read { path } if path == "/Projects/Demo.txt"));
            write_json(&mut send, &json!({"value":150_000}))
                .await
                .unwrap();
            write_frame(&mut send, &vec![7u8; 150_000]).await.unwrap();
            send.finish().unwrap();
            let _ = send.stopped().await;
        });
        let key = vec![43; 32];
        let pending = pair(key.clone(), invite, "Test phone".into())
            .await
            .unwrap();
        let record = pending.record();
        pending.confirm(true).await.unwrap();
        drop(pending);
        let client = open_computer(key, record).await.unwrap();
        assert!(client.request("write".into(), "".into()).await.is_err());
        // Browse discovers the roots then uses the same connection for listing and reading.
        let response = client.request("hello".into(), "".into()).await.unwrap();
        let hello: wire::Hello = serde_json::from_slice(&response).unwrap();
        assert_eq!(hello.folders, ["/Projects", "/Reports"]);
        let response = client
            .request("list".into(), hello.folders[0].clone())
            .await
            .unwrap();
        let entries: Vec<Value> = serde_json::from_slice(&response).unwrap();
        assert_eq!(entries[0]["isDir"], false);
        let path = entries[0]["path"].as_str().unwrap();
        let dest = std::env::temp_dir().join(format!("writan-ios-{}-test", std::process::id()));
        client
            .read_to_file(path.into(), dest.to_string_lossy().into_owned())
            .await
            .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), vec![7u8; 150_000]);
        std::fs::remove_file(dest).unwrap();
        serve.await.unwrap();
    }
}

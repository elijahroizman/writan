//! Client for the desktop's remote/pair.rs and remote/proto.rs. The phone only reads
//! files. Closing the browser releases the connection and its iroh endpoint.
use super::{error, read_frame_into, write_frame, APPROVAL, HANDSHAKE};
use iroh::endpoint::{presets, Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use n0_future::time::timeout;
use serde::Deserialize;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

const PAIR: &[u8] = b"writan/pair/1";
const FILES: &[u8] = b"writan/files/1";

#[derive(Deserialize)]
struct Invite {
    addr: EndpointAddr,
    pair: bool,
    key: String,
}

#[derive(Deserialize)]
struct Approval {
    ok: bool,
    name: String,
    host: Option<EndpointId>,
    addr: Option<EndpointAddr>,
    error: String,
}

async fn endpoint(key: &[u8]) -> Result<Endpoint, String> {
    let key = SecretKey::from_bytes(key.try_into().map_err(|_| "Invalid device identity.")?);
    Endpoint::builder(presets::N0).secret_key(key).bind().await.map_err(|e| e.to_string())
}

async fn dial(ep: &Endpoint, addr: EndpointAddr, protocol: &[u8]) -> Result<Connection, String> {
    timeout(HANDSHAKE, ep.connect(addr, protocol))
        .await
        .map_err(|_| "The computer didn’t respond. Check that it is online.")?
        .map_err(|_| "Couldn’t connect. Check Writan on the other computer.".into())
}

async fn send_request(conn: &Connection, body: Value) -> Result<(SendStream, RecvStream), String> {
    let (mut send, recv) = conn.open_bi().await.map_err(|e| e.to_string())?;
    let bytes = body.to_string();
    if bytes.len() > 64 << 10 {
        return Err("Request too large.".into());
    }
    write_frame(&mut send, bytes.as_bytes()).await?;
    Ok((send, recv))
}

#[wasm_bindgen(js_name = pairComputer)]
pub async fn pair_computer(key: &[u8], host_key: &[u8], entry: &str, name: &str, save: js_sys::Function) -> Result<(), JsValue> {
    let invite: Invite = serde_json::from_str(entry).map_err(|_| error("Use a computer pairing code."))?;
    if !invite.pair {
        return Err(error("Use a computer pairing code.").into());
    }
    let ep = endpoint(key).await.map_err(error)?;
    let host = SecretKey::from_bytes(host_key.try_into().map_err(|_| error("Invalid device identity."))?).public();
    let conn = dial(&ep, invite.addr, PAIR).await.map_err(error)?;
    let (mut send, mut recv) = send_request(
        &conn,
        json!({
            "key":invite.key, "name":name, "client":ep.id(), "host":host
        }),
    )
    .await
    .map_err(error)?;
    let mut data = Vec::new();
    timeout(APPROVAL, read_frame_into(&mut recv, 16 << 10, &mut data))
        .await
        .map_err(|_| error("The pairing request timed out."))?
        .map_err(error)?;
    let reply: Approval = serde_json::from_slice(&data).map_err(|_| error("Invalid pairing response."))?;
    if !reply.ok {
        return Err(error(reply.error).into());
    }
    let host = reply.host.ok_or_else(|| error("Missing computer ID."))?;
    let addr = reply.addr.unwrap_or_else(|| EndpointAddr::new(host));
    if addr.id != host {
        return Err(error("Unexpected computer ID.").into());
    }
    let record = json!({"name":reply.name, "id":host.to_string(), "addr":addr});
    // The desktop waits for durable storage before it commits the pairing.
    let result = save.call1(&JsValue::NULL, &JsValue::from_str(&record.to_string()));
    write_frame(&mut send, json!({"saved":result.is_ok()}).to_string().as_bytes()).await.map_err(error)?;
    let _ = send.finish();
    let _ = timeout(std::time::Duration::from_secs(2), send.stopped()).await;
    result.map(|_| ())
}

#[wasm_bindgen]
pub struct Computer {
    ep: Endpoint,
    conn: Connection,
}

#[wasm_bindgen(js_name = openComputer)]
pub async fn open_computer(key: &[u8], address: &str) -> Result<Computer, JsError> {
    let addr = serde_json::from_str(address).map_err(|_| error("Pair this computer again."))?;
    let ep = endpoint(key).await.map_err(error)?;
    let conn = dial(&ep, addr, FILES).await.map_err(error)?;
    Ok(Computer { ep, conn })
}

#[wasm_bindgen]
impl Computer {
    /// Only hello, list and read are supported. A read returns a local working copy.
    pub async fn request(&self, op: &str, path: &str) -> Result<Vec<u8>, JsError> {
        if !matches!(op, "hello" | "list" | "read") {
            return Err(error("Unknown request."));
        }
        timeout(std::time::Duration::from_secs(90), async {
            let (mut send, mut recv) = send_request(&self.conn, json!({"op":op, "path":path})).await?;
            let _ = send.finish();
            let mut data = Vec::new();
            read_frame_into(&mut recv, 16 << 20, &mut data).await?;
            let reply: Value = serde_json::from_slice(&data).map_err(|_| "Invalid response.")?;
            if let Some(message) = reply["error"].as_str() {
                return Err(message.to_owned());
            }
            if op != "read" {
                return Ok(reply["value"].to_string().into_bytes());
            }
            let len = reply["value"].as_u64().ok_or("Invalid file size.")?;
            if len > MAX_COPY {
                return Err("Choose a file under 64 MB on this device.".into());
            }
            if !read_frame_into(&mut recv, len as usize, &mut data).await? || data.len() as u64 != len {
                return Err("The file transfer was interrupted.".into());
            }
            Ok(data)
        })
        .await
        .map_err(|_| error("Transfer timed out."))?
        .map_err(error)
    }

    pub fn close(&self) {
        self.conn.close(0u32.into(), b"");
        let ep = self.ep.clone();
        wasm_bindgen_futures::spawn_local(async move { ep.close().await });
    }
}

// A phone must hold the decoded file and a second copy while importing it.
const MAX_COPY: u64 = 64 << 20;

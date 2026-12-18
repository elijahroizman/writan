//! A connection belongs to its file. Tab switches and reordering cannot
//! redirect outstanding operations to the active document.
use super::*;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use writan_services::{
    Services,
    collab::{self, Frame, relay},
    remote::client,
};

const JOIN: &str = "Join shared file…";

#[derive(Default)]
struct Connection {
    id: Option<u32>,
    session: Option<String>,
    code: Option<String>,
    local: bool,
    #[cfg(test)]
    local_credentials: Option<(String, String)>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            collab::collab_close(id)
        }
        if let Some(session) = self.session.take() {
            client::end_share(session)
        }
    }
}

pub struct Live {
    client: String,
    connection: Option<Connection>,
    peers: std::collections::BTreeMap<String, String>,
    chat: std::collections::VecDeque<String>,
    unread: usize,
    snapshot: Option<crate::recovery::Revision>,
    /// Each peer's color, and where their caret is (their engine's presence).
    colors: std::collections::BTreeMap<String, String>,
    places: std::collections::BTreeMap<String, Value>,
    /// The presence last sent, and when, so moving the caret sends at most every 50 ms.
    presence: Option<(String, std::time::Instant)>,
}

/// Someone else's place in a shared document: their name, color and presence.
pub struct Place<'a> {
    pub name: &'a str,
    pub color: u32,
    pub at: &'a Value,
}

/// Moving the caret sends where it is at most this often, as on main.
const PRESENCE_EVERY: std::time::Duration = std::time::Duration::from_millis(50);
struct Start {
    services: Services,
    file: String,
    bytes: Vec<u8>,
    private: bool,
    internet: bool,
}
struct Welcome {
    connection: Connection,
    events: UnboundedReceiver<Frame>,
    payload: Vec<u8>,
    message: Value,
}
fn message(frame: Frame) -> Result<(Value, Vec<u8>), String> {
    match frame {
        Frame::Closed(reason) => Err(reason),
        Frame::Text(text) => Ok((
            serde_json::from_str(&text).map_err(|e| e.to_string())?,
            vec![],
        )),
        Frame::Binary(data) => {
            let (header, payload) =
                relay::decode_binary_envelope(&data).ok_or("Invalid shared document")?;
            Ok((
                serde_json::from_str(header).map_err(|e| e.to_string())?,
                payload.to_vec(),
            ))
        }
    }
}
fn supported(kind: &str) -> bool {
    matches!(kind, "docx" | "pptx" | "xlsx")
}
async fn handshake(
    client_id: String,
    name: String,
    code: String,
    start: Option<Start>,
) -> Result<Welcome, String> {
    let (send, mut events) = unbounded_channel();
    let mut connection = Connection::default();
    let mut hello = json!({"t":"hello","v":1,"binary":true,"client":client_id,"clientKey":collab::random_text(24)?,"name":name,"color":"#3275dc"});
    let (id, bytes) = if let Some(start) = start {
        let kind = file::extension(&start.file);
        let info = collab::collab_share(
            start.services,
            start.file.clone(),
            kind.clone(),
            Some(start.internet),
            Some(start.private),
        )
        .await?;
        connection.session = Some(info.session);
        if let Some(p) = info.published {
            connection.code = Some(p.code);
            connection.local = !p.internet;
        }
        #[cfg(test)]
        {
            connection.local_credentials = Some((info.local_url.clone(), info.token.clone()));
        }
        let id = collab::collab_connect(info.local_url, send).await?;
        hello["token"] = info.token.into();
        hello["hostKey"] = info.host_key.into();
        hello["snapshot"] = json!({"name":start.file,"kind":kind});
        (
            id,
            relay::encode_binary_envelope(&hello.to_string(), &start.bytes).to_vec(),
        )
    } else {
        let url = collab::collab_find(code).await?;
        let info = collab::collab_connect_p2p(url, name, None, None, None, None, send).await?;
        hello["token"] = info.token.into();
        (info.conn, hello.to_string().into_bytes())
    };
    connection.id = Some(id);
    collab::collab_send(id, bytes)?;
    let frame = tokio::time::timeout(std::time::Duration::from_secs(30), events.recv())
        .await
        .map_err(|_| "Timed out opening the shared document")?
        .ok_or("The host disconnected")?;
    let (message, payload) = message(frame)?;
    if message["t"] != "welcome" || message["client"] != client_id {
        return Err(message["message"]
            .as_str()
            .unwrap_or("The shared document was declined")
            .into());
    }
    Ok(Welcome {
        connection,
        events,
        message,
        payload,
    })
}

// The three editing engines expose the same ordered operation protocol.
macro_rules! editor {
    ($file:expr, $view:ident, $expr:expr) => {
        match $file {
            File::Word(tab) => {
                let $view = &mut tab.doc;
                $expr
            }
            File::Other(n) => match &mut n.model {
                Model::Sheet($view) => $expr,
                Model::Slides($view) => $expr,
                _ => unreachable!("only Office documents join a session"),
            },
        }
    };
}
impl Live {
    fn remember(&mut self, message: String) {
        // Keep the same history window as the relay, owned by this tab.
        if self.chat.len() >= 100 {
            self.chat.pop_front();
        }
        self.chat.push_back(message);
    }
    fn peer(&mut self, msg: &Value) {
        if let (Some(id), Some(name)) = (msg["client"].as_str(), msg["name"].as_str()) {
            self.peers.insert(id.into(), name.into());
            if let Some(color) = msg["color"].as_str() {
                self.colors.insert(id.into(), color.into());
            }
            if !msg["presence"].is_null() {
                self.places.insert(id.into(), msg["presence"].clone());
            }
        }
    }
    /// Everyone else's places.
    pub fn places(&self) -> Vec<Place<'_>> {
        self.places
            .iter()
            .filter(|(id, _)| **id != self.client)
            .map(|(id, at)| Place {
                name: self.peers.get(id).map(String::as_str).unwrap_or("Someone"),
                color: self
                    .colors
                    .get(id)
                    .and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())
                    .unwrap_or(0x3275dc),
                at,
            })
            .collect()
    }
    fn receive_chat(&mut self, msg: &Value) {
        if let (Some(name), Some(text)) = (msg["name"].as_str(), msg["text"].as_str()) {
            self.remember(format!("{name} · {text}"));
        }
    }
}
impl File {
    fn live(&self) -> Option<&Live> {
        match self {
            Self::Word(t) => t.sharing.as_ref(),
            Self::Other(n) => n.sharing.as_ref(),
        }
    }
    fn slot(&mut self) -> &mut Option<Live> {
        match self {
            Self::Word(t) => &mut t.sharing,
            Self::Other(n) => &mut n.sharing,
        }
    }
    pub fn sharing_label(&self) -> String {
        let Some(live) = self.live() else {
            return "Share".into();
        };
        let Some(link) = live.connection.as_ref() else {
            return "Connecting…".into();
        };
        let label = match link.code.as_ref() {
            Some(code) => format!(
                "{}{} · {}",
                if link.local { "LAN " } else { "" },
                code,
                live.peers.len() + 1
            ),
            None => format!("Sharing · {}", live.peers.len() + 1),
        };
        if live.unread > 0 {
            format!("{label} · {} new", live.unread)
        } else {
            label
        }
    }
    pub fn share_summary(&self) -> Vec<String> {
        let Some(l) = self.live() else {
            return Vec::new();
        };
        let mut lines = vec![self.sharing_label()];
        lines.extend(l.peers.values().cloned());
        lines.extend(l.chat.iter().rev().cloned());
        lines
    }
    pub fn lost_edits(&self) -> Value {
        if self.live().is_none() {
            return Value::Null;
        }
        match self {
            Self::Word(t) => t.doc.collab_lost(),
            Self::Other(n) => match &n.model {
                Model::Sheet(v) => v.collab_lost(),
                Model::Slides(v) => v.collab_lost(),
                _ => Value::Null,
            },
        }
    }
    fn attach(&mut self, id: String, snapshot: Option<crate::recovery::Revision>) {
        *self.slot() = Some(Live {
            client: id,
            connection: None,
            peers: Default::default(),
            chat: Default::default(),
            unread: 0,
            snapshot,
            colors: Default::default(),
            places: Default::default(),
            presence: None,
        });
    }
    /// Where the other copies are, as their editors report it.
    pub fn places(&self) -> Vec<Place<'_>> {
        self.live().map(Live::places).unwrap_or_default()
    }
    /// Tells the others where this copy is, as main's sendPresence does, when it moved.
    /// Word sends its caret from `flush_share`; other editors call this.
    pub fn send_place(&mut self, at: String) -> Result<(), String> {
        let Some(live) = self.slot().as_mut() else {
            return Ok(());
        };
        let Some(conn) = live.connection.as_ref().and_then(|c| c.id) else {
            return Ok(());
        };
        if live.presence.as_ref().is_some_and(|(was, _)| *was == at) {
            return Ok(());
        }
        let frame = format!(r#"{{"t":"presence","data":{at}}}"#);
        live.presence = Some((at, std::time::Instant::now()));
        collab::collab_send(conn, frame.into_bytes())
    }
    pub fn detach_share(&mut self) {
        if self.slot().take().is_some_and(|l| l.connection.is_some()) {
            editor!(self, v, v.collab_stop())
        }
    }
    pub fn flush_share(&mut self) -> Result<(), String> {
        let Some(conn) = self.live().and_then(|s| s.connection.as_ref()?.id) else {
            return Ok(());
        };
        let mut sent = false;
        while let Some(mut op) = editor!(self, v, v.collab_take()) {
            op["t"] = json!("op");
            collab::collab_send(conn, op.to_string().into_bytes())?;
            sent = true;
        }
        // Then where the caret is, if it changed, so the others can draw it.
        if let File::Word(t) = self
            && let Some(live) = t.sharing.as_mut()
        {
            let at = t.doc.collab_presence().to_string();
            let due = live
                .presence
                .as_ref()
                .is_none_or(|(was, when)| *was != at && (sent || when.elapsed() >= PRESENCE_EVERY));
            if due {
                collab::collab_send(
                    conn,
                    format!(r#"{{"t":"presence","data":{at}}}"#).into_bytes(),
                )?;
                live.presence = Some((at, std::time::Instant::now()));
            }
        }
        Ok(())
    }
    fn apply_shared(&mut self, msg: &Value) -> Result<(), String> {
        match msg["t"].as_str() {
            Some("op") => {
                // Who changed which paragraph, for its last-change tip, as main's followSharedEdits.
                let from = msg["client"].as_str().unwrap_or_default().to_owned();
                if let File::Word(t) = self
                    && let Some(live) = t.sharing.as_ref()
                    && !from.is_empty()
                    && from != live.client
                {
                    let who = crate::ui::word_history::Who::Peer(
                        live.peers
                            .get(&from)
                            .cloned()
                            .unwrap_or_else(|| "Someone".into()),
                    );
                    let before = t.doc.paragraph_states();
                    t.doc.collab_receive(msg);
                    let after = t.doc.paragraph_states();
                    t.history.seen.note(&before, &after, who);
                } else {
                    editor!(self, v, v.collab_receive(msg));
                }
                self.flush_share()?;
            }
            Some("join") => {
                if let Some(live) = self.slot() {
                    live.peer(msg)
                }
            }
            Some("presence") => {
                if let Some(live) = self.slot()
                    && let Some(id) = msg["client"].as_str()
                {
                    live.places.insert(id.into(), msg["data"].clone());
                }
            }
            Some("leave") => {
                if let Some(live) = self.slot() {
                    let id = msg["client"].as_str().unwrap_or_default();
                    live.peers.remove(id);
                    live.places.remove(id);
                    live.colors.remove(id);
                }
            }
            Some("say") => {
                if let Some(live) = self.slot() {
                    live.receive_chat(msg);
                    live.unread += 1;
                }
            }
            Some("end" | "error") => {
                return Err(msg["message"]
                    .as_str()
                    .unwrap_or("The shared session ended")
                    .into());
            }
            _ => {}
        }
        Ok(())
    }
}

impl Workspace {
    pub fn is_sharing_dialog(&self) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|(name, _, _)| name == JOIN)
    }
    pub fn sharing_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((_, code, who)) = self.dialog.as_ref() else {
            return;
        };
        let code = code.read(cx).value().trim().to_owned();
        let name = who
            .as_ref()
            .map(|n| n.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) || name.is_empty() {
            self.status = "Enter the six-digit code and your display name".into();
        } else {
            self.dialog = None;
            self.focus_editor(w, cx);
            if let Err(e) = self.begin_session(Some((code, name)), true, w, cx) {
                self.status = e.to_string()
            }
        }
        cx.notify();
    }
    pub fn share_action(
        &mut self,
        cmd: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if cmd == JOIN {
            let code = cx.new(|cx| InputState::new(w, cx).placeholder("Six-digit code"));
            let name = cx.new(|cx| InputState::new(w, cx).placeholder("Display name"));
            code.focus_handle(cx).focus(w, cx);
            self.dialog = Some((JOIN.into(), code, Some(name)));
            return Ok(());
        }
        let tab = self
            .tabs
            .get_mut(self.active)
            .ok_or_else(|| anyhow::anyhow!("Open a document to share"))?;
        ensure!(
            supported(&file::extension(tab.name())),
            "Save as DOCX, PPTX or XLSX to share this document"
        );
        match cmd {
            "Share" | "Share…" => {
                if let Some(l) = tab.slot() {
                    l.unread = 0
                }
                self.menu = match tab.live() {
                    Some(l) if l.connection.is_none() => "Connecting",
                    Some(l) if l.connection.as_ref().is_some_and(|c| c.session.is_none()) => {
                        "Guest"
                    }
                    Some(_) => "Hosting",
                    None => "Share",
                }
                .into()
            }
            "Share this file" | "Share on this network" => {
                self.begin_session(None, cmd == "Share this file", w, cx)?
            }
            _ if tab.live().is_some()
                && (cmd.starts_with("Restore change ") || cmd.starts_with("Dismiss change ")) =>
            {
                let id = cmd
                    .split_whitespace()
                    .last()
                    .unwrap_or_default()
                    .parse::<u64>()?;
                if cmd.starts_with("Restore") {
                    ensure!(
                        editor!(tab, v, v.collab_restore(id)),
                        "Can no longer restore this change"
                    )
                } else {
                    editor!(tab, v, v.collab_dismiss(id))
                }
            }
            "Copy join code" => {
                if let Some(code) = tab.live().and_then(|l| l.connection.as_ref()?.code.clone()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(code));
                    self.status = "Join code copied".into()
                }
            }
            "Stop sharing" | "Leave session" => {
                tab.detach_share();
                self.status = "Disconnected. Local edits kept.".into()
            }
            _ => bail!("Unknown sharing command"),
        }
        Ok(())
    }
    // The LAN and internet endpoints are each shared across all hosted files.
    // Route an approval by the relay's session, even when another tab has focus.
    fn approvals(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Services {
        if let Some(services) = &self.approvals {
            return services.clone();
        }
        let (send, mut requests) = unbounded_channel();
        let services = Services::new(move |event, data| {
            if event == "collab-join-request" && data["waiting"] == true {
                let _ = send.send(data);
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            while let Some(req) = requests.recv().await {
                let Some(request) = req["request"].as_str().map(str::to_owned) else {
                    continue;
                };
                let Some(session) = req["session"].as_str() else {
                    continue;
                };
                let name = req["name"].as_str().unwrap_or("Someone");
                let prompt = this.update_in(cx, |app, w, cx| {
                    let file = app.tabs.iter().find(|f| {
                        f.live()
                            .and_then(|l| l.connection.as_ref()?.session.as_deref())
                            == Some(session)
                    })?;
                    let role = if req["agent"].is_string() {
                        "an agent for "
                    } else {
                        ""
                    };
                    let ask = crate::prompt::Ask::info(format!(
                        "Allow {role}{name} to edit {}?",
                        file.name()
                    ))
                    .cancel("Decline")
                    .primary("Allow");
                    Some(crate::prompt::ask(ask, w, cx))
                });
                let allow = match prompt {
                    Ok(Some(prompt)) => prompt.await == 1,
                    _ => false,
                };
                let _ = client::run(collab::collab_approve_join(request, allow)).await;
            }
        })
        .detach();
        self.approvals = Some(services.clone());
        services
    }
    fn begin_session(
        &mut self,
        join: Option<(String, String)>,
        internet: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let id = collab::random_text(16).map_err(anyhow::Error::msg)?;
        let (code, name, start) = if let Some((code, name)) = join {
            (code, name, None)
        } else {
            let tab = &mut self.tabs[self.active];
            ensure!(tab.live().is_none(), "Already sharing this document");
            let bytes = tab.bytes(cx)?;
            let file = tab.name().to_owned();
            tab.attach(id.clone(), Some(tab.revision(cx)));
            let services = self.approvals(w, cx);
            (
                String::new(),
                "Host".into(),
                Some(Start {
                    services,
                    file,
                    bytes,
                    private: false,
                    internet,
                }),
            )
        };
        let hosting = start.is_some();
        self.status = "Connecting…".into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let result = client::run(handshake(id.clone(), name, code, start)).await;
            let mut events = match this.update_in(cx, |app, w, cx| {
                match result
                    .map_err(anyhow::Error::msg)
                    .and_then(|welcome| app.accept_session(&id, hosting, welcome, w, cx))
                {
                    Ok(events) => {
                        cx.notify();
                        Some(events)
                    }
                    Err(e) => {
                        if let Some(file) = app
                            .tabs
                            .iter_mut()
                            .find(|t| t.live().is_some_and(|l| l.client == id))
                        {
                            file.detach_share()
                        }
                        app.status = format!("Cannot connect · {e}");
                        cx.notify();
                        None
                    }
                }
            }) {
                Ok(Some(events)) => events,
                _ => return,
            };
            loop {
                let input = events
                    .recv()
                    .await
                    .ok_or_else(|| "Connection closed".to_string())
                    .and_then(message);
                let keep = this.update_in(cx, |app, _, cx| {
                    let Some(file) = app
                        .tabs
                        .iter_mut()
                        .find(|t| t.live().is_some_and(|l| l.client == id))
                    else {
                        return false;
                    };
                    let result = input.and_then(|(msg, _)| file.apply_shared(&msg));
                    if let Err(e) = &result {
                        file.detach_share();
                        app.status = format!("{e} · Local edits kept")
                    }
                    cx.notify();
                    result.is_ok()
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        Ok(())
    }
    fn accept_session(
        &mut self,
        id: &str,
        hosting: bool,
        welcome: Welcome,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<UnboundedReceiver<Frame>> {
        let Welcome {
            connection,
            events,
            message,
            payload,
        } = welcome;
        let file = if hosting {
            self.tabs
                .iter_mut()
                .find(|t| t.live().is_some_and(|l| l.client == id))
                .ok_or_else(|| anyhow::anyhow!("Document closed"))?
        } else {
            let kind = message["session"]["kind"].as_str().unwrap_or_default();
            ensure!(
                supported(kind) && !payload.is_empty(),
                "Missing or unsupported shared document"
            );
            let name = message["session"]["name"]
                .as_str()
                .unwrap_or("Shared")
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("Shared");
            let stem = std::path::Path::new(name)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Shared");
            let name = format!("{}.{}", stem.replace([':', '\0'], "_"), kind);
            let mut file = File::from_bytes(None, &name, Some(payload.into()), w, cx)?;
            file.require_save_as();
            file.attach(id.into(), None);
            self.show(file, w, cx);
            &mut self.tabs[self.active]
        };
        // A failed handshake must leave the original undo history intact. Do
        // not start a replica on edits made *after* its snapshot was sent.
        if let Some(snapshot) = file.slot().as_mut().unwrap().snapshot.take() {
            ensure!(
                file.revision(cx) == snapshot,
                "The file changed while connecting. Share again to include those changes."
            );
        }
        editor!(file, v, v.collab_start(id));
        for op in message["ops"].as_array().into_iter().flatten() {
            editor!(file, v, v.collab_receive(op));
        }
        let live = file.slot().as_mut().unwrap();
        live.connection = Some(connection);
        for peer in message["peers"].as_array().into_iter().flatten() {
            live.peer(peer)
        }
        for line in message["said"].as_array().into_iter().flatten() {
            live.receive_chat(line)
        }
        self.status = file.sharing_label();
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Connection, File, Services, Start, Tab, collab, handshake, json, message, unbounded_channel,
    };
    use office_core::model::blocks_text;
    use std::time::Duration;

    #[test]
    fn private_session_syncs_an_unsaved_document_and_live_edits() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), round_trip())
                .await
                .expect("relay timed out")
                .unwrap()
        })
    }
    async fn round_trip() -> Result<(), String> {
        let mut tab = Tab::blank();
        tab.doc.insert_text("before");
        let bytes = tab.bytes().unwrap();
        let start = Start {
            services: Services::new(|_, _| {}),
            file: tab.name.clone(),
            bytes: bytes.clone(),
            private: true,
            internet: false,
        };
        let mut host = handshake("host".into(), "Host".into(), String::new(), Some(start)).await?;
        assert!(host.connection.code.is_none());
        let (url, token) = host.connection.local_credentials.take().unwrap();
        let (send, mut events) = unbounded_channel();
        let id = collab::collab_connect(url, send).await?;
        let mut guest_link = Connection::default();
        guest_link.id = Some(id);
        let hello = json!({"t":"hello","v":1,"binary":true,"client":"guest","clientKey":"second","name":"Guest","color":"#aa3377","token":token});
        collab::collab_send(id, hello.to_string().into_bytes())?;
        let (welcome, payload) = message(events.recv().await.unwrap())?;
        assert_eq!(welcome["t"], "welcome", "{welcome}");
        assert_eq!(payload, bytes);
        let mut guest =
            Tab::from_bytes(std::path::Path::new("guest.docx"), payload.into()).unwrap();
        tab.doc.collab_start("host");
        guest.doc.collab_start("guest");
        let mut a = File::Word(Box::new(tab));
        let mut b = File::Word(Box::new(guest));
        a.attach("host".into(), None);
        b.attach("guest".into(), None);
        a.slot().as_mut().unwrap().connection = Some(host.connection);
        b.slot().as_mut().unwrap().connection = Some(guest_link);
        let (join, _) = message(host.events.recv().await.unwrap())?;
        assert_eq!(join["t"], "join");
        a.apply_shared(&join)?;
        for (sender, text) in [(true, " after"), (false, "guest ")] {
            let f = if sender { &mut a } else { &mut b };
            if let File::Word(t) = f {
                t.doc.insert_text(text);
            }
            f.flush_share()?;
            for (file, rx) in [(&mut a, &mut host.events), (&mut b, &mut events)] {
                // Each caret's place follows the op; apply both.
                loop {
                    let (msg, _) = message(rx.recv().await.unwrap())?;
                    file.apply_shared(&msg)?;
                    if msg["t"] == "op" {
                        break;
                    }
                    assert_eq!(msg["t"], "presence", "{msg}");
                }
            }
            let (File::Word(x), File::Word(y)) = (&a, &b) else {
                unreachable!()
            };
            assert_eq!(blocks_text(x.doc.body()), blocks_text(y.doc.body()));
            assert!(blocks_text(x.doc.body()).contains(text));
            assert!(!x.doc.collab_pending() && !y.doc.collab_pending());
        }
        // Each copy tells the others where it is, once per move.
        a.apply_shared(&join)?;
        let here = r#"{"sheet":"Data","a":[1,2],"f":[3,4]}"#;
        b.send_place(here.into())?;
        b.send_place(here.into())?;
        b.send_place(r#"{"sheet":"Data","a":[5,5],"f":[5,5]}"#.into())?;
        for want in [[3, 4], [5, 5]] {
            // The shared file is a Word document, so its own caret presence
            // arrives too. Skip to the sheet places this test sends.
            let p = loop {
                let (p, _) = message(host.events.recv().await.unwrap())?;
                assert_eq!(p["t"], "presence", "{p}");
                if p["data"]["sheet"] == "Data" {
                    break p;
                }
            };
            a.apply_shared(&p)?;
            let places = a.places();
            assert_eq!((places.len(), places[0].name), (1, "Guest"));
            assert_eq!(places[0].color, 0xaa3377);
            assert_eq!(places[0].at["f"], json!(want));
        }
        // Only agents can originate chat. People can view it and get an
        // unread indicator on the file receiving it.
        b.apply_shared(&json!({"t":"say","name":"Editor","agent":"assistant","text":"Ready"}))?;
        assert_eq!(b.share_summary().last().unwrap(), "Editor · Ready");
        assert!(b.sharing_label().contains("1 new"));
        b.detach_share();
        loop {
            let (msg, _) = message(host.events.recv().await.unwrap())?;
            if msg["t"] == "leave" {
                break;
            }
            assert_eq!(msg["t"], "presence", "{msg}");
            a.apply_shared(&msg)?;
            // The host draws the guest's caret where the guest left it.
            let File::Word(t) = &a else { unreachable!() };
            let places = t.sharing.as_ref().unwrap().places();
            assert_eq!(
                places.iter().map(|p| (p.name, p.color)).collect::<Vec<_>>(),
                [("Guest", 0xaa3377)]
            );
        }
        a.detach_share();
        Ok(())
    }
}

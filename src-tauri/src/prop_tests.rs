//! Property tests for the app's pure logic: version history thinning, the collaboration relay and
//! join codes, update version ordering, path decoding, plugin paths, agent config files and the
//! report, TeX and invite helpers. Each property holds for every input proptest generates, and a
//! failure shrinks to a small counterexample.
//!
//! `PROPTEST_CASES` sets how many cases each property runs.

use proptest::prelude::*;
use proptest::test_runner::Config;
use std::cmp::Ordering;

/// `n` cases unless `PROPTEST_CASES` says otherwise. Failures aren't written to disk.
fn cases(n: u32) -> Config {
    Config {
        cases: std::env::var("PROPTEST_CASES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(n),
        failure_persistence: None,
        ..Config::default()
    }
}

/// `n` cases whatever `PROPTEST_CASES` says, for a property whose every case is slow.
fn fixed_cases(n: u32) -> Config {
    Config {
        cases: n,
        failure_persistence: None,
        ..Config::default()
    }
}

/// Strings that look like what an attacker would send: separators, dots, escapes, controls and
/// non-ASCII text, as well as anything at all.
fn adversarial_string() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("..".to_owned()),
        Just(".".to_owned()),
        Just("/".to_owned()),
        Just("\\".to_owned()),
        Just("%2e".to_owned()),
        Just("%2E%2e".to_owned()),
        Just("%2f".to_owned()),
        Just("%5c".to_owned()),
        Just("%00".to_owned()),
        Just("%".to_owned()),
        Just("%+1".to_owned()),
        Just("%-1".to_owned()),
        Just("%a".to_owned()),
        Just("%zz".to_owned()),
        Just("%c3%a9".to_owned()),
        Just("%ff".to_owned()),
        Just("plugin".to_owned()),
        Just("my-plugin".to_owned()),
        Just("Plugin".to_owned()),
        Just("C:".to_owned()),
        Just("é".to_owned()),
        Just("\u{0}".to_owned()),
        Just("\n".to_owned()),
        Just(" ".to_owned()),
        "[a-z0-9-]{1,8}",
        any::<String>(),
    ];
    proptest::collection::vec(piece, 0..8).prop_map(|parts| parts.concat())
}

// ── history::thin and object_path

mod history_props {
    use super::*;
    use crate::history::{object_path, thin, Version, MAX_OUTSIDE_VERSIONS, MAX_VERSIONS};
    use std::path::{Component, Path};

    const MINUTE: u64 = 60_000;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    const NOW: u64 = 1_800_000_000_000;

    #[derive(Debug, Clone, Copy)]
    enum Kind {
        Save,
        Original,
        Outside,
        Labeled,
    }

    fn kind() -> impl Strategy<Value = Kind> {
        prop_oneof![
            12 => Just(Kind::Save),
            1 => Just(Kind::Original),
            1 => Just(Kind::Outside),
            1 => Just(Kind::Labeled),
        ]
    }

    /// Ages spread over the bands thinning uses: the last hour, the last day, the last month and
    /// older, newest first like a log.
    fn age() -> impl Strategy<Value = u64> {
        prop_oneof![
            0..HOUR,
            HOUR..DAY,
            DAY..30 * DAY,
            30 * DAY..400 * DAY,
            // Clustered saves, so buckets hold several.
            (0u64..50).prop_map(|m| m * 7 * MINUTE),
        ]
    }

    fn versions(max: usize) -> impl Strategy<Value = Vec<Version>> {
        proptest::collection::vec((age(), kind()), 0..=max).prop_map(|mut items| {
            items.sort_by_key(|(age, _)| *age);
            items
                .into_iter()
                .enumerate()
                .map(|(i, (age, kind))| Version {
                    id: format!("v{i}"),
                    hash: format!("{i:064x}"),
                    time: NOW.saturating_sub(age),
                    size: i as u64,
                    label: matches!(kind, Kind::Labeled).then(|| format!("Name {i}")),
                    source: match kind {
                        Kind::Original => "original",
                        Kind::Outside => "outside",
                        _ => "save",
                    }
                    .to_owned(),
                })
                .collect()
        })
    }

    fn pinned_forever(v: &Version) -> bool {
        v.label.is_some() || (v.source != "save" && v.source != "outside")
    }

    fn protected(v: &Version) -> bool {
        v.label.is_some() || v.source != "save"
    }

    proptest! {
        #![proptest_config(cases(256))]

        #[test]
        fn originals_outside_changes_and_names_always_survive(input in versions(400)) {
            let out = thin(input.clone(), NOW);
            // Originals and user-labeled versions always survive unconditionally.
            for v in input.iter().filter(|v| pinned_forever(v)) {
                prop_assert!(out.contains(v), "lost pinned version {v:?}");
            }
            // Unnamed outside versions keep the newest MAX_OUTSIDE_VERSIONS (bounded, never unbounded).
            let outside_in: Vec<&Version> = input.iter().filter(|v| v.label.is_none() && v.source == "outside").collect();
            let outside_out: Vec<&Version> = out.iter().filter(|v| v.label.is_none() && v.source == "outside").collect();
            prop_assert!(outside_out.len() <= MAX_OUTSIDE_VERSIONS);
            for v in outside_in.iter().take(MAX_OUTSIDE_VERSIONS) {
                prop_assert!(out.contains(*v), "lost recent outside version {v:?}");
            }
        }

        #[test]
        fn a_full_history_keeps_its_original_and_outside_changes(
            recent in MAX_VERSIONS - 20..MAX_VERSIONS + 100,
            old in proptest::collection::vec((30 * DAY..400 * DAY, any::<bool>()), 1..20),
        ) {
            // More saves in the last hour than the cap allows, then old originals and outside
            // changes: the cap must drop saves, never those.
            let mut input: Vec<Version> = (0..recent as u64)
                .map(|i| Version {
                    id: format!("s{i}"),
                    hash: format!("{i:064x}"),
                    time: NOW - i * 1000,
                    size: 0,
                    label: None,
                    source: "save".into(),
                })
                .collect();
            let mut old = old;
            old.sort_by_key(|(age, _)| *age);
            input.extend(old.iter().enumerate().map(|(i, (age, original))| Version {
                id: format!("o{i}"),
                hash: format!("{:064x}", 100_000 + i),
                time: NOW - age,
                size: 0,
                label: None,
                source: if *original { "original" } else { "outside" }.into(),
            }));
            let out = thin(input.clone(), NOW);
            for v in input.iter().filter(|v| protected(v)) {
                prop_assert!(out.contains(v), "lost {:?}", v);
            }
            prop_assert!(out.len() <= MAX_VERSIONS.max(old.len()));
        }

        #[test]
        fn thinning_keeps_order_and_only_drops(input in versions(400)) {
            let out = thin(input.clone(), NOW);
            // A subsequence of the input, newest first still.
            let mut rest = input.iter();
            for v in &out {
                prop_assert!(rest.any(|w| w == v), "{v:?} out of order or invented");
            }
            let pinned = input.iter().filter(|v| protected(v)).count();
            prop_assert!(out.len() <= MAX_VERSIONS.max(pinned));
            if out.len() > MAX_VERSIONS {
                prop_assert!(out.iter().all(protected), "over the cap with plain saves left");
            }
        }

        #[test]
        fn thinning_twice_changes_nothing(input in versions(400)) {
            let once = thin(input, NOW);
            prop_assert_eq!(thin(once.clone(), NOW), once);
        }

        #[test]
        fn the_last_hour_is_kept_whole_under_the_cap(input in versions(MAX_VERSIONS)) {
            let out = thin(input.clone(), NOW);
            for v in input.iter().filter(|v| NOW - v.time < HOUR) {
                prop_assert!(out.contains(v), "lost a recent save {v:?}");
            }
        }

        #[test]
        fn object_paths_never_escape_objects(hash in adversarial_string()) {
            let root = Path::new("/data/history");
            if let Some(path) = object_path(root, &hash) {
                prop_assert!(hash.len() >= 4 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
                let rel = path.strip_prefix(root.join("objects"));
                prop_assert!(rel.is_ok(), "{path:?} is outside objects");
                let parts: Vec<Component> = rel.unwrap().components().collect();
                prop_assert_eq!(parts.len(), 2);
                prop_assert!(parts.iter().all(|c| matches!(c, Component::Normal(_))));
            }
        }

        #[test]
        fn object_paths_take_every_sha256(bytes in any::<[u8; 32]>()) {
            let hash: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            let path = object_path(Path::new("/h"), &hash).expect("a sha-256 is a valid hash");
            prop_assert_eq!(path, Path::new("/h/objects").join(&hash[..2]).join(&hash[2..]));
        }
    }

    #[test]
    fn repeated_outside_edits_stay_bounded_while_original_survives() {
        // Sol M9: 301 distinct unnamed outside edits + original must stay bounded at MAX_OUTSIDE_VERSIONS + 1.
        let mut input: Vec<Version> = (0..301u64)
            .map(|i| Version {
                id: format!("out{i}"),
                hash: format!("{i:064x}"),
                time: NOW - i * 60_000,
                size: 100,
                label: None,
                source: "outside".into(),
            })
            .collect();
        let original = Version {
            id: "orig".into(),
            hash: format!("{:064x}", 9999),
            time: NOW - 30 * DAY,
            size: 50,
            label: None,
            source: "original".into(),
        };
        input.push(original.clone());
        let out = thin(input, NOW);
        assert!(out.contains(&original), "original must survive");
        assert_eq!(
            out.iter().filter(|v| v.source == "outside").count(),
            MAX_OUTSIDE_VERSIONS
        );
        assert_eq!(out.len(), MAX_OUTSIDE_VERSIONS + 1);
    }
}

// ── collab::relay, against a model of who is connected and who is in the session

mod relay_props {
    use super::*;
    use crate::collab::relay::{
        ConnId, Outgoing, Policy, Relay, MAX_CLIENT, MAX_NAME, MAX_PRESENCE,
    };
    use serde_json::{json, Value};
    use std::collections::{BTreeMap, BTreeSet};

    const S: &str = "sess";

    #[derive(Debug, Clone)]
    struct HelloSpec {
        version: u32,
        client: u8,
        name: u8,
        good_token: bool,
        host_key: Option<bool>,
        client_key: Option<u8>,
        snapshot: bool,
    }

    fn client_id(i: u8) -> String {
        match i {
            0 => "h".into(),
            1 => "g0".into(),
            2 => "g1".into(),
            3 => "g2".into(),
            4 => String::new(),
            _ => "c".repeat(MAX_CLIENT + 1),
        }
    }

    fn name_of(i: u8) -> String {
        match i {
            0 => "Alex".into(),
            1 => String::new(),
            2 => "n".repeat(MAX_NAME),
            _ => "n".repeat(MAX_NAME + 1),
        }
    }

    fn key_of(i: u8) -> String {
        match i {
            0 => "k0".into(),
            1 => "k1".into(),
            _ => String::new(),
        }
    }

    fn hello_spec() -> impl Strategy<Value = HelloSpec> {
        (
            prop_oneof![20 => Just(1u32), 1 => Just(2u32)],
            prop_oneof![6 => 0u8..4, 1 => 4u8..6],
            prop_oneof![8 => Just(0u8), 1 => 1u8..4],
            prop_oneof![8 => Just(true), 1 => Just(false)],
            prop_oneof![3 => Just(None), 3 => Just(Some(true)), 1 => Just(Some(false))],
            prop_oneof![2 => Just(None), 2 => (0u8..3).prop_map(Some)],
            any::<bool>(),
        )
            .prop_map(
                |(version, client, name, good_token, host_key, client_key, snapshot)| HelloSpec {
                    version,
                    client,
                    name,
                    good_token,
                    host_key,
                    client_key,
                    snapshot,
                },
            )
    }

    impl HelloSpec {
        fn token(&self) -> &'static str {
            if self.good_token {
                "tok"
            } else {
                "bad"
            }
        }

        fn host_key(&self) -> Option<&'static str> {
            self.host_key.map(|ok| if ok { "hk" } else { "nope" })
        }

        fn client_key(&self) -> Option<String> {
            self.client_key.map(key_of)
        }

        fn text(&self) -> String {
            let mut v = json!({
                "t": "hello", "v": self.version, "token": self.token(),
                "client": client_id(self.client), "name": name_of(self.name), "color": "#123456",
            });
            if let Some(k) = self.host_key() {
                v["hostKey"] = json!(k);
            }
            if let Some(k) = self.client_key() {
                v["clientKey"] = json!(k);
            }
            if self.snapshot {
                v["snapshot"] = json!({ "name": "D.docx", "kind": "docx", "bytes": "AAAA" });
            }
            v.to_string()
        }
    }

    #[derive(Debug, Clone)]
    enum Action {
        Connect,
        Hello(usize, HelloSpec),
        Op(usize),
        Presence(usize, usize),
        Rename(usize, u8),
        Bye(usize),
        End(usize),
        Garbage(usize),
        Disconnect(usize),
    }

    fn action() -> impl Strategy<Value = Action> {
        let pick = any::<usize>();
        prop_oneof![
            4 => Just(Action::Connect),
            8 => (pick, hello_spec()).prop_map(|(c, h)| Action::Hello(c, h)),
            5 => pick.prop_map(Action::Op),
            2 => (
                pick,
                prop_oneof![Just(1usize), Just(100), Just(MAX_PRESENCE - 2), Just(MAX_PRESENCE - 1), Just(MAX_PRESENCE + 5)],
            )
                .prop_map(|(c, n)| Action::Presence(c, n)),
            1 => (pick, 0u8..4).prop_map(|(c, n)| Action::Rename(c, n)),
            1 => pick.prop_map(Action::Bye),
            1 => pick.prop_map(Action::End),
            1 => pick.prop_map(Action::Garbage),
            2 => pick.prop_map(Action::Disconnect),
        ]
    }

    struct Sess {
        token: String,
        host_key: String,
        snapshot: bool,
        host_client: Option<String>,
        claimed: BTreeMap<String, (bool, Option<String>)>,
        seq: u64,
    }

    struct Live {
        client: String,
        host: bool,
    }

    struct Model {
        policy: Policy,
        sess: Option<Sess>,
        live: BTreeMap<ConnId, Live>,
        pending: BTreeSet<ConnId>,
        dead: BTreeSet<ConnId>,
    }

    impl Model {
        fn new(policy: Policy) -> Self {
            let sess = (policy == Policy::Registered).then(|| Sess {
                token: "tok".into(),
                host_key: "hk".into(),
                snapshot: false,
                host_client: None,
                claimed: BTreeMap::new(),
                seq: 0,
            });
            Self {
                policy,
                sess,
                live: BTreeMap::new(),
                pending: BTreeSet::new(),
                dead: BTreeSet::new(),
            }
        }

        fn kill(&mut self, conn: ConnId) {
            self.live.remove(&conn);
            self.pending.remove(&conn);
            self.dead.insert(conn);
        }

        /// A refused first message: the connection is closed and forgotten.
        fn refuse(&mut self, conn: ConnId) -> BTreeSet<ConnId> {
            self.kill(conn);
            BTreeSet::from([conn])
        }

        /// The session ends: everyone in it is closed.
        fn end(&mut self) -> BTreeSet<ConnId> {
            let all: BTreeSet<ConnId> = self.live.keys().chain(&self.pending).copied().collect();
            for c in &all {
                self.kill(*c);
            }
            self.sess = None;
            all
        }

        /// What a hello on a waiting connection should do: who gets closed, and whether it joins
        /// (and as the host).
        fn hello(&mut self, conn: ConnId, h: &HelloSpec) -> (BTreeSet<ConnId>, Option<bool>) {
            let client = client_id(h.client);
            if h.version != 1
                || client.is_empty()
                || client.len() > MAX_CLIENT
                || name_of(h.name).len() > MAX_NAME
            {
                return (self.refuse(conn), None);
            }
            if self.sess.is_none() {
                match (self.policy, h.snapshot, h.host_key()) {
                    (Policy::Open, true, Some(k)) => {
                        self.sess = Some(Sess {
                            token: h.token().into(),
                            host_key: k.into(),
                            snapshot: false,
                            host_client: None,
                            claimed: BTreeMap::new(),
                            seq: 0,
                        })
                    }
                    _ => return (self.refuse(conn), None),
                }
            }
            let sess = self.sess.as_mut().unwrap();
            if h.token() != sess.token {
                return (self.refuse(conn), None);
            }
            let host = h.host_key() == Some(sess.host_key.as_str());
            if !sess.snapshot {
                if h.snapshot && host {
                    sess.snapshot = true;
                } else {
                    return (self.refuse(conn), None);
                }
            }
            if !host
                && (sess.host_client.as_deref() == Some(client.as_str())
                    || self.live.values().any(|m| m.host && m.client == client))
            {
                return (self.refuse(conn), None);
            }
            let mut closed = BTreeSet::new();
            let req_key = h.client_key().filter(|k| !k.is_empty());
            if let Some((owner_host, owner_key)) = sess.claimed.get(&client) {
                let allowed = (host && *owner_host)
                    || owner_key
                        .as_ref()
                        .is_some_and(|k| Some(k) == req_key.as_ref());
                if !allowed {
                    return (self.refuse(conn), None);
                }
            }
            if let Some((&old, _)) = self.live.iter().find(|(_, m)| m.client == client) {
                self.kill(old);
                closed.insert(old);
            }
            let sess = self.sess.as_mut().unwrap();
            sess.claimed
                .entry(client.clone())
                .or_insert((host, req_key));
            if host {
                sess.host_client = Some(client.clone());
            }
            self.pending.remove(&conn);
            self.live.insert(conn, Live { client, host });
            (closed, Some(host))
        }
    }

    fn closes(out: &[Outgoing]) -> BTreeSet<ConnId> {
        out.iter()
            .filter_map(|o| match o {
                Outgoing::Close(c) => Some(*c),
                _ => None,
            })
            .collect()
    }

    fn sent_to(out: &[Outgoing], conn: ConnId) -> Vec<Value> {
        out.iter()
            .filter_map(|o| match o {
                Outgoing::Send(c, text) if *c == conn => {
                    Some(serde_json::from_str(text).expect("the relay sends JSON"))
                }
                _ => None,
            })
            .collect()
    }

    fn run(policy: Policy, actions: Vec<Action>) -> Result<(), TestCaseError> {
        let mut relay = Relay::new(policy);
        if policy == Policy::Registered {
            relay.register(S, "tok", "hk");
        }
        let mut model = Model::new(policy);
        let mut conns: Vec<ConnId> = Vec::new();
        let mut last_seq = 0u64;
        for action in actions {
            let pick = |i: usize| (!conns.is_empty()).then(|| conns[i % conns.len()]);
            let (out, expected_closed): (Vec<Outgoing>, BTreeSet<ConnId>) = match action {
                Action::Connect => {
                    let id = conns.len() as ConnId + 1;
                    conns.push(id);
                    relay.connect(id, S);
                    model.pending.insert(id);
                    (Vec::new(), BTreeSet::new())
                }
                Action::Hello(i, h) => {
                    let Some(c) = pick(i) else { continue };
                    let out = relay.handle(c, &h.text());
                    let expected = if model.pending.contains(&c) {
                        let (closed, joined) = model.hello(c, &h);
                        if let Some(host) = joined {
                            let first = sent_to(&out, c);
                            prop_assert_eq!(&first[0]["t"], "welcome");
                            prop_assert_eq!(&first[0]["host"], &json!(host));
                        } else {
                            prop_assert_eq!(&sent_to(&out, c)[0]["t"], "error");
                        }
                        closed
                    } else if model.live.contains_key(&c) {
                        prop_assert_eq!(&sent_to(&out, c)[0]["code"], "bad-message");
                        BTreeSet::new()
                    } else {
                        prop_assert!(out.is_empty(), "a closed connection was answered: {out:?}");
                        BTreeSet::new()
                    };
                    (out, expected)
                }
                Action::Op(i) => {
                    let Some(c) = pick(i) else { continue };
                    let out = relay.handle(c, r#"{"t":"op","id":"x","base":0,"steps":[1]}"#);
                    let expected = if model.live.contains_key(&c) {
                        let sess = model.sess.as_mut().unwrap();
                        sess.seq += 1;
                        prop_assert_eq!(sess.seq, last_seq + 1, "seq skipped");
                        last_seq = sess.seq;
                        for m in model.live.keys() {
                            let got = sent_to(&out, *m);
                            prop_assert!(
                                got.iter()
                                    .any(|v| v["t"] == "op" && v["seq"] == json!(last_seq)),
                                "{m} missed op {last_seq}"
                            );
                        }
                        BTreeSet::new()
                    } else if model.pending.contains(&c) {
                        model.refuse(c)
                    } else {
                        prop_assert!(out.is_empty());
                        BTreeSet::new()
                    };
                    (out, expected)
                }
                Action::Presence(i, n) => {
                    let Some(c) = pick(i) else { continue };
                    let text = json!({ "t": "presence", "data": "a".repeat(n) }).to_string();
                    let out = relay.handle(c, &text);
                    let expected = if model.live.contains_key(&c) {
                        let too_big = n + 2 > MAX_PRESENCE;
                        prop_assert_eq!(
                            sent_to(&out, c).iter().any(|v| v["t"] == "error"),
                            too_big
                        );
                        BTreeSet::new()
                    } else if model.pending.contains(&c) {
                        model.refuse(c)
                    } else {
                        prop_assert!(out.is_empty());
                        BTreeSet::new()
                    };
                    (out, expected)
                }
                Action::Rename(i, n) => {
                    let Some(c) = pick(i) else { continue };
                    let text = json!({ "t": "rename", "name": name_of(n) }).to_string();
                    let out = relay.handle(c, &text);
                    let expected = if model.live.contains_key(&c) {
                        prop_assert_eq!(
                            sent_to(&out, c).iter().any(|v| v["t"] == "error"),
                            name_of(n).len() > MAX_NAME
                        );
                        BTreeSet::new()
                    } else if model.pending.contains(&c) {
                        model.refuse(c)
                    } else {
                        prop_assert!(out.is_empty());
                        BTreeSet::new()
                    };
                    (out, expected)
                }
                Action::Bye(i) | Action::Disconnect(i) => {
                    let Some(c) = pick(i) else { continue };
                    let bye = matches!(action, Action::Bye(_));
                    let out = if bye {
                        relay.handle(c, r#"{"t":"bye"}"#)
                    } else {
                        relay.disconnect(c)
                    };
                    let expected = if let Some(m) = model.live.get(&c) {
                        let ends = m.host && policy == Policy::Registered;
                        model.kill(c);
                        let mut closed = if ends { model.end() } else { BTreeSet::new() };
                        if bye {
                            closed.insert(c);
                        }
                        closed
                    } else if model.pending.contains(&c) {
                        if bye {
                            model.refuse(c)
                        } else {
                            model.kill(c);
                            BTreeSet::new()
                        }
                    } else {
                        prop_assert!(out.is_empty());
                        BTreeSet::new()
                    };
                    (out, expected)
                }
                Action::End(i) => {
                    let Some(c) = pick(i) else { continue };
                    let out = relay.handle(c, r#"{"t":"end"}"#);
                    let expected = match model.live.get(&c) {
                        Some(m) if m.host => model.end(),
                        Some(_) => {
                            prop_assert_eq!(&sent_to(&out, c)[0]["code"], "not-host");
                            BTreeSet::new()
                        }
                        None if model.pending.contains(&c) => model.refuse(c),
                        None => {
                            prop_assert!(out.is_empty());
                            BTreeSet::new()
                        }
                    };
                    (out, expected)
                }
                Action::Garbage(i) => {
                    let Some(c) = pick(i) else { continue };
                    let out = relay.handle(c, "not json {");
                    let expected = if model.live.contains_key(&c) {
                        BTreeSet::new()
                    } else if model.pending.contains(&c) {
                        model.refuse(c)
                    } else {
                        prop_assert!(out.is_empty());
                        BTreeSet::new()
                    };
                    (out, expected)
                }
            };

            prop_assert_eq!(closes(&out), expected_closed);
            // Nothing goes to a connection that is gone, apart from its last error or `end`.
            for o in &out {
                if let Outgoing::Send(c, _) = o {
                    prop_assert!(
                        model.live.contains_key(c) || closes(&out).contains(c),
                        "sent to {c}, which isn't connected"
                    );
                }
            }
            check(&relay, &model, &conns)?;
            // A session made again after one ended counts from 0.
            if model.sess.is_none() {
                last_seq = 0;
            }
        }
        Ok(())
    }

    fn check(relay: &Relay, model: &Model, conns: &[ConnId]) -> Result<(), TestCaseError> {
        for c in conns {
            let connected = model.live.contains_key(c) || model.pending.contains(c);
            prop_assert_eq!(relay.is_connected(*c), connected, "conn {}", c);
            prop_assert!(!(connected && model.dead.contains(c)));
        }
        match (&model.sess, relay.debug_session_state(S)) {
            (None, None) => {}
            (Some(s), Some((seq, log, members, host_client))) => {
                prop_assert_eq!(seq, s.seq);
                prop_assert_eq!(log as u64, seq, "log.len() != seq");
                prop_assert_eq!(members, model.live.len());
                prop_assert_eq!(&host_client, &s.host_client);
            }
            (s, real) => prop_assert!(false, "session {} vs {:?}", s.is_some(), real),
        }
        let members = relay.debug_members(S);
        let mut clients = BTreeSet::new();
        for (conn, client, host, name_len, presence_len) in &members {
            let m = model.live.get(conn);
            prop_assert!(m.is_some(), "member {} isn't live", conn);
            let m = m.unwrap();
            prop_assert_eq!(client, &m.client);
            prop_assert_eq!(*host, m.host);
            prop_assert!(*name_len <= MAX_NAME);
            prop_assert!(*presence_len <= MAX_PRESENCE);
            prop_assert!(clients.insert(client.clone()), "two members are {}", client);
        }
        Ok(())
    }

    proptest! {
        #![proptest_config(cases(256))]

        #[test]
        fn registered_relay_matches_the_model(actions in proptest::collection::vec(action(), 1..80)) {
            run(Policy::Registered, actions)?;
        }

        #[test]
        fn open_relay_matches_the_model(actions in proptest::collection::vec(action(), 1..80)) {
            run(Policy::Open, actions)?;
        }
    }

    #[test]
    fn a_refused_connection_never_joins_later() {
        let mut relay = Relay::new(Policy::Registered);
        relay.register(S, "tok", "hk");
        let host = HelloSpec {
            version: 1,
            client: 0,
            name: 0,
            good_token: true,
            host_key: Some(true),
            client_key: None,
            snapshot: true,
        };
        relay.connect(1, S);
        relay.handle(1, &host.text());
        relay.connect(2, S);
        let bad = HelloSpec {
            client: 1,
            good_token: false,
            host_key: None,
            snapshot: false,
            ..host.clone()
        };
        assert!(closes(&relay.handle(2, &bad.text())).contains(&2));
        let good = HelloSpec {
            good_token: true,
            ..bad
        };
        assert!(relay.handle(2, &good.text()).is_empty());
        assert!(!relay.is_connected(2));
    }
}

// ── collab::codes

mod codes_props {
    use super::*;
    use crate::collab::codes::{
        is_code, is_local, random_code, Codes, MAX_MISSES_PER_IP, MAX_MISSES_TRACKED, WINDOW,
    };
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::time::{Duration, Instant};

    const GUEST: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50));

    fn ip() -> impl Strategy<Value = IpAddr> {
        prop_oneof![
            any::<[u8; 4]>().prop_map(|b| IpAddr::V4(Ipv4Addr::from(b))),
            any::<[u16; 8]>().prop_map(|s| IpAddr::V6(Ipv6Addr::from(s))),
        ]
    }

    fn guess() -> impl Strategy<Value = String> {
        prop_oneof![
            (0u32..100_000).prop_map(|n| format!("0{n:05}")),
            "[0-9]{6}",
            any::<String>(),
        ]
    }

    proptest! {
        #![proptest_config(cases(128))]

        #[test]
        fn an_honest_guest_gets_in_whatever_others_guess(
            flood in proptest::collection::vec((ip(), guess(), 0u64..59_000), 0..800),
            own in 0usize..MAX_MISSES_PER_IP,
        ) {
            let start = Instant::now();
            let mut codes = Codes::default();
            let real = codes.add("s", "t").unwrap();
            for (from, code, ms) in flood {
                if from != GUEST {
                    codes.lookup(&code, from, start + Duration::from_millis(ms));
                }
            }
            // The guest mistypes a few times first.
            let mut wrong = 0;
            for n in 0..100_000u32 {
                if wrong == own {
                    break;
                }
                let code = format!("0{n:05}");
                if code != real {
                    prop_assert!(codes.lookup(&code, GUEST, start).is_none());
                    wrong += 1;
                }
            }
            let now = start + Duration::from_secs(59);
            prop_assert_eq!(codes.lookup(&real, GUEST, now), Some(("s".into(), "t".into())));
            prop_assert!(codes.miss_count() <= MAX_MISSES_TRACKED);
        }

        #[test]
        fn one_address_gets_a_few_guesses_a_minute(extra in 0usize..30, from in ip()) {
            let start = Instant::now();
            let mut codes = Codes::default();
            let real = codes.add("s", "t").unwrap();
            let mut n = 0u32;
            let mut misses = 0;
            while misses < MAX_MISSES_PER_IP + extra {
                let code = format!("0{n:05}");
                n += 1;
                if code == real {
                    continue;
                }
                let answer = codes.lookup(&code, from, start);
                prop_assert!(answer.is_none());
                misses += 1;
            }
            // Out of guesses: even the right code is refused until the minute is up.
            prop_assert_eq!(codes.lookup(&real, from, start + Duration::from_secs(1)), None);
            prop_assert_eq!(
                codes.lookup(&real, from, start + WINDOW),
                Some(("s".into(), "t".into()))
            );
        }

        #[test]
        fn codes_are_six_digits_starting_with_zero(_n in 0u8..4) {
            let code = random_code().unwrap();
            prop_assert!(is_code(&code) && is_local(&code), "{}", code);
        }

        #[test]
        fn added_codes_are_distinct_and_found(n in 1usize..300) {
            let mut codes = Codes::default();
            let now = Instant::now();
            let mut seen = std::collections::BTreeSet::new();
            for i in 0..n {
                let code = codes.add(&format!("s{i}"), "t").unwrap();
                prop_assert!(is_local(&code));
                prop_assert!(seen.insert(code.clone()), "{} twice", code);
            }
            for (i, code) in seen.iter().enumerate() {
                // Each from its own address, so none runs out of guesses.
                let from = IpAddr::V4(Ipv4Addr::new(10, 0, (i / 250) as u8, (i % 250) as u8));
                prop_assert!(codes.lookup(code, from, now).is_some());
            }
        }

        #[test]
        fn code_shape(s in guess()) {
            prop_assert_eq!(is_code(&s), s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()));
            prop_assert_eq!(is_local(&s), is_code(&s) && s.starts_with('0'));
        }
    }

    proptest! {
        #![proptest_config(fixed_cases(4))]

        #[test]
        fn a_flood_from_many_addresses_stays_bounded(n in MAX_MISSES_TRACKED..MAX_MISSES_TRACKED + 1500) {
            let now = Instant::now();
            let mut codes = Codes::default();
            let real = codes.add("s", "t").unwrap();
            let wrong = if real == "000000" { "000001" } else { "000000" };
            for i in 0..n {
                let from = IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, (i >> 16) as u16, i as u16));
                codes.lookup(wrong, from, now);
            }
            prop_assert!(codes.miss_count() <= MAX_MISSES_TRACKED);
            prop_assert!(codes.lookup(&real, GUEST, now).is_some());
        }
    }

    #[test]
    fn blocked_ip_survives_flood_and_udp_aggregate_cap_bounds_spoofed_guesses() {
        use crate::collab::codes::MAX_UDP_MISSES;
        let now = Instant::now();
        let mut codes = Codes::default();
        let real = codes.add("s", "t").unwrap();
        let attacker = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 99));
        // Attacker exhausts its per-IP allowance.
        for i in 0..MAX_MISSES_PER_IP {
            let g = format!("09{:04}", i);
            let guess = if g == real { "089999" } else { g.as_str() };
            assert!(codes.lookup(guess, attacker, now).is_none());
        }
        assert!(codes.lookup(&real, attacker, now).is_none());
        // Flood from 2,000 other IPs must NOT evict the attacker's lockout.
        for i in 0..2000u32 {
            let other = IpAddr::V6(Ipv6Addr::new(0xfd01, 0, 0, 0, 0, 0, 0, i as u16));
            let _ = codes.lookup("088888", other, now);
        }
        assert!(
            codes.lookup(&real, attacker, now).is_none(),
            "flood evicted blocked attacker IP"
        );
        // Spoofed UDP flood hits MAX_UDP_MISSES aggregate cap while TCP honest guest still joins.
        for i in 0..MAX_UDP_MISSES {
            let spoof = IpAddr::V6(Ipv6Addr::new(0xfd02, 0, 0, 0, 0, 0, 0, i as u16));
            assert!(codes.lookup_udp("077777", spoof, now).is_none());
        }
        assert!(
            codes.lookup_udp(&real, GUEST, now).is_none(),
            "UDP aggregate cap should stop spoofed flood"
        );
        assert!(
            codes.lookup(&real, GUEST, now).is_some(),
            "honest TCP guest must still join during UDP flood"
        );
    }
}

// ── update: version ordering and nightly tags

mod update_props {
    use super::*;
    use crate::update::{nightly_stamp, nightly_tag, version_cmp, version_from_tag};

    /// A number as text, from 0 to far beyond u64, with leading zeros sometimes.
    fn digits() -> impl Strategy<Value = String> {
        prop_oneof![
            (0u64..20).prop_map(|n| n.to_string()),
            any::<u64>().prop_map(|n| n.to_string()),
            "[0-9]{19,40}",
            "0{1,3}[0-9]{1,3}",
        ]
    }

    fn identifier() -> impl Strategy<Value = String> {
        prop_oneof![
            digits(),
            Just("nightly".to_owned()),
            Just("alpha".to_owned()),
            Just("beta".to_owned()),
            Just("rc".to_owned()),
            "[0-9A-Za-z]{1,6}",
            "[0-9]{1,3}[a-z]{1,2}",
        ]
    }

    fn version() -> impl Strategy<Value = String> {
        (
            proptest::collection::vec(
                prop_oneof![8 => digits(), 1 => "[a-z]{1,2}", 1 => Just(String::new())],
                1..5,
            ),
            proptest::option::of(proptest::collection::vec(identifier(), 1..4)),
            proptest::option::of("[0-9a-z.]{1,6}"),
        )
            .prop_map(|(release, pre, build)| {
                let mut v = release.join(".");
                if let Some(pre) = pre {
                    v = format!("{v}-{}", pre.join("."));
                }
                if let Some(build) = build {
                    v = format!("{v}+{build}");
                }
                v
            })
    }

    fn any_version() -> impl Strategy<Value = String> {
        prop_oneof![4 => version(), 1 => any::<String>()]
    }

    fn stamp() -> impl Strategy<Value = String> {
        (2000u32..2100, 1u32..13, 1u32..29, 0u32..24, 0u32..60)
            .prop_map(|(y, mo, d, h, mi)| format!("{y:04}{mo:02}{d:02}{h:02}{mi:02}"))
    }

    proptest! {
        #![proptest_config(cases(512))]

        #[test]
        fn ordering_is_reflexive_and_antisymmetric(a in any_version(), b in any_version()) {
            prop_assert_eq!(version_cmp(&a, &a), Ordering::Equal);
            prop_assert_eq!(version_cmp(&a, &b), version_cmp(&b, &a).reverse());
        }

        #[test]
        fn ordering_is_transitive(a in version(), b in version(), c in version()) {
            let mut v = [a, b, c];
            v.sort_by(|x, y| version_cmp(x, y));
            prop_assert_ne!(version_cmp(&v[0], &v[1]), Ordering::Greater);
            prop_assert_ne!(version_cmp(&v[1], &v[2]), Ordering::Greater);
            prop_assert_ne!(version_cmp(&v[0], &v[2]), Ordering::Greater, "{:?}", v);
            // Equal versions compare the same with everything else.
            if version_cmp(&v[0], &v[1]) == Ordering::Equal {
                prop_assert_eq!(version_cmp(&v[0], &v[2]), version_cmp(&v[1], &v[2]));
            }
        }

        #[test]
        fn numbers_compare_by_value_however_long(x in digits(), y in digits(), pre in any::<bool>()) {
            let strip = |s: &str| s.trim_start_matches('0').to_owned();
            let (sx, sy) = (strip(&x), strip(&y));
            let expected = sx.len().cmp(&sy.len()).then_with(|| sx.cmp(&sy));
            let (a, b) = if pre {
                (format!("1.0.0-rc.{x}"), format!("1.0.0-rc.{y}"))
            } else {
                (format!("1.{x}.0"), format!("1.{y}.0"))
            };
            prop_assert_eq!(version_cmp(&a, &b), expected, "{} vs {}", a, b);
            // Ten times more is always newer, past u64 too.
            if !sx.is_empty() {
                let bigger = format!("{x}0");
                let c = if pre { format!("1.0.0-rc.{bigger}") } else { format!("1.{bigger}.0") };
                prop_assert_eq!(version_cmp(&a, &c), Ordering::Less);
            }
            if let (Ok(nx), Ok(ny)) = (x.parse::<u128>(), y.parse::<u128>()) {
                prop_assert_eq!(expected, nx.cmp(&ny));
            }
        }

        #[test]
        fn a_nightly_sits_between_releases(
            (ma, mi, pa) in (0u32..50, 0u32..50, 0u32..50),
            s1 in stamp(),
            s2 in stamp(),
        ) {
            let base = format!("{ma}.{mi}.{pa}");
            let n1 = format!("{base}-nightly.{s1}");
            let n2 = format!("{base}-nightly.{s2}");
            prop_assert_eq!(version_cmp(&n1, &base), Ordering::Less);
            if pa > 0 {
                prop_assert_eq!(version_cmp(&n1, &format!("{ma}.{mi}.{}", pa - 1)), Ordering::Greater);
            }
            prop_assert_eq!(version_cmp(&n1, &n2), s1.cmp(&s2));
            // Build metadata doesn't count.
            prop_assert_eq!(version_cmp(&format!("{n1}+abc"), &n1), Ordering::Equal);
        }

        #[test]
        fn nightly_tags_read_back(
            (ma, mi, pa) in (0u32..1000, 0u32..1000, 0u32..1000),
            s in stamp(),
        ) {
            let version = format!("{ma}.{mi}.{pa}-nightly.{s}");
            let base = format!("{ma}.{mi}.{pa}");
            prop_assert_eq!(nightly_stamp(&version), Some((base.as_str(), s.as_str())));
            let tag = nightly_tag(&version).unwrap();
            prop_assert!(!tag.contains([' ', ':']));
            prop_assert_eq!(version_from_tag(&tag), version.clone());
            // The older tag form reads the same.
            prop_assert_eq!(version_from_tag(&format!("v{version}")), version);
        }

        #[test]
        fn nightly_stamps_have_one_shape(v in any_version()) {
            if let Some((base, stamp)) = nightly_stamp(&v) {
                let parts: Vec<&str> = base.split('.').collect();
                prop_assert_eq!(parts.len(), 3);
                prop_assert!(parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())));
                prop_assert!(stamp.len() == 12 && stamp.bytes().all(|b| b.is_ascii_digit()));
                // So the tag is safe in a URL and a shell line.
                let tag = nightly_tag(&v).unwrap();
                prop_assert!(tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'));
            } else {
                prop_assert!(nightly_tag(&v).is_none());
            }
        }

        #[test]
        fn tags_never_panic(t in any_version()) {
            let _ = version_from_tag(&t);
            let _ = version_from_tag(&format!("v{t}"));
            let _ = version_from_tag(&format!("v1.0.0-nightly-{t}"));
        }
    }
}

// ── files: percent decoding and natural order

mod files_props {
    use super::*;
    use crate::files::{natural_cmp, percent_decode};

    /// What percent decoding should do: `%` and exactly two hex digits is a byte; anything else
    /// after a `%` is an error.
    fn reference(input: &str) -> Option<Vec<u8>> {
        let b = input.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                let hi = b.get(i + 1).filter(|c| c.is_ascii_hexdigit())?;
                let lo = b.get(i + 2).filter(|c| c.is_ascii_hexdigit())?;
                let pair = [*hi, *lo];
                out.push(u8::from_str_radix(std::str::from_utf8(&pair).unwrap(), 16).unwrap());
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        Some(out)
    }

    fn encode(s: &str, mask: &[bool], upper: bool) -> String {
        s.bytes()
            .enumerate()
            .map(|(i, b)| {
                let always = b == b'%' || !b.is_ascii();
                if always || mask.get(i % mask.len().max(1)).copied().unwrap_or(false) {
                    if upper {
                        format!("%{b:02X}")
                    } else {
                        format!("%{b:02x}")
                    }
                } else {
                    char::from(b).to_string()
                }
            })
            .collect()
    }

    fn sortable() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            Just("a"),
            Just("A"),
            Just("b"),
            Just("0"),
            Just("00"),
            Just("1"),
            Just("01"),
            Just("9"),
            Just("10"),
            Just("-"),
            Just(" "),
            Just("."),
            Just("é"),
            Just("É"),
            Just("İ"),
            Just("ß"),
            Just("٣"),
            Just("z"),
        ];
        prop_oneof![
            proptest::collection::vec(piece, 0..6).prop_map(|p| p.concat()),
            any::<String>(),
        ]
    }

    proptest! {
        #![proptest_config(cases(512))]

        #[test]
        fn decodes_exactly_percent_hex_hex(s in adversarial_string()) {
            let expected = reference(&s).and_then(|b| String::from_utf8(b).ok());
            prop_assert_eq!(percent_decode(&s).ok(), expected);
        }

        #[test]
        fn encoding_round_trips(s in any::<String>(), mask in proptest::collection::vec(any::<bool>(), 1..8), upper in any::<bool>()) {
            prop_assert_eq!(percent_decode(&encode(&s, &mask, upper)), Ok(s));
        }

        #[test]
        fn signs_and_cut_off_escapes_are_refused(prefix in "[a-z/]{0,5}", bad in prop_oneof![
            Just("%+1"), Just("%-1"), Just("%+f"), Just("% 1"), Just("%a"), Just("%"), Just("%g0"), Just("%0g"),
        ]) {
            let input = format!("{prefix}{bad}");
            prop_assert!(percent_decode(&input).is_err(), "{:?}", input);
        }

        #[test]
        fn natural_order_is_a_total_preorder(a in sortable(), b in sortable(), c in sortable()) {
            prop_assert_eq!(natural_cmp(&a, &a), Ordering::Equal);
            prop_assert_eq!(natural_cmp(&a, &b), natural_cmp(&b, &a).reverse());
            let mut v = [a, b, c];
            v.sort_by(|x, y| natural_cmp(x, y));
            prop_assert_ne!(natural_cmp(&v[0], &v[1]), Ordering::Greater);
            prop_assert_ne!(natural_cmp(&v[1], &v[2]), Ordering::Greater);
            prop_assert_ne!(natural_cmp(&v[0], &v[2]), Ordering::Greater, "{:?}", v);
            if natural_cmp(&v[0], &v[1]) == Ordering::Equal {
                prop_assert_eq!(natural_cmp(&v[0], &v[2]), natural_cmp(&v[1], &v[2]));
            }
        }

        #[test]
        fn numbers_sort_by_value(x in 0u64..1_000_000, y in 0u64..1_000_000, stem in "[a-z]{0,4}") {
            prop_assert_eq!(
                natural_cmp(&format!("{stem}{x}.md"), &format!("{stem}{y}.md")),
                x.cmp(&y)
            );
        }
    }
}

// ── plugins: the files a plugin may serve

mod plugins_props {
    use super::*;
    use crate::plugins::{safe_relative, valid_id};
    use std::path::Component;

    proptest! {
        #![proptest_config(cases(1024))]

        #[test]
        fn plugin_paths_stay_inside_their_plugin(path in adversarial_string()) {
            if let Some(rel) = safe_relative(&path) {
                prop_assert!(rel.is_relative());
                prop_assert!(rel.components().all(|c| matches!(c, Component::Normal(_))), "{:?}", rel);
                let first = rel.components().next().unwrap().as_os_str().to_str().unwrap().to_owned();
                prop_assert!(valid_id(&first), "first segment {:?}", first);
                let text = rel.to_string_lossy();
                prop_assert!(!text.split(['/', '\\']).any(|p| p == ".."));
                prop_assert!(!text.contains(['\\', ':', '\0']), "{:?}", text);
            }
        }

        #[test]
        fn traversal_is_refused(id in "[a-z0-9-]{1,10}", dots in prop_oneof![
            Just(".."), Just("%2e%2e"), Just("%2E%2E"), Just(".%2e"),
        ], rest in "[a-z]{1,5}") {
            for path in [
                format!("{id}/{dots}/{rest}"),
                format!("{dots}/{id}/{rest}"),
                format!("{id}%2f{dots}%2f{rest}"),
            ] {
                prop_assert!(safe_relative(&path).is_none(), "{:?}", path);
            }
        }

        #[test]
        fn plugin_files_are_found(id in "[a-z0-9-]{1,20}", file in "[a-zA-Z0-9_]{1,10}\\.(js|css|json)") {
            let rel = safe_relative(&format!("/{id}/{file}")).expect("a plain plugin file");
            prop_assert_eq!(rel, std::path::PathBuf::from(&id).join(&file));
        }

        #[test]
        fn ids_are_lowercase_words(id in adversarial_string()) {
            let expected = !id.is_empty()
                && id.len() <= 64
                && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            prop_assert_eq!(valid_id(&id), expected);
        }
    }
}

// ── agents: Writan's entry in a TOML config (Codex, Grok Build)

mod agents_props {
    use super::*;
    use crate::agents::{
        has_server, remove_toml_server, server_url, set_toml_server, valid_mcp_url,
    };

    /// A config built from pieces, each line marked as Writan's own or someone else's.
    #[derive(Debug, Clone)]
    struct Config {
        lines: Vec<(String, bool)>,
    }

    impl Config {
        fn text(&self, trailing_newline: bool) -> String {
            let mut s = self
                .lines
                .iter()
                .map(|(l, _)| l.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if trailing_newline && !s.is_empty() {
                s.push('\n');
            }
            s
        }
    }

    fn lines(items: &[&str], ours: bool) -> Vec<(String, bool)> {
        items.iter().map(|l| (l.to_string(), ours)).collect()
    }

    fn root_line() -> impl Strategy<Value = Vec<(String, bool)>> {
        prop_oneof![
            Just(lines(&["model = \"o3\""], false)),
            Just(lines(&["# a comment"], false)),
            Just(lines(&[""], false)),
            Just(lines(
                &["approval = \"never\" # [mcp_servers.writan]"],
                false
            )),
            Just(lines(&["mcp_servers.writan.url = \"http://old\""], true)),
            Just(lines(&["mcp_servers.other.url = \"http://other\""], false)),
        ]
    }

    fn other_body() -> impl Strategy<Value = Vec<(String, bool)>> {
        prop_oneof![
            Just(lines(&["k = \"v\""], false)),
            Just(lines(&["url = \"http://x\""], false)),
            Just(lines(&["# note"], false)),
            Just(lines(&[""], false)),
            Just(lines(&["writan = { url = \"http://not-ours\" }"], false)),
        ]
    }

    fn mcp_servers_body() -> impl Strategy<Value = Vec<(String, bool)>> {
        prop_oneof![
            Just(lines(&["other = { url = \"http://o\" }"], false)),
            Just(lines(&["writan = { url = \"http://old\" }"], true)),
            Just(lines(&["writan = { url = \"http://o{\" } # }"], true)),
            Just(lines(
                &[
                    "writan = {",
                    "  url = \"http://old\",",
                    "  env = { A = \"}\" },",
                    "}"
                ],
                true
            )),
            Just(lines(&["writan.url = \"http://old\""], true)),
            Just(lines(&["\"writan\".enabled = true"], true)),
            Just(lines(&["# servers"], false)),
            Just(lines(&[""], false)),
        ]
    }

    fn table() -> impl Strategy<Value = Vec<(String, bool)>> {
        let other = (
            prop_oneof![
                Just("[model_providers.x]"),
                Just("[mcp_servers.other]"),
                Just("[mcp_servers.other.env]"),
                Just("[mcp_servers.writan2]"),
                Just("[profiles.fast]"),
                Just("[[hooks]]"),
                Just("[\"'mcp_servers'\".writan]"),
                Just("[mcp_servers.\"writan.x\"]"),
            ],
            proptest::collection::vec(other_body(), 0..3),
        )
            .prop_map(|(h, body)| {
                let mut out = vec![(h.to_string(), false)];
                out.extend(body.into_iter().flatten());
                out
            });
        let servers = proptest::collection::vec(mcp_servers_body(), 0..4).prop_map(|body| {
            let mut out = vec![("[mcp_servers]".to_string(), false)];
            out.extend(body.into_iter().flatten());
            out
        });
        let ours = (
            prop_oneof![
                Just("[mcp_servers.writan]"),
                Just("[ mcp_servers.\"writan\" ]"),
                Just("[mcp_servers.writan] # Writan"),
                Just("['mcp_servers'.'writan']"),
                Just("[mcp_servers.writan.env]"),
                Just("[mcp_servers.writan.tools.x]"),
                Just("[[mcp_servers.writan]]"),
            ],
            proptest::collection::vec(
                prop_oneof![
                    Just("url = \"http://old\""),
                    Just("TOKEN = \"x\""),
                    Just("# inside"),
                    Just(""),
                ],
                0..3,
            ),
        )
            .prop_map(|(h, body)| {
                let mut out = vec![(h.to_string(), true)];
                out.extend(body.into_iter().map(|l| (l.to_string(), true)));
                out
            });
        prop_oneof![3 => other, 2 => servers, 2 => ours]
    }

    fn config() -> impl Strategy<Value = Config> {
        (
            proptest::collection::vec(root_line(), 0..4),
            proptest::collection::vec(table(), 0..6),
        )
            .prop_map(|(root, tables)| Config {
                lines: root
                    .into_iter()
                    .flatten()
                    .chain(tables.into_iter().flatten())
                    .collect(),
            })
    }

    fn url() -> impl Strategy<Value = String> {
        (
            1u16..,
            "[a-f0-9]{8,32}",
            prop_oneof![Just("codex"), Just("grok")],
        )
            .prop_map(|(port, tok, agent)| {
                format!("http://127.0.0.1:{port}/mcp/{tok}?agent={agent}")
            })
    }

    proptest! {
        #![proptest_config(cases(512))]

        #[test]
        fn setting_leaves_one_table_and_everything_else(cfg in config(), url in url(), nl in any::<bool>()) {
            let text = cfg.text(nl);
            prop_assume!(text.parse::<toml_edit::DocumentMut>().is_ok());
            let out = set_toml_server(&text, &url);
            let parsed = out.parse::<toml_edit::DocumentMut>().expect("output must be valid TOML");
            prop_assert_eq!(server_url("config.toml", &out), Some(url.clone()));
            prop_assert!(has_server("config.toml", &out));
            // Every non-writan key/table in the original TOML must survive identically.
            let orig = text.parse::<toml_edit::DocumentMut>().unwrap();
            for (k, v) in orig.iter() {
                if k != "mcp_servers" {
                    prop_assert_eq!(parsed.get(k).map(|x| x.to_string()), Some(v.to_string()));
                }
            }
            if let Some(orig_servers) = orig.get("mcp_servers").and_then(|s| s.as_table_like()) {
                let new_servers = parsed.get("mcp_servers").and_then(|s| s.as_table_like()).unwrap();
                for (k, v) in orig_servers.iter() {
                    if k != "writan" {
                        prop_assert_eq!(new_servers.get(k).map(|x| x.to_string()), Some(v.to_string()));
                    }
                }
            }
            prop_assert!(out.ends_with('\n'));
        }

        #[test]
        fn setting_twice_is_setting_once(cfg in config(), url in url(), nl in any::<bool>()) {
            let text = cfg.text(nl);
            prop_assume!(text.parse::<toml_edit::DocumentMut>().is_ok());
            let once = set_toml_server(&text, &url);
            prop_assert_eq!(set_toml_server(&once, &url), once);
        }

        #[test]
        fn removing_leaves_no_trace(cfg in config(), nl in any::<bool>()) {
            let text = cfg.text(nl);
            prop_assume!(text.parse::<toml_edit::DocumentMut>().is_ok());
            let out = remove_toml_server(&text);
            prop_assert!(out.parse::<toml_edit::DocumentMut>().is_ok());
            prop_assert!(!has_server("config.toml", &out), "{}", out);
            prop_assert_eq!(server_url("config.toml", &out), None);
            prop_assert_eq!(remove_toml_server(&out), out.clone());
        }

        #[test]
        fn set_then_remove_is_remove(cfg in config(), url in url()) {
            let text = cfg.text(true);
            prop_assume!(text.parse::<toml_edit::DocumentMut>().is_ok());
            let removed = remove_toml_server(&set_toml_server(&text, &url));
            prop_assert!(!has_server("config.toml", &removed));
            prop_assert_eq!(server_url("config.toml", &removed), None);
        }

        #[test]
        fn mcp_urls_are_plain(url in prop_oneof![url(), any::<String>(), "http://[ -~\u{0}-\u{1f}\u{7f}\u{85}\u{a0}\u{2028}]{0,12}"]) {
            if valid_mcp_url(&url) {
                prop_assert!(url.starts_with("http://") && url.len() > 7);
                prop_assert!(!url.chars().any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '\\')));
            }
        }
    }

    #[test]
    fn toml_multiline_strings_inline_tables_and_quoted_keys_are_safe() {
        // Sol H3: line inside triple-quoted multiline string must NOT be mistaken for a real server!
        let with_multiline =
            "developer_instructions = \"\"\"\nmcp_servers.writan.url = \"http://old\"\n\"\"\"\n";
        assert!(!has_server("config.toml", with_multiline));
        assert_eq!(server_url("config.toml", with_multiline), None);
        assert_eq!(remove_toml_server(with_multiline), with_multiline);
        let added = set_toml_server(with_multiline, "http://127.0.0.1:4100/mcp/abc?agent=codex");
        let doc = added.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(
            doc["developer_instructions"].as_str(),
            Some("mcp_servers.writan.url = \"http://old\"\n")
        );
        assert_eq!(
            server_url("config.toml", &added).as_deref(),
            Some("http://127.0.0.1:4100/mcp/abc?agent=codex")
        );

        // Inline mcp_servers table containing a sibling server must preserve the sibling!
        let inline = "mcp_servers = { other = { url = \"http://other\" }, writan = { url = \"http://old\" } }\n";
        assert_eq!(
            server_url("config.toml", inline).as_deref(),
            Some("http://old")
        );
        let updated = set_toml_server(inline, "http://127.0.0.1:4200/mcp/xyz?agent=codex");
        let doc2 = updated.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(
            doc2["mcp_servers"]["other"]["url"].as_str(),
            Some("http://other")
        );
        assert_eq!(
            doc2["mcp_servers"]["writan"]["url"].as_str(),
            Some("http://127.0.0.1:4200/mcp/xyz?agent=codex")
        );
        let removed = remove_toml_server(&updated);
        let doc3 = removed.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(
            doc3["mcp_servers"]["other"]["url"].as_str(),
            Some("http://other")
        );
        assert!(!has_server("config.toml", &removed));

        // Escaped/quoted key header replaces cleanly without duplicate tables.
        let quoted = "[\"mcp_servers\".\"writan\"]\nurl = \"http://old\"\n[mcp_servers.writan.env]\nFOO = \"bar\"\n";
        let q_out = set_toml_server(quoted, "http://127.0.0.1:4300/mcp/q?agent=codex");
        assert!(q_out.parse::<toml_edit::DocumentMut>().is_ok());
        assert_eq!(
            server_url("config.toml", &q_out).as_deref(),
            Some("http://127.0.0.1:4300/mcp/q?agent=codex")
        );
    }
}

// ── render_report, tex and p2p helpers

mod misc_props {
    use super::*;
    use crate::collab::p2p::{encode_invite, parse_invite, DirectoryEntry, SCHEME};
    use crate::render_report::endpoint;
    use crate::tex::safe_name;
    use iroh::{EndpointAddr, SecretKey};
    use std::net::SocketAddr;

    fn endpoint_like() -> impl Strategy<Value = String> {
        let scheme = prop_oneof![
            Just("https://"),
            Just("http://"),
            Just("HTTPS://"),
            Just("ftp://"),
            Just("javascript:"),
            Just(""),
        ];
        let host = prop_oneof![
            Just("localhost".to_owned()),
            Just("127.0.0.1".to_owned()),
            Just("localhost.evil".to_owned()),
            Just("127.0.0.1.evil.com".to_owned()),
            Just("user@localhost".to_owned()),
            Just("example.com".to_owned()),
            Just("[::1]".to_owned()),
            "[a-z0-9.:-]{0,12}",
        ];
        let port = prop_oneof![Just(""), Just(":8787"), Just(":")];
        let path = prop_oneof![
            Just("/reports"),
            Just("/reports/"),
            Just("/reports?x=1"),
            Just("/a/reports"),
            Just("/"),
            Just(""),
            Just("/reports#x"),
        ];
        let pad = prop_oneof![Just(""), Just(" "), Just("\n")];
        (pad.clone(), scheme, host, port, path, pad)
            .prop_map(|(a, s, h, p, path, b)| format!("{a}{s}{h}{p}{path}{b}"))
    }

    proptest! {
        #![proptest_config(cases(1024))]

        #[test]
        fn reports_go_only_to_https_or_this_computer(url in prop_oneof![endpoint_like(), any::<String>()]) {
            if let Ok(ok) = endpoint(&url) {
                prop_assert_eq!(ok.as_str(), url.trim());
                prop_assert!(ok.ends_with("/reports"));
                let rest = ok.strip_prefix("https://").or_else(|| ok.strip_prefix("http://"));
                prop_assert!(rest.is_some(), "{}", ok);
                let authority = rest.unwrap().strip_suffix("/reports").unwrap();
                prop_assert!(!authority.is_empty());
                prop_assert!(authority.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')));
                if !ok.starts_with("https://") {
                    let host = authority.split(':').next().unwrap();
                    prop_assert!(host == "localhost" || host == "127.0.0.1", "{}", ok);
                }
            }
        }

        #[test]
        fn tex_names_are_safe(name in adversarial_string(), fallback in "[a-z]{1,8}") {
            let out = safe_name(&name, &fallback);
            prop_assert!(!out.is_empty());
            prop_assert!(out.chars().count() <= 64);
            prop_assert!(out.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
            let kept: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(64).collect();
            prop_assert_eq!(out, if kept.is_empty() { fallback } else { kept });
        }

        #[test]
        fn invites_round_trip(
            secret in any::<[u8; 32]>(),
            session in any::<String>(),
            key in "[A-Za-z0-9_-]{0,40}",
            addr in proptest::option::of(any::<(u32, u16)>()),
            pad in prop_oneof![Just(""), Just(" "), Just("\n")],
        ) {
            let mut endpoint = EndpointAddr::new(SecretKey::from_bytes(&secret).public());
            if let Some((ip, port)) = addr {
                endpoint = endpoint.with_ip_addr(SocketAddr::from((std::net::Ipv4Addr::from(ip), port)));
            }
            let entry = DirectoryEntry { addr: endpoint, session, key };
            let invite = encode_invite(&entry).unwrap();
            prop_assert!(invite.starts_with(SCHEME));
            prop_assert!(invite[SCHEME.len()..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
            let back = parse_invite(&format!("{pad}{invite}{pad}")).unwrap();
            prop_assert_eq!(
                serde_json::to_value(&back).unwrap(),
                serde_json::to_value(&entry).unwrap()
            );
        }

        #[test]
        fn bad_invites_are_refused_not_panicked(s in any::<String>()) {
            let _ = parse_invite(&s);
            let _ = parse_invite(&format!("{SCHEME}{s}"));
            let web = format!("https://{s}");
            prop_assert!(parse_invite(&web).is_err());
        }
    }
}

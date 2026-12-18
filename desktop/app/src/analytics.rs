// Anonymous usage analytics, as main's src/state/analytics.ts and
// src/lib/analytics/events.ts. Nothing leaves this computer unless the build
// has a PostHog key (WRITAN_POSTHOG_KEY, from the repository's POSTHOG_KEY
// variable) and the setting is on. Until someone decides, the setting is the
// default for where they are: on outside Europe, off in the EU, the EEA, the
// UK and Switzerland. Turning it off drops the waiting events and this
// install's ID. Events carry numbers, booleans and short fixed words only,
// never names, paths, text or errors' messages (docs/internals/analytics.md).
// desktop/services/src/analytics.rs posts the batches.
use crate::Workspace;
use gpui::{Context, Window};
use serde_json::{Value, json};
use std::time::Duration;

const FLUSH: Duration = Duration::from_secs(30);
/// Events kept waiting at most; the oldest go first.
const QUEUE_CAP: usize = 200;
const HOST: &str = "https://us.i.posthog.com";

fn key() -> Option<&'static str> {
    option_env!("WRITAN_POSTHOG_KEY").filter(|k| !k.trim().is_empty())
}

#[derive(Default)]
pub struct Analytics {
    queue: Vec<Value>,
    flushing: bool,
    /// Files autosave saved this session; each counts once.
    pub autosaved: std::collections::HashSet<std::path::PathBuf>,
}

/// main's KINDS, for a file name.
pub fn kind(name: &str) -> &'static str {
    crate::ui::settings::kind_of(name).unwrap_or("other")
}

const EXTENSIONS: [&str; 27] = [
    "docx", "pptx", "ppt", "xlsx", "xlsm", "csv", "tsv", "pdf", "md", "markdown", "txt", "tex",
    "png", "jpg", "jpeg", "heic", "heif", "webp", "avif", "gif", "bmp", "tif", "tiff", "ico",
    "svg", "emf", "wmf",
];

pub fn extension(name: &str) -> &'static str {
    let ext = crate::file::extension(name);
    EXTENSIONS
        .iter()
        .find(|e| **e == ext)
        .copied()
        .unwrap_or("other")
}

pub fn size_bucket(bytes: u64) -> &'static str {
    match bytes {
        b if b < 100 * 1024 => "<100KB",
        b if b < 1024 * 1024 => "100KB-1MB",
        b if b < 10 * 1024 * 1024 => "1-10MB",
        b if b < 50 * 1024 * 1024 => "10-50MB",
        _ => "50MB+",
    }
}

/// `1.2.0`, `1.2.0-nightly.202612180000` or `other`, as main's versionOf.
pub fn version_of(v: &str) -> &str {
    let (base, rest) = v.split_once('-').unwrap_or((v, ""));
    let plain = base.split('.').count() == 3
        && base
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let nightly = rest.is_empty()
        || rest
            .strip_prefix("nightly.")
            .is_some_and(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit()));
    if plain && nightly { v } else { "other" }
}

/// The country codes of the EU, the EEA, the UK and Switzerland, and their territories.
const EUROPE: [&str; 45] = [
    "AT", "BE", "BG", "HR", "CY", "CZ", "DK", "EE", "FI", "FR", "DE", "GR", "HU", "IE", "IT", "LV",
    "LT", "LU", "MT", "NL", "PL", "PT", "RO", "SK", "SI", "ES", "SE", "IS", "LI", "NO", "GB", "CH",
    "AX", "FO", "GI", "GG", "JE", "IM", "SJ", "GF", "GP", "MQ", "RE", "YT", "MF",
];
const EUROPEAN_ZONES: [&str; 21] = [
    "Atlantic/Reykjavik",
    "Atlantic/Canary",
    "Atlantic/Madeira",
    "Atlantic/Azores",
    "Atlantic/Faroe",
    "Atlantic/Faeroe",
    "Atlantic/Jan_Mayen",
    "Arctic/Longyearbyen",
    "Asia/Nicosia",
    "Asia/Famagusta",
    "Africa/Ceuta",
    "America/Cayenne",
    "America/Guadeloupe",
    "America/Martinique",
    "America/Marigot",
    "Indian/Reunion",
    "Indian/Mayotte",
    "GB",
    "Eire",
    "Iceland",
    "Portugal",
];

/// Whether the setting starts on, worked out on this computer as main's
/// defaultAnalyticsOn: the time zone decides when it names a place, then the
/// region of the system's language or location.
pub fn default_on(zone: &str, region: Option<&str>) -> bool {
    let placeless = zone.is_empty()
        || zone == "UTC"
        || zone == "GMT"
        || zone.starts_with("Etc/")
        || zone == "Universal"
        || zone == "Zulu";
    if !placeless {
        return !(zone.starts_with("Europe/")
            || EUROPEAN_ZONES.contains(&zone)
            || ["GB-Eire", "Poland", "WET", "CET", "MET", "EET"].contains(&zone));
    }
    !region.is_some_and(|r| EUROPE.contains(&r.to_ascii_uppercase().as_str()))
}

/// The system's time zone name, like `Europe/Berlin`, where it has one.
fn zone() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        return tz.trim_start_matches(':').to_owned();
    }
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| {
            let p = p.to_string_lossy().into_owned();
            p.split_once("zoneinfo/").map(|(_, z)| z.to_owned())
        })
        .unwrap_or_default()
}

fn language() -> String {
    std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .ok()
        .and_then(|l| l.split('.').next().map(|t| t.replace('_', "-")))
        .filter(|l| !l.is_empty() && l != "C" && l != "POSIX")
        .unwrap_or_else(|| "other".into())
}

impl Workspace {
    /// Whether the setting shows as on: the choice, or the default for where this is.
    pub fn analytics_on(&self) -> bool {
        self.prefs.analytics.unwrap_or_else(|| {
            default_on(
                &zone(),
                writan_services::analytics::system_region().as_deref(),
            )
        })
    }

    /// Records one event. `properties` hold only numbers, booleans and main's fixed words.
    pub fn track(&mut self, event: &'static str, mut properties: Value) {
        if key().is_none() || self.prefs.analytics == Some(false) {
            return;
        }
        let channel = self.prefs.update_channel.clone();
        if let Some(p) = properties.as_object_mut() {
            p.insert(
                "app_version".into(),
                version_of(crate::updates::VERSION).into(),
            );
            p.insert("channel".into(), channel.into());
            p.insert("language".into(), language().into());
        }
        let t = time::OffsetDateTime::now_utc();
        let timestamp = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            t.year(),
            u8::from(t.month()),
            t.day(),
            t.hour(),
            t.minute(),
            t.second(),
            t.millisecond()
        );
        self.analytics
            .queue
            .push(json!({ "event": event, "timestamp": timestamp, "properties": properties }));
        let over = self.analytics.queue.len().saturating_sub(QUEUE_CAP);
        self.analytics.queue.drain(..over);
    }

    /// The person's choice. Off drops what's waiting and this install's ID.
    pub fn set_analytics(&mut self, on: bool) {
        self.prefs.analytics = Some(on);
        if !on {
            self.analytics.queue.clear();
            self.prefs.analytics_id = None;
        }
        self.save_preferences();
    }

    fn install_id(&mut self) -> String {
        if let Some(id) = &self.prefs.analytics_id {
            return id.clone();
        }
        // A random version 4 UUID, from the system's randomness through the hasher.
        let mut bytes = [0u8; 16];
        let seed = format!(
            "{:?}{:?}{}",
            std::time::SystemTime::now(),
            std::thread::current().id(),
            std::process::id()
        );
        let hash = blake3::hash(seed.as_bytes());
        bytes.copy_from_slice(&hash.as_bytes()[..16]);
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let id = format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        );
        self.prefs.analytics_id = Some(id.clone());
        self.save_preferences();
        id
    }

    /// Sends what's waiting, when the person allows it.
    pub fn flush_analytics(&mut self, final_flush: bool, cx: &mut Context<Self>) {
        let Some(key) = key() else { return };
        if !self.analytics_on()
            || self.analytics.queue.is_empty()
            || (self.analytics.flushing && !final_flush)
        {
            return;
        }
        let id = self.install_id();
        let events: Vec<Value> = self
            .analytics
            .queue
            .drain(..)
            .map(|mut e| {
                if let Some(p) = e["properties"].as_object_mut() {
                    p.insert("distinct_id".into(), id.clone().into());
                    p.insert("$process_person_profile".into(), false.into());
                    p.insert("$geoip_disable".into(), true.into());
                    p.insert("$lib".into(), "writan".into());
                }
                e
            })
            .collect();
        let send = writan_services::analytics::analytics_send(HOST.into(), key.into(), events);
        if final_flush {
            // Quitting waits at most 1.5 seconds for the last batch, as main does.
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(writan_services::remote::client::block(send));
            });
            let _ = rx.recv_timeout(Duration::from_millis(1500));
            return;
        }
        self.analytics.flushing = true;
        cx.spawn(async move |this, cx| {
            let _ = writan_services::remote::client::run(send).await;
            let _ = this.update(cx, |this, _| this.analytics.flushing = false);
        })
        .detach()
    }

    /// At start: app_launched, app_updated after an update, app_active once a
    /// day, and a flush every 30 seconds.
    pub fn start_analytics(
        &mut self,
        launch_ms: f64,
        first_launch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = crate::updates::VERSION.to_owned();
        if let Some(before) = self.prefs.analytics_version.clone()
            && before != now
        {
            self.track(
                "app_updated",
                json!({ "from_version": version_of(&before), "to_version": version_of(&now) }),
            );
        }
        self.prefs.analytics_version = Some(now);
        self.track(
            "app_launched",
            json!({ "first_launch": first_launch, "launch_ms": launch_ms.round() }),
        );
        self.check_day();
        self.save_preferences();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(FLUSH).await;
                if this
                    .update(cx, |this, cx| {
                        this.check_day();
                        this.flush_analytics(false, cx)
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// One app_active per calendar day, so a copy left open counts each day.
    fn check_day(&mut self) {
        if self.prefs.analytics == Some(false) {
            return;
        }
        let today = time::OffsetDateTime::now_local()
            .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
            .date()
            .to_string();
        if self.prefs.analytics_day.as_deref() == Some(today.as_str()) {
            return;
        }
        self.prefs.analytics_day = Some(today);
        self.save_preferences();
        self.track("app_active", json!({}));
    }

    /// Events for commands, counted where every menu, shortcut and the palette meet, as main counts them.
    pub fn track_command(&mut self, cmd: &str) {
        let feature = match cmd {
            "Command palette" => "command_palette",
            "Find" => "find",
            "Replace" => "find_replace",
            "Version history" => "version_history",
            "Print" | "Print…" => "print",
            "Open folder" => "open_folder",
            "Document" | "Workbook" | "Presentation" | "Markdown" | "Plain text" | "LaTeX" => {
                "new_document"
            }
            "Bundle open files to PDF" => "bundle_pdf",
            "Play from start" | "Play from this slide" => "present_slides",
            "Focus mode" => "focus_mode",
            "Typewriter" => "typewriter_scrolling",
            "Recognize text" => "ocr",
            "Edit with preview" => "split_view",
            _ => "",
        };
        if !feature.is_empty() {
            return self.track_feature(feature);
        }
        let (format, delivery) = match cmd {
            "Export PDF" => ("pdf", "save"),
            "Export Markdown" => ("md", "save"),
            "Copy as Markdown" => ("md", "copy"),
            "Export text" => ("txt", "save"),
            "Word (.docx)" => ("docx", "open"),
            "Excel (.xlsx)" => ("xlsx", "open"),
            "PowerPoint (.pptx)" => ("pptx", "open"),
            "CSV (.csv)" => ("csv", "open"),
            "Markdown (.md)" => ("md", "open"),
            "Plain text (.txt)" => ("txt", "open"),
            _ => return,
        };
        let from = self
            .tabs
            .get(self.active)
            .map_or("other", |t| kind(t.name()));
        self.track(
            "document_exported",
            json!({ "from_kind": from, "to_format": format, "delivery": delivery }),
        );
    }

    /// main's feature_used.
    pub fn track_feature(&mut self, feature: &'static str) {
        let kind = self.tabs.get(self.active).map(|t| kind(t.name()));
        let mut p = json!({ "feature": feature });
        if let Some(k) = kind {
            p["kind"] = k.into();
        }
        self.track("feature_used", p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn europe_starts_off_and_elsewhere_on() {
        assert!(!default_on("Europe/Berlin", None));
        assert!(!default_on("Atlantic/Canary", Some("AU")));
        assert!(default_on("Australia/Sydney", Some("GB")));
        assert!(!default_on("UTC", Some("gb")));
        assert!(default_on("Etc/UTC", Some("US")));
        assert!(default_on("", None));
    }

    #[test]
    fn properties_stay_coarse() {
        assert_eq!(size_bucket(2048), "<100KB");
        assert_eq!(size_bucket(20 << 20), "10-50MB");
        assert_eq!(extension("Plan.DOCX"), "docx");
        assert_eq!(extension("archive.zip"), "other");
        assert_eq!(kind("a.tex"), "latex");
        assert_eq!(
            version_of("1.2.0-nightly.202612180000"),
            "1.2.0-nightly.202612180000"
        );
        assert_eq!(version_of("1.2.0-dev"), "other");
    }
}

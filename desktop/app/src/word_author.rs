// The name tracked changes and comments carry, as main's "Your name", kept in
// the profile. Tracked changes also carry the time each edit was made.
use crate::document::Tab;
use std::sync::Mutex;

static NAME: Mutex<Option<String>> = Mutex::new(None);

fn file() -> Option<std::path::PathBuf> {
    crate::storage::profile().map(|p| p.join("author-name.txt"))
}

/// The saved name, or an empty string.
pub fn author() -> String {
    let mut name = NAME.lock().unwrap_or_else(|e| e.into_inner());
    name.get_or_insert_with(|| {
        file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|s| s.trim().to_owned())
            .unwrap_or_default()
    })
    .clone()
}

pub fn set_author(value: &str) -> anyhow::Result<()> {
    let value = value.trim();
    anyhow::ensure!(!value.is_empty(), "Enter your name");
    if let Some(f) = file() {
        if let Some(dir) = f.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(f, value)?;
    }
    *NAME.lock().unwrap_or_else(|e| e.into_inner()) = Some(value.to_owned());
    Ok(())
}

/// The time now in whole seconds, as Word writes it.
pub fn now() -> String {
    let t = time::OffsetDateTime::now_utc();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

impl Tab {
    /// Call before an edit: it carries the author and, while tracking, the time.
    pub fn stamp(&mut self) {
        // An edit lays out the whole of a document still opening progressively.
        if self.progressive == crate::document::Progressive::Prefix {
            self.progressive = crate::document::Progressive::Finish;
        }
        self.doc.set_author(&author());
        if self.doc.tracking() {
            self.doc.set_now(&now())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracked_edits_carry_the_author_and_time() {
        *NAME.lock().unwrap() = Some("Ada Lovelace".into());
        let mut t = Tab::blank();
        t.doc.set_tracking(true);
        t.stamp();
        t.doc.insert_text("new");
        let r = t.doc.revisions();
        assert_eq!(r[0].author, "Ada Lovelace");
        let date = r[0].date.clone().expect("a date");
        assert_eq!(date.len(), 20);
        assert!(date.ends_with('Z') && date.as_bytes()[10] == b'T', "{date}");
        assert_eq!(now().len(), 20);
    }
}

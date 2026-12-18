//! The platform's spell checker, which Word, Slides, Markdown and the
//! Check spelling review all ask: Hunspell on Linux, NSSpellChecker on macOS
//! and ISpellChecker on Windows. Words come from one tokenizer,
//! `word_spelling::words_in`, and learned and ignored words are shared.
//!
//! Linux checks on a background thread and Windows on its checker's own
//! thread. macOS asks NSSpellChecker on the UI thread, as the crate does.
use crate::word_spelling::{IGNORED, LEARNED, words_in};
use crate::{Context, File, Host, Model, Window, Workspace};
use gpui::{BackgroundExecutor, Task};
use office_engine::pos::{Pos, Selection};
#[cfg(not(windows))]
use writan_spelling::Speller;

#[cfg(target_os = "linux")]
pub fn linux_speller() -> &'static std::sync::Mutex<writan_spelling::linux::Hunspell> {
    use writan_spelling::linux::{Hunspell, SPELLER};
    SPELLER.get_or_init(|| {
        std::sync::Mutex::new(Hunspell::load(
            crate::storage::profile().map(|p| p.join("spelling-words.txt")),
        ))
    })
}

/// The misspelled words among `words`, in their order.
#[cfg(not(windows))]
pub fn misspelled_now(words: &[String]) -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        linux_speller()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .misspelled(words)
    }
    #[cfg(target_os = "macos")]
    {
        use writan_spelling::{MAC_BATCH_WORDS, mac};
        objc2::rc::autoreleasepool(|_| {
            words
                .chunks(MAC_BATCH_WORDS)
                .flat_map(mac::check_chunk)
                .collect()
        })
    }
}

/// The misspelled words among `words`, in their order.
pub fn misspelled(words: Vec<String>, bg: &BackgroundExecutor) -> Task<Vec<String>> {
    if words.is_empty() {
        return Task::ready(Vec::new());
    }
    #[cfg(target_os = "linux")]
    return bg.spawn(async move { misspelled_now(&words) });
    #[cfg(target_os = "macos")]
    {
        let _ = bg;
        Task::ready(misspelled_now(&words))
    }
    #[cfg(windows)]
    bg.spawn(async move {
        writan_spelling::win::dispatch(move |s| s.misspelled(&words))
            .await
            .unwrap_or_default()
    })
}

/// The checker's corrections for `word`.
pub fn suggestions(word: String, bg: &BackgroundExecutor) -> Task<Vec<String>> {
    #[cfg(target_os = "linux")]
    return bg.spawn(async move {
        linux_speller()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .suggest(&word)
    });
    #[cfg(target_os = "macos")]
    {
        let _ = bg;
        Task::ready(objc2::rc::autoreleasepool(|_| {
            writan_spelling::mac::Mac.suggest(&word)
        }))
    }
    #[cfg(windows)]
    bg.spawn(async move {
        writan_spelling::win::dispatch(move |s| s.suggest(&word))
            .await
            .unwrap_or_default()
    })
}

/// Adds `word` to the system's dictionary. It stays clear this session even
/// when a check that started earlier still flags it.
pub fn learn(word: String, bg: &BackgroundExecutor) {
    LEARNED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(word.clone());
    #[cfg(target_os = "linux")]
    {
        let _ = bg;
        linux_speller()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .learn(&word)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = bg;
        writan_spelling::mac::Mac.learn(&word)
    }
    #[cfg(windows)]
    bg.spawn(async move {
        let _ = writan_spelling::win::dispatch(move |s| s.learn(&word)).await;
    })
    .detach();
}

/// View › Check spelling: one misspelled word at a time, with corrections.
#[derive(Default)]
pub struct Review {
    pub word: String,
    pub suggestions: Vec<String>,
}

impl File {
    /// The words to check, in order, each once, leaving out learned and ignored ones.
    fn words(&self) -> Option<Vec<String>> {
        let text = match self {
            File::Word(t) => office_core::model::blocks_text(t.doc.body()),
            File::Other(n) => match &n.model {
                // Every slide, as main's review covers the whole deck.
                Model::Slides(v) => (0..v.slides().len())
                    .flat_map(|i| v.slide_text_of(i))
                    .map(|(_, _, s)| s)
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => return None,
            },
        };
        let ignored = IGNORED.lock().unwrap_or_else(|e| e.into_inner());
        let learned = LEARNED.lock().unwrap_or_else(|e| e.into_inner());
        let mut seen = std::collections::HashSet::new();
        Some(
            words_in(&text)
                .into_iter()
                .map(|(a, b)| &text[a..b])
                .filter(|w| !ignored.contains(*w) && !learned.contains(*w) && seen.insert(*w))
                .map(str::to_owned)
                .collect(),
        )
    }
    fn correct(&mut self, word: &str, by: Option<&str>, host: &mut Host) -> bool {
        match self {
            File::Word(t) => {
                let hits = t.doc.find(word, true, true);
                let Some((path, a, b)) = hits.first() else {
                    return false;
                };
                t.doc.exit_header_footer();
                if let Some(by) = by {
                    t.doc.replace(&hits[..1], by)
                } else {
                    t.doc.set_selection(Selection {
                        anchor: Pos::new(path.clone(), *a),
                        focus: Pos::new(path.clone(), *b),
                    })
                }
                t.goto(host);
                true
            }
            File::Other(n) => {
                let Model::Slides(v) = &mut n.model else {
                    return false;
                };
                // From the slide shown on, then from the first.
                let len = v.slides().len();
                let active = v.selection().active;
                let Some((slide, id, path, start)) =
                    (0..len).map(|k| (active + k) % len).find_map(|i| {
                        v.slide_text_of(i).into_iter().find_map(|(id, path, text)| {
                            words_in(&text)
                                .into_iter()
                                .find(|&(a, b)| &text[a..b] == word)
                                .map(|(start, _)| (i, id, path, start))
                        })
                    })
                else {
                    return false;
                };
                if slide != active {
                    v.set_active(slide)
                }
                let anchor = Pos::new(path.clone(), start as u32);
                let focus = Pos::new(path, (start + word.len()) as u32);
                if let Some(by) = by {
                    v.replace_text(id, anchor, focus, by)
                } else {
                    v.select_text(id, Selection { anchor, focus })
                }
            }
        }
    }
}

impl Workspace {
    pub fn spell(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let bg = cx.background_executor().clone();
        let word = std::mem::take(&mut self.review.word);
        match cmd {
            // Ignored and learned words clear from the underlines too.
            "Ignore word" => {
                _ = IGNORED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(word)
            }
            "Learn word" => learn(word, &bg),
            _ => {
                if let Some(by) = cmd
                    .strip_prefix("Correct ")
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|i| self.review.suggestions.get(i))
                {
                    tab.correct(&word, Some(by), &mut Host(w.text_system().clone()));
                }
            }
        }
        let Some(words) = tab.words() else {
            self.status = "Select a Word document or slide".into();
            return;
        };
        self.busy = true;
        self.status = "Checking spelling…".into();
        cx.spawn_in(w, async move |weak, cx| {
            let word = misspelled(words, &bg)
                .await
                .into_iter()
                .next()
                .unwrap_or_default();
            let suggestions = if word.is_empty() {
                Vec::new()
            } else {
                suggestions(word.clone(), &bg).await
            };
            let _ = weak.update_in(cx, |a, w, cx| {
                a.busy = false;
                if word.is_empty() {
                    a.status = "No spelling issues reported".into()
                } else if a
                    .tabs
                    .get_mut(a.active)
                    .is_some_and(|t| t.correct(&word, None, &mut Host(w.text_system().clone())))
                {
                    a.menu = "Spelling".into();
                    a.status.clear();
                } else {
                    a.status = format!("Could not select {word}")
                }
                a.review = Review { word, suggestions };
                a.redraw(w, cx)
            });
        })
        .detach();
    }
}

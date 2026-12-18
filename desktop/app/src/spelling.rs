use crate::{Context, File, Host, Model, Window, Workspace};
use office_engine::pos::{Pos, Selection};
use std::collections::HashSet;
#[cfg(not(windows))]
use writan_spelling::Speller;

#[derive(Default)]
pub struct Review {
    pub word: String,
    pub suggestions: Vec<String>,
    ignored: HashSet<String>,
}

fn tokens(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split(|c: char| !c.is_alphabetic() && c != '\'' && c != '’')
        .map(|s| s.trim_matches(['\'', '’']))
        .filter(|s| s.chars().count() > 1 && s.len() <= 256)
        .map(|s| (s.as_ptr() as usize - text.as_ptr() as usize, s))
}

impl File {
    fn words(&self, ignore: &HashSet<String>) -> Option<Vec<String>> {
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
        let mut seen = HashSet::new();
        Some(
            tokens(&text)
                .filter(|(_, word)| !ignore.contains(*word) && seen.insert(*word))
                .map(|(_, s)| s.to_owned())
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
                            tokens(&text)
                                .find(|(_, s)| *s == word)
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

#[cfg(target_os = "linux")]
pub fn linux_speller() -> &'static std::sync::Mutex<writan_spelling::linux::Hunspell> {
    use writan_spelling::linux::{Hunspell, SPELLER};
    SPELLER.get_or_init(|| {
        std::sync::Mutex::new(Hunspell::load(
            crate::storage::profile().map(|p| p.join("spelling-words.txt")),
        ))
    })
}

#[cfg(target_os = "linux")]
fn check(words: Vec<String>, learn: Option<String>) -> Result<Review, String> {
    let mut speller = linux_speller().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(word) = learn {
        speller.learn(&word)
    }
    let word = speller
        .misspelled(&words)
        .into_iter()
        .next()
        .unwrap_or_default();
    let suggestions = if word.is_empty() {
        vec![]
    } else {
        speller.suggest(&word)
    };
    Ok(Review {
        word,
        suggestions,
        ..Default::default()
    })
}

impl Workspace {
    pub fn spell(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if cmd == "Check spelling" {
            self.review = Review::default()
        }
        if cmd == "Ignore word" {
            self.review.ignored.insert(self.review.word.clone());
        }
        if let Some(i) = cmd
            .strip_prefix("Correct ")
            .and_then(|s| s.parse::<usize>().ok())
            && let Some(by) = self.review.suggestions.get(i)
        {
            tab.correct(
                &self.review.word,
                Some(by),
                &mut Host(w.text_system().clone()),
            );
        }
        let learn = (cmd == "Learn word").then(|| self.review.word.clone());
        let Some(words) = tab.words(&self.review.ignored) else {
            self.status = "Select a Word document or slide".into();
            return;
        };
        self.busy = true;
        self.status = "Checking spelling…".into();
        cx.spawn_in(w, async move |weak, cx| {
            #[cfg(target_os = "linux")]
            let result = cx
                .background_executor()
                .spawn(async move { check(words, learn) })
                .await;
            #[cfg(windows)]
            let result = writan_spelling::win::dispatch(move |speller| {
                if let Some(word) = learn {
                    speller.learn(&word)
                }
                let word = speller
                    .misspelled(&words)
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                let suggestions = if word.is_empty() {
                    vec![]
                } else {
                    speller.suggest(&word)
                };
                Review {
                    word,
                    suggestions,
                    ..Default::default()
                }
            })
            .await;
            #[cfg(target_os = "macos")]
            let result: Result<Review, String> = objc2::rc::autoreleasepool(|_| {
                use writan_spelling::{MAC_BATCH_WORDS, mac};
                if let Some(word) = learn {
                    mac::Mac.learn(&word)
                }
                let word = words
                    .chunks(MAC_BATCH_WORDS)
                    .find_map(|part| mac::check_chunk(part).into_iter().next())
                    .unwrap_or_default();
                let suggestions = if word.is_empty() {
                    vec![]
                } else {
                    mac::Mac.suggest(&word)
                };
                Ok(Review {
                    word,
                    suggestions,
                    ..Default::default()
                })
            });
            let _ = weak.update_in(cx, |a, w, cx| {
                a.busy = false;
                match result {
                    Err(e) => a.status = e,
                    Ok(mut review) => {
                        review.ignored = std::mem::take(&mut a.review.ignored);
                        if review.word.is_empty() {
                            a.status = "No spelling issues reported".into()
                        } else if a.tabs.get_mut(a.active).is_some_and(|t| {
                            t.correct(&review.word, None, &mut Host(w.text_system().clone()))
                        }) {
                            a.menu = "Spelling".into();
                            a.status.clear();
                        } else {
                            a.status = format!("Could not select {}", review.word)
                        }
                        a.review = review
                    }
                }
                a.redraw(w, cx)
            });
        })
        .detach();
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn byte_offsets() {
        assert_eq!(
            super::tokens("😊 'hello' élan isn’t").collect::<Vec<_>>(),
            [(6, "hello"), (13, "élan"), (19, "isn’t")]
        );
    }
}

// Misspelled words on the slide being edited, as main's engine/slides/spelling.ts:
// checked a moment after its text changes (straight away on another slide),
// placed by the engine's `text_ranges` and underlined with a wavy line.
// Right-clicking one selects it and offers corrections, Ignore and Learn.
// The word lists and the platform checkers are Word's (word_spelling.rs).
use super::*;
use crate::word_spelling::{self as ws, MenuChoice};
use office_engine::pos::{Path, Pos, Selection};
use office_slides::view::{RangeBoxes, SlidesView};
use std::time::{Duration, Instant};

/// Underlining every word of a pasted foreign-language slide is no help.
const MAX_WORDS: usize = 500;
const DELAY: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub frame: u32,
    pub path: Path,
    /// Byte offsets into the paragraph's text.
    pub start: u32,
    pub end: u32,
    pub word: String,
}

/// What is underlined: the slide, its revision when checked, and where.
pub struct Shown {
    pub slide: usize,
    pub words: Vec<Word>,
    pub boxes: Vec<RangeBoxes>,
}

/// The right-click menu on a misspelled word.
pub struct WordMenu {
    pub at: Point<Pixels>,
    pub word: Word,
    pub suggestions: Vec<String>,
    slide: usize,
}

#[derive(Default)]
pub struct Spelling {
    /// The slide and revision last scheduled.
    key: Option<(usize, u64)>,
    due: Option<Instant>,
    running: bool,
    pub shown: Option<Shown>,
    pub menu: Option<WordMenu>,
}

fn key(v: &SlidesView) -> (usize, u64) {
    let i = v.selection().active;
    (i, v.revisions().get(i).copied().unwrap_or(0))
}

/// A slide point in the frame's own axes: it turns about its centre.
fn local(b: &RangeBoxes, x: f64, y: f64) -> (f64, f64) {
    let (s, c) = (-b.rot).to_radians().sin_cos();
    let (dx, dy) = (x - b.x - b.w / 2., y - b.y - b.h / 2.);
    (dx * c - dy * s + b.w / 2., dx * s + dy * c + b.h / 2.)
}

/// A point in the frame's own axes, on the slide.
fn slide_point(b: &RangeBoxes, x: f64, y: f64) -> (f64, f64) {
    let (s, c) = b.rot.to_radians().sin_cos();
    let (dx, dy) = (x - b.w / 2., y - b.h / 2.);
    (
        b.x + b.w / 2. + dx * c - dy * s,
        b.y + b.h / 2. + dx * s + dy * c,
    )
}

impl Shown {
    /// The underlined word at a slide point.
    pub fn word_at(&self, x: f64, y: f64) -> Option<&Word> {
        self.boxes.iter().find_map(|b| {
            let (lx, ly) = local(b, x, y);
            b.rects
                .iter()
                .find(|&&(_, rx, ry, rw, rh)| {
                    lx >= rx && lx <= rx + rw && ly >= ry && ly <= ry + rh
                })
                .and_then(|r| self.words.get(r.0))
        })
    }

    /// Red wavy lines under the words, turned with their frames.
    pub fn paint(&self, p: &mut crate::paint::Painter) {
        let unit = 1. / p.scale;
        for b in &self.boxes {
            for &(_, x, y, w, h) in &b.rects {
                let bottom = y + h;
                let (top, low) = (bottom - 2.5 * unit, bottom - 0.5 * unit);
                let mut line = PathBuilder::stroke(px(1.));
                let at = |p: &crate::paint::Painter, a: f64, b2: f64| {
                    let (sx, sy) = slide_point(b, a, b2);
                    p.point(sx, sy)
                };
                line.move_to(at(p, x, low));
                let (mut pen, mut up) = (x, true);
                while pen < x + w {
                    pen = (pen + 1.5 * unit).min(x + w);
                    line.line_to(at(p, pen, if up { top } else { low }));
                    up = !up;
                }
                if let Ok(path) = line.build() {
                    p.window.paint_path(path, rgb(0xe5484d));
                }
            }
        }
    }
}

/// Each paragraph of the slide, its words to check, and the words to ask about.
fn job(v: &SlidesView) -> (Vec<(u32, Path, String)>, ws::Tokens) {
    let texts = v.slide_text();
    let paras: Vec<(Vec<u32>, String)> = texts
        .iter()
        .map(|(_, path, text)| (path.0.clone(), text.clone()))
        .collect();
    let tokens = ws::tokenize(&paras);
    (texts, tokens)
}

/// The misspelled words, given the checker's answer, at most MAX_WORDS.
fn words(
    texts: &[(u32, Path, String)],
    tokens: Vec<Vec<(u32, u32)>>,
    wrong: Vec<String>,
) -> Vec<Word> {
    let paras: Vec<(Vec<u32>, String)> = texts
        .iter()
        .map(|(_, path, text)| (path.0.clone(), text.clone()))
        .collect();
    ws::finish(&paras, tokens, wrong)
        .into_iter()
        .zip(texts)
        .flat_map(|(found, (frame, path, _))| {
            found.into_iter().map(move |(start, end, word)| Word {
                frame: *frame,
                path: path.clone(),
                start,
                end,
                word,
            })
        })
        .take(MAX_WORDS)
        .collect()
}

/// Places the words on the slide.
fn place(
    v: &mut SlidesView,
    host: &mut dyn office_engine::measure::Measurer,
    words: &[Word],
) -> Vec<RangeBoxes> {
    let ranges: Vec<(u32, Pos, Pos)> = words
        .iter()
        .map(|w| {
            (
                w.frame,
                Pos::new(w.path.clone(), w.start),
                Pos::new(w.path.clone(), w.end),
            )
        })
        .collect();
    if ranges.is_empty() {
        Vec::new()
    } else {
        v.text_ranges(host, &ranges)
    }
}

/// Whether `w` is still the same whole word where it was: typing may have changed it.
fn still_there(v: &SlidesView, w: &Word) -> bool {
    let joins = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric());
    v.slide_text().iter().any(|(frame, path, text)| {
        *frame == w.frame
            && *path == w.path
            && text.get(w.start as usize..w.end as usize) == Some(w.word.as_str())
            && !joins(text[..w.start as usize].chars().next_back())
            && !joins(text[w.end as usize..].chars().next())
    })
}

impl Workspace {
    /// After each draw of a slide tab: schedules a check of the slide shown
    /// once typing pauses, or straight away on another slide.
    pub fn slide_spelling_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let Some(n) = self.tabs.get_mut(index).and_then(File::native) else {
            return;
        };
        let Model::Slides(v) = &n.model else { return };
        let now = key(v);
        let sp = &mut n.slides.spelling;
        if sp.key == Some(now) {
            return;
        }
        let same_slide = sp.key.is_some_and(|k| k.0 == now.0);
        if !same_slide {
            sp.shown = None;
            sp.menu = None;
        }
        sp.key = Some(now);
        let first = sp.due.is_none();
        sp.due = Some(Instant::now() + if same_slide { DELAY } else { Duration::ZERO });
        if first {
            cx.spawn_in(w, async move |this, cx| {
                loop {
                    let wait = this
                        .update(cx, |a, _| {
                            let n = a.tabs.get_mut(index).and_then(File::native)?;
                            let due = n.slides.spelling.due?;
                            Some(due.saturating_duration_since(Instant::now()))
                        })
                        .ok()
                        .flatten();
                    match wait {
                        None => return,
                        Some(d) if d.is_zero() => break,
                        Some(d) => cx.background_executor().timer(d).await,
                    }
                }
                let _ = this.update_in(cx, |a, w, cx| a.check_slide_spelling(index, w, cx));
            })
            .detach();
        }
    }

    fn check_slide_spelling(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(index).and_then(File::native) else {
            return;
        };
        let Model::Slides(v) = &n.model else { return };
        let sp = &mut n.slides.spelling;
        sp.due = None;
        if sp.running {
            // A check is out; it reschedules when it lands on a stale slide.
            return;
        }
        sp.running = true;
        let checked = key(v);
        let (texts, (tokens, ask)) = job(v);
        cx.spawn_in(w, async move |this, cx| {
            #[cfg(target_os = "linux")]
            let wrong = cx
                .background_executor()
                .spawn(async move {
                    if ask.is_empty() {
                        Vec::new()
                    } else {
                        ws::misspelled_now(&ask)
                    }
                })
                .await;
            #[cfg(target_os = "macos")]
            let wrong = if ask.is_empty() {
                Vec::new()
            } else {
                ws::misspelled_now(&ask)
            };
            #[cfg(windows)]
            let wrong = if ask.is_empty() {
                Vec::new()
            } else {
                writan_spelling::win::dispatch(move |s| s.misspelled(&ask))
                    .await
                    .unwrap_or_default()
            };
            let _ = this.update_in(cx, |a, w, cx| {
                let Some(n) = a.tabs.get_mut(index).and_then(File::native) else {
                    return;
                };
                n.slides.spelling.running = false;
                let Model::Slides(v) = &mut n.model else {
                    return;
                };
                if key(v) != checked {
                    // Edited meanwhile: check the slide as it is now.
                    n.slides.spelling.key = None;
                    return a.redraw(w, cx);
                }
                let found = words(&texts, tokens, wrong);
                let boxes = place(v, &mut Host(w.text_system().clone()), &found);
                n.slides.spelling.shown = Some(Shown {
                    slide: checked.0,
                    words: found,
                    boxes,
                });
                a.redraw(w, cx)
            });
        })
        .detach()
    }

    /// Right-click at a slide point: the menu for a misspelled word there.
    /// Answers false when there is none, for the object menu instead.
    pub fn slide_word_menu(
        &mut self,
        at: (f64, f64),
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let index = self.active;
        let Some(n) = self.tabs.get_mut(index).and_then(File::native) else {
            return false;
        };
        let Model::Slides(v) = &mut n.model else {
            return false;
        };
        let slide = v.selection().active;
        let Some(word) = n
            .slides
            .spelling
            .shown
            .as_ref()
            .filter(|s| s.slide == slide)
            .and_then(|s| s.word_at(at.0, at.1))
            .cloned()
        else {
            return false;
        };
        if !still_there(v, &word) {
            return false;
        }
        // The word is selected, as other apps do. A word in a group can't be,
        // as its text isn't edited in place, and the correction finds it anyway.
        v.select_text(
            word.frame,
            Selection {
                anchor: Pos::new(word.path.clone(), word.start),
                focus: Pos::new(word.path.clone(), word.end),
            },
        );
        n.slides.context = None;
        let text = word.word.clone();
        cx.spawn_in(w, async move |this, cx| {
            #[cfg(target_os = "linux")]
            let list = cx.background_executor().spawn(ws::suggestions(text)).await;
            #[cfg(not(target_os = "linux"))]
            let list = ws::suggestions(text).await;
            let _ = this.update_in(cx, |a, w, cx| {
                if let Some(n) = a.tabs.get_mut(index).and_then(File::native) {
                    n.slides.spelling.menu = Some(WordMenu {
                        at: position,
                        word,
                        suggestions: list.into_iter().take(6).collect(),
                        slide,
                    });
                    a.redraw(w, cx)
                }
            });
        })
        .detach();
        true
    }

    pub fn slide_spell_choice(
        &mut self,
        choice: MenuChoice,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Some(menu) = n.slides.spelling.menu.take() else {
            return;
        };
        let Model::Slides(v) = &mut n.model else {
            return;
        };
        let word = menu.word;
        match choice {
            MenuChoice::Replace(by) => {
                if v.selection().active == menu.slide && still_there(v, &word) {
                    v.replace_text(
                        word.frame,
                        Pos::new(word.path.clone(), word.start),
                        Pos::new(word.path.clone(), word.end),
                        &by,
                    );
                }
            }
            MenuChoice::Ignore => {
                ws::IGNORED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(word.word);
                n.slides.spelling.key = None;
            }
            MenuChoice::Learn => {
                ws::LEARNED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(word.word.clone());
                n.slides.spelling.key = None;
                ws::learn(word.word, cx);
            }
            #[allow(unreachable_patterns)]
            _ => {}
        }
        self.focus.focus(w, cx);
        self.text_input_changed(w, cx)
    }

    /// The open menu on a misspelled word, drawn over the slide.
    pub fn slide_word_menu_view(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return None;
        };
        let menu = n.slides.spelling.menu.as_ref()?;
        let row = |label: SharedString, choice: Option<MenuChoice>, id: usize| {
            div()
                .id(("slide-word-menu", id))
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(13.))
                .when_some(choice, |d, choice| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(0xf1f1f2)))
                        .on_click(cx.listener(move |a, _, w, cx| {
                            a.slide_cmd(crate::slides::SlideCmd::Spell(choice.clone()), w, cx)
                        }))
                })
                .when(id == usize::MAX, |d| d.text_color(rgb(0x8b8b93)))
                .child(label)
        };
        let mut list = div()
            .min_w(px(180.))
            .p(px(5.))
            .flex()
            .flex_col()
            .rounded(px(9.))
            .bg(white())
            .shadow_lg()
            .border_1()
            .border_color(rgba(0x0000001a))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if menu.suggestions.is_empty() {
            list = list.child(row("No Guesses Found".into(), None, usize::MAX));
        }
        for (i, s) in menu.suggestions.iter().enumerate() {
            list = list.child(row(
                s.clone().into(),
                Some(MenuChoice::Replace(s.clone())),
                i,
            ));
        }
        let list = list
            .child(div().h(px(1.)).my(px(4.)).bg(rgba(0x00000014)))
            .child(row("Ignore Spelling".into(), Some(MenuChoice::Ignore), 100))
            .child(row("Learn Spelling".into(), Some(MenuChoice::Learn), 101));
        Some(
            deferred(
                div()
                    .absolute()
                    .size_full()
                    .top_0()
                    .left_0()
                    .id("slide-word-menu-away")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|a, _, w, cx| {
                            if let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) {
                                n.slides.spelling.menu = None
                            }
                            a.redraw(w, cx)
                        }),
                    )
                    .child(anchored().position(menu.at).snap_to_window().child(list)),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_engine::measure::FixedMeasurer;

    fn checker(words: &[String]) -> Vec<String> {
        words
            .iter()
            .filter(|w| w.starts_with("zz"))
            .cloned()
            .collect()
    }

    #[::core::prelude::v1::test]
    fn misspelled_words_are_placed_and_found_under_the_pointer() {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        let id = v.insert_text_box();
        assert!(v.begin_edit(host, id, None));
        v.insert_text("Good zzbadd words");
        v.end_edit();
        let (texts, (tokens, ask)) = job(&v);
        let found = words(&texts, tokens, checker(&ask));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].word, "zzbadd");
        let shown = Shown {
            slide: 0,
            boxes: place(&mut v, host, &found),
            words: found,
        };
        let b = &shown.boxes[0];
        let r = b.rects[0];
        let hit = shown.word_at(b.x + r.1 + r.3 / 2., b.y + r.2 + r.4 / 2.);
        assert_eq!(hit.map(|w| w.word.as_str()), Some("zzbadd"));
        assert!(shown.word_at(b.x - 50., b.y - 50.).is_none());
        // A replaced word is no longer there to replace again.
        let w = shown.words[0].clone();
        assert!(still_there(&v, &w));
        assert!(v.replace_text(
            w.frame,
            Pos::new(w.path.clone(), w.start),
            Pos::new(w.path.clone(), w.end),
            "bad"
        ));
        assert!(!still_there(&v, &w));
        assert!(v.slide_text().iter().any(|t| t.2 == "Good bad words"));
    }

    #[::core::prelude::v1::test]
    fn a_turned_frame_maps_points_both_ways() {
        let b = RangeBoxes {
            frame: "1".into(),
            x: 100.,
            y: 50.,
            w: 200.,
            h: 100.,
            rot: 90.,
            rects: vec![],
        };
        let (x, y) = slide_point(&b, 10., 20.);
        let (lx, ly) = local(&b, x, y);
        assert!((lx - 10.).abs() < 1e-9 && (ly - 20.).abs() < 1e-9);
    }
}

/// Spelling for a text field, such as the speaker notes, as main's
/// fieldSpelling.ts: gpui-component underlines the words this names and offers
/// its guesses on right-click. Answers are kept per word, at most
/// `FIELD_WORDS` of them, so typing asks only about new words.
#[derive(Default)]
pub struct FieldSpelling {
    known: std::cell::RefCell<std::collections::HashMap<String, bool>>,
}

const FIELD_WORDS: usize = 5_000;
/// How long a field waits for the platform's checker before underlining nothing.
const FIELD_WAIT: Duration = Duration::from_millis(250);

fn wait<R>(cx: &App, f: impl std::future::Future<Output = R>) -> Option<R> {
    cx.foreground_executor()
        .block_with_timeout(FIELD_WAIT, f)
        .ok()
}

impl gpui_component::input::SpellChecker for FieldSpelling {
    fn misspelled_words(&self, text: &str, cx: &App) -> Vec<std::ops::Range<usize>> {
        let found = ws::words_in(text);
        let mut known = self.known.borrow_mut();
        let mut ask: Vec<String> = found
            .iter()
            .map(|&(a, b)| text[a..b].to_owned())
            .filter(|w| !known.contains_key(w))
            .collect();
        ask.sort();
        ask.dedup();
        if !ask.is_empty() {
            #[cfg(not(windows))]
            let wrong = {
                let _ = cx;
                ws::misspelled_now(&ask)
            };
            #[cfg(windows)]
            let wrong = {
                let words = ask.clone();
                wait(
                    cx,
                    writan_spelling::win::dispatch(move |s| s.misspelled(&words)),
                )
                .and_then(Result::ok)
                .unwrap_or_default()
            };
            if known.len() + ask.len() > FIELD_WORDS {
                known.clear();
            }
            for w in ask {
                let bad = wrong.contains(&w);
                known.insert(w, bad);
            }
        }
        let ignored = ws::IGNORED.lock().unwrap_or_else(|e| e.into_inner());
        let learned = ws::LEARNED.lock().unwrap_or_else(|e| e.into_inner());
        found
            .into_iter()
            .filter(|&(a, b)| {
                let w = &text[a..b];
                known.get(w) == Some(&true) && !ignored.contains(w) && !learned.contains(w)
            })
            .map(|(a, b)| a..b)
            .collect()
    }

    fn guesses(&self, word: &str, cx: &App) -> Vec<SharedString> {
        wait(cx, ws::suggestions(word.to_owned()))
            .unwrap_or_default()
            .into_iter()
            .take(6)
            .map(SharedString::from)
            .collect()
    }

    fn learn(&self, word: &str, cx: &mut App) {
        ws::LEARNED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(word.to_owned());
        self.known.borrow_mut().insert(word.to_owned(), false);
        let word = word.to_owned();
        #[cfg(not(windows))]
        {
            use writan_spelling::Speller;
            let _ = cx;
            #[cfg(target_os = "linux")]
            crate::spelling::linux_speller()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .learn(&word);
            #[cfg(target_os = "macos")]
            writan_spelling::mac::Mac.learn(&word);
        }
        #[cfg(windows)]
        cx.background_executor()
            .spawn(async move {
                let _ = writan_spelling::win::dispatch(move |s| s.learn(&word)).await;
            })
            .detach();
    }
}

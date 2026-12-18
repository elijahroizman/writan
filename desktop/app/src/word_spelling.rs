// Misspelled words in a Word document, underlined with the engine's marks
// (set `spelling`) a moment after typing stops, as src/engine/word/spelling.ts
// does on main. Edits check only the top-level blocks the engine reports as
// changed. The word being typed waits until the caret leaves it.
use crate::theme::c as tc;
use crate::{Context, File, TabId, Window, Workspace, document::Tab};
use gpui::{prelude::*, *};
use office_engine::pos::{Path, Pos, Selection};
use office_word::view::SpellDelta;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const SET: &str = "spelling";
/// Underlining every word of a pasted foreign-language page is no help.
const MAX_MARKS: usize = 2000;
const DELAY: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub path: Vec<u32>,
    pub start: u32,
    pub end: u32,
    pub word: String,
}

impl Mark {
    fn range(&self) -> (Pos, Pos) {
        let path = Path(self.path.clone());
        (Pos::new(path.clone(), self.start), Pos::new(path, self.end))
    }
}

#[derive(Default)]
pub struct Spelling {
    marks: HashMap<String, Mark>,
    next: u64,
    /// A misspelled word left alone because the caret is at its end.
    waiting: Option<Mark>,
    /// When the next check may run, while one is scheduled.
    due: Option<Instant>,
    seen: Option<u64>,
    running: bool,
    /// The next check covers the whole document, after a word was learned or ignored.
    full: bool,
}

/// Paragraphs to check from top-level blocks that replaced `first..old_end`.
pub struct Job {
    revision: u64,
    first: u32,
    old_end: u32,
    delta: i64,
    full: bool,
    paras: Vec<(Vec<u32>, String)>,
}

/// Each paragraph's misspelled words, as byte offsets into its text.
pub type Found = Vec<Vec<(u32, u32, String)>>;

/// The right-click menu on a misspelled word.
pub struct WordMenu {
    pub x: f64,
    pub y: f64,
    revision: u64,
    /// The misspelled word, when the menu is for one.
    mark: Option<Mark>,
    pub suggestions: Vec<String>,
    /// The paragraph's Word id, for its History, when the file has versions.
    pub history: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuChoice {
    Replace(String),
    Ignore,
    Learn,
    /// The history of the paragraph with this Word id.
    History(String),
}

/// Words to leave alone until Writan quits.
pub(crate) static IGNORED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
/// Words learned this session, so a check that started before the system
/// learned one can't underline it again. The system checker is asked every
/// time: on Windows it takes 17 ms for 1,774 words off the UI thread.
pub(crate) static LEARNED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn joins(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05C7 | 0x0610..=0x061A
        | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

fn letter(c: char) -> bool {
    c.is_alphabetic() || is_mark(c)
}

/// The words in `text` worth checking, as byte ranges: not numbers or words
/// with digits, not all-capital abbreviations, not single letters, and not
/// parts of web or email addresses or file names.
pub fn words_in(text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let at = |i: usize| chars.get(i).map(|c| c.1);
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i].1;
        if !(letter(c) || c.is_numeric()) {
            i += 1;
            continue;
        }
        let start = i;
        while at(i).is_some_and(|c| letter(c) || c.is_numeric()) {
            i += 1
        }
        // Apostrophes join letters, as in isn't and rock'n'roll.
        while matches!(at(i), Some('\'' | '’')) && at(i + 1).is_some_and(letter) {
            i += 1;
            while at(i).is_some_and(letter) {
                i += 1
            }
        }
        let (a, b) = (chars[start].0, chars.get(i).map_or(text.len(), |c| c.0));
        let word = &text[a..b];
        let before = start.checked_sub(1).and_then(at);
        let after = at(i);
        let address = |c: Option<char>, beyond: Option<char>| {
            matches!(c, Some('@' | '/' | '\\' | '_'))
                || (matches!(c, Some('.' | ':')) && joins(beyond))
        };
        let skip = i - start < 2
            || word.chars().any(char::is_numeric)
            || (word.to_uppercase() == word && word.to_lowercase() != word)
            || matches!(before, Some('#'))
            || address(before, start.checked_sub(2).and_then(at))
            || address(after, at(i + 1));
        if !skip {
            out.push((a, b));
        }
    }
    out
}

/// Each paragraph's word ranges and the distinct words to ask about.
pub(crate) type Tokens = (Vec<Vec<(u32, u32)>>, Vec<String>);

pub(crate) fn tokenize(paras: &[(Vec<u32>, String)]) -> Tokens {
    let ignored = IGNORED.lock().unwrap_or_else(|e| e.into_inner());
    let learned = LEARNED.lock().unwrap_or_else(|e| e.into_inner());
    let mut ask = HashSet::new();
    let words = paras
        .iter()
        .map(|(_, text)| {
            let found = words_in(text);
            for &(a, b) in &found {
                let w = &text[a..b];
                if !ignored.contains(w) && !learned.contains(w) && !ask.contains(w) {
                    ask.insert(w.to_owned());
                }
            }
            found
                .into_iter()
                .map(|(a, b)| (a as u32, b as u32))
                .collect()
        })
        .collect();
    (words, ask.into_iter().collect())
}

/// Lists each paragraph's misspelled words, given the checker's answer.
pub(crate) fn finish(
    paras: &[(Vec<u32>, String)],
    words: Vec<Vec<(u32, u32)>>,
    wrong: Vec<String>,
) -> Found {
    let mut bad: HashSet<String> = wrong.into_iter().collect();
    for w in LEARNED.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        bad.remove(w);
    }
    paras
        .iter()
        .zip(words)
        .map(|((_, text), words)| {
            words
                .into_iter()
                .filter(|&(a, b)| bad.contains(&text[a as usize..b as usize]))
                .map(|(a, b)| (a, b, text[a as usize..b as usize].to_owned()))
                .collect()
        })
        .collect()
}

/// Checks a job's paragraphs with a checker that names the misspelled words.
/// Windows asks its spell checker on its own thread instead.
#[cfg(any(not(windows), test))]
pub fn check_with(job: &Job, checker: impl FnOnce(&[String]) -> Vec<String>) -> Found {
    let (words, ask) = tokenize(&job.paras);
    let wrong = if ask.is_empty() {
        Vec::new()
    } else {
        checker(&ask)
    };
    finish(&job.paras, words, wrong)
}

impl Tab {
    /// The paragraphs changed since the last check, if any.
    pub fn spelling_job(&mut self) -> Option<Job> {
        let forced = std::mem::take(&mut self.spelling.full);
        let (first, end, old_end, delta, full) = match self.doc.spell_delta() {
            SpellDelta::Clean { .. } if !forced => return None,
            SpellDelta::Blocks {
                first,
                end,
                old_end,
                delta,
                ..
            } if !forced => (first, end, old_end, delta, false),
            SpellDelta::Clean { block_count }
            | SpellDelta::Full { block_count }
            | SpellDelta::Blocks { block_count, .. } => (0, block_count, 0, 0, true),
        };
        Some(Job {
            revision: self.doc.revision(),
            first,
            old_end,
            delta,
            full,
            paras: self.doc.paragraphs_in_blocks(first, end),
        })
    }

    /// A collapsed caret in the body: its paragraph and offset.
    fn caret(&self) -> Option<(Vec<u32>, u32)> {
        let sel = self.doc.selection();
        let s = self.doc.state();
        (sel.is_collapsed() && s.header_footer.is_none() && s.note.is_none())
            .then(|| (sel.focus.path.0.clone(), sel.focus.offset))
    }

    fn add_mark(&mut self, m: Mark, added: &mut Vec<(String, Pos, Pos)>) -> bool {
        let sp = &mut self.spelling;
        if sp.marks.len() >= MAX_MARKS {
            return false;
        }
        sp.next += 1;
        let id = sp.next.to_string();
        let (a, b) = m.range();
        added.push((id.clone(), a, b));
        sp.marks.insert(id, m);
        true
    }

    /// Applies a finished check. Answers false when the document changed meanwhile.
    pub fn apply_spelling(&mut self, job: Job, found: Found) -> bool {
        if self.doc.revision() != job.revision {
            self.spelling.full |= job.full;
            return false;
        }
        let caret = self.caret();
        let sp = &mut self.spelling;
        let in_range = |b: u32| b >= job.first && b < job.old_end;
        if job.full {
            sp.marks.clear();
            sp.waiting = None;
        } else {
            sp.marks.retain(|_, m| !in_range(m.path[0]));
            if job.delta != 0 {
                for m in sp.marks.values_mut().chain(sp.waiting.as_mut()) {
                    if m.path[0] >= job.old_end {
                        m.path[0] = (m.path[0] as i64 + job.delta) as u32
                    }
                }
            }
            if sp.waiting.as_ref().is_some_and(|w| in_range(w.path[0])) {
                sp.waiting = None
            }
        }
        let mut added = Vec::new();
        self.release_waiting(caret.as_ref(), &mut added);
        for ((path, _), words) in job.paras.iter().zip(found) {
            for (start, end, word) in words {
                let mark = Mark {
                    path: path.clone(),
                    start,
                    end,
                    word,
                };
                if caret.as_ref() == Some(&(path.clone(), end)) {
                    self.spelling.waiting = Some(mark);
                } else if !self.add_mark(mark, &mut added) {
                    break;
                }
            }
        }
        if job.full {
            let all = self
                .spelling
                .marks
                .iter()
                .map(|(id, m)| {
                    let (a, b) = m.range();
                    (id.clone(), a, b)
                })
                .collect();
            self.doc.set_marks(SET, all)
        } else {
            self.doc
                .patch_marks(SET, job.first, job.old_end, job.delta, &[], added)
        }
        self.doc.ack_spell_dirty();
        true
    }

    /// Underlines the word being typed once the caret has left it.
    fn release_waiting(
        &mut self,
        caret: Option<&(Vec<u32>, u32)>,
        added: &mut Vec<(String, Pos, Pos)>,
    ) {
        let Some(w) = &self.spelling.waiting else {
            return;
        };
        if caret.is_some_and(|(path, at)| *path == w.path && (w.start..=w.end).contains(at)) {
            return;
        }
        let w = self.spelling.waiting.take().expect("waiting word");
        self.add_mark(w, added);
    }

    /// Answers true when the waiting word was underlined because the caret moved.
    pub fn caret_left_waiting_word(&mut self) -> bool {
        if self.spelling.waiting.is_none()
            || !matches!(self.doc.spell_delta(), SpellDelta::Clean { .. })
        {
            return false;
        }
        let caret = self.caret();
        let mut added = Vec::new();
        self.release_waiting(caret.as_ref(), &mut added);
        if added.is_empty() {
            return false;
        }
        self.doc.patch_marks(SET, 0, 0, 0, &[], added);
        true
    }

    /// The misspelled word under a point in window pixels.
    pub fn spelling_at(
        &mut self,
        host: &mut dyn office_engine::measure::Measurer,
        x: f64,
        y: f64,
        width: f64,
    ) -> Option<Mark> {
        let (page, px, py) = self.page_point(x, y, width)?;
        let overlay = self.doc.overlay(host);
        overlay
            .marks
            .iter()
            .find(|(p, mx, my, mw, mh, set, _)| {
                *p == page && set == SET && px >= *mx && px <= mx + mw && py >= *my && py <= my + mh
            })
            .and_then(|m| self.spelling.marks.get(&m.6).cloned())
    }

    /// Opens the menu for a misspelled word, selecting it as other apps do.
    pub fn open_word_menu(
        &mut self,
        mark: Option<Mark>,
        x: f64,
        y: f64,
        suggestions: Vec<String>,
        history: Option<String>,
    ) {
        if let Some(mark) = &mark {
            let (anchor, focus) = mark.range();
            self.doc.set_selection(Selection { anchor, focus });
        }
        self.menu = Some(WordMenu {
            x,
            y,
            revision: self.doc.revision(),
            mark,
            suggestions: suggestions.into_iter().take(6).collect(),
            history,
        });
    }

    /// Carries out a menu choice. Answers the word to learn, if any.
    pub fn choose(&mut self, choice: MenuChoice) -> Option<String> {
        let menu = self.menu.take()?;
        let mark = menu.mark?;
        match choice {
            MenuChoice::History(_) => None,
            MenuChoice::Replace(word) => {
                if self.doc.revision() == menu.revision {
                    let (anchor, focus) = mark.range();
                    self.doc.set_selection(Selection { anchor, focus });
                    self.doc.insert_text(&word);
                }
                None
            }
            MenuChoice::Ignore => {
                IGNORED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(mark.word);
                self.spelling.full = true;
                None
            }
            MenuChoice::Learn => {
                LEARNED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(mark.word.clone());
                self.spelling.full = true;
                Some(mark.word)
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn misspelled_now(words: &[String]) -> Vec<String> {
    use writan_spelling::Speller;
    crate::spelling::linux_speller()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .misspelled(words)
}

#[cfg(target_os = "macos")]
pub(crate) fn misspelled_now(words: &[String]) -> Vec<String> {
    use writan_spelling::{MAC_BATCH_WORDS, mac};
    objc2::rc::autoreleasepool(|_| {
        words
            .chunks(MAC_BATCH_WORDS)
            .flat_map(mac::check_chunk)
            .collect()
    })
}

pub(crate) async fn suggestions(word: String) -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        use writan_spelling::Speller;
        crate::spelling::linux_speller()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .suggest(&word)
    }
    #[cfg(target_os = "macos")]
    {
        use writan_spelling::Speller;
        objc2::rc::autoreleasepool(|_| writan_spelling::mac::Mac.suggest(&word))
    }
    #[cfg(windows)]
    {
        writan_spelling::win::dispatch(move |s| s.suggest(&word))
            .await
            .unwrap_or_default()
    }
}

pub(crate) fn learn(word: String, cx: &mut Context<Workspace>) {
    #[cfg(target_os = "linux")]
    {
        use writan_spelling::Speller;
        let _ = cx;
        crate::spelling::linux_speller()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .learn(&word)
    }
    #[cfg(target_os = "macos")]
    {
        use writan_spelling::Speller;
        let _ = cx;
        writan_spelling::mac::Mac.learn(&word)
    }
    #[cfg(windows)]
    cx.spawn(async move |_, _| {
        let _ = writan_spelling::win::dispatch(move |s| s.learn(&word)).await;
    })
    .detach();
}

impl Workspace {
    /// After each paint of a Word tab: schedules a check once typing pauses.
    pub fn spelling_tick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let Some(tab) = self.tabs.get_mut(index).and_then(File::word_mut) else {
            return;
        };
        if tab.caret_left_waiting_word() {
            cx.notify();
        }
        let revision = tab.doc.revision();
        let sp = &mut tab.spelling;
        if sp.running || (sp.seen == Some(revision) && !sp.full) {
            return;
        }
        sp.seen = Some(revision);
        let first = sp.due.is_none();
        sp.due = Some(Instant::now() + DELAY);
        if first {
            let id = tab.id;
            self.wait_for_spelling(id, w, cx)
        }
    }

    /// Tabs move and close while a check waits or runs, so it follows the tab's id.
    fn wait_for_spelling(&mut self, id: TabId, w: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |this, cx| {
            loop {
                let wait = this
                    .update(cx, |a, _| {
                        let tab = a.tab_mut(id).and_then(File::word_mut)?;
                        let due = tab.spelling.due?;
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
            let _ = this.update_in(cx, |a, w, cx| a.check_spelling_now(id, w, cx));
        })
        .detach()
    }

    fn check_spelling_now(&mut self, id: TabId, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab_mut(id).and_then(File::word_mut) else {
            return;
        };
        tab.spelling.due = None;
        let Some(job) = tab.spelling_job() else {
            return;
        };
        tab.spelling.running = true;
        cx.spawn_in(w, async move |this, cx| {
            #[cfg(target_os = "linux")]
            let (job, found) = cx
                .background_executor()
                .spawn(async move {
                    let found = check_with(&job, misspelled_now);
                    (job, found)
                })
                .await;
            #[cfg(target_os = "macos")]
            let found = check_with(&job, misspelled_now);
            #[cfg(windows)]
            let found = {
                let (words, ask) = tokenize(&job.paras);
                let wrong = if ask.is_empty() {
                    Vec::new()
                } else {
                    writan_spelling::win::dispatch(move |s| s.misspelled(&ask))
                        .await
                        .unwrap_or_default()
                };
                finish(&job.paras, words, wrong)
            };
            let _ = this.update_in(cx, |a, w, cx| {
                let Some(tab) = a.tab_mut(id).and_then(File::word_mut) else {
                    return;
                };
                tab.spelling.running = false;
                tab.spelling.seen = None;
                tab.apply_spelling(job, found);
                a.redraw(w, cx);
            });
        })
        .detach()
    }

    /// Right-click on the pages: corrections for a misspelled word.
    pub fn word_context(&mut self, x: f64, y: f64, w: &mut Window, cx: &mut Context<Self>) {
        let width = f32::from(self.bounds.size.width).into();
        let index = self.active;
        let keeps_versions = self.prefs.history;
        let Some(tab) = self.tabs.get_mut(index).and_then(File::word_mut) else {
            return;
        };
        tab.menu = None;
        tab.history.tip = None;
        let mut host = crate::Host(w.text_system().clone());
        // The paragraph's History, as main offers it while the file keeps versions.
        let history = (keeps_versions && tab.path.is_some())
            .then(|| tab.paragraph_at(&mut host, x, y, width))
            .flatten();
        let Some(mark) = tab.spelling_at(&mut host, x, y, width) else {
            if history.is_some() {
                tab.open_word_menu(None, x, y, vec![], history);
            }
            return cx.notify();
        };
        let revision = tab.doc.revision();
        let id = tab.id;
        cx.spawn_in(w, async move |this, cx| {
            let word = mark.word.clone();
            #[cfg(target_os = "linux")]
            let list = cx.background_executor().spawn(suggestions(word)).await;
            #[cfg(not(target_os = "linux"))]
            let list = suggestions(word).await;
            let _ = this.update_in(cx, |a, w, cx| {
                if let Some(tab) = a.tab_mut(id).and_then(File::word_mut)
                    && tab.doc.revision() == revision
                {
                    tab.open_word_menu(Some(mark), x, y, list, history);
                    a.redraw(w, cx)
                }
            });
        })
        .detach()
    }

    pub fn word_menu_choice(&mut self, choice: MenuChoice, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        if let MenuChoice::History(id) = choice {
            tab.menu = None;
            return self.open_paragraph_history(id, w, cx);
        }
        tab.stamp();
        if let Some(word) = tab.choose(choice) {
            learn(word, cx)
        }
        tab.spelling.seen = None;
        self.focus.focus(w, cx);
        self.text_input_changed(w, cx)
    }

    /// The open right-click menu, drawn over the pages.
    pub fn word_menu(&self, tab: &Tab, cx: &Context<Self>) -> Option<AnyElement> {
        let menu = tab.menu.as_ref()?;
        let row = |label: SharedString, choice: Option<MenuChoice>, id: usize| {
            div()
                .id(("word-menu", id))
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(13.))
                .when_some(choice, |d, choice| {
                    d.cursor_pointer().hover(|s| s.bg(tc().field)).on_click(
                        cx.listener(move |a, _, w, cx| a.word_menu_choice(choice.clone(), w, cx)),
                    )
                })
                .when(id == usize::MAX, |d| d.text_color(tc().fg_faint))
                .child(label)
        };
        let mut list = div()
            .absolute()
            .left(px(menu.x as f32))
            .top(px(menu.y as f32))
            .min_w(px(180.))
            .p(px(5.))
            .flex()
            .flex_col()
            .rounded(px(9.))
            .bg(tc().raised)
            .shadow_lg()
            .border_1()
            .border_color(tc().line)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if menu.mark.is_some() {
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
            list = list
                .child(div().h(px(1.)).my(px(4.)).bg(tc().selected))
                .child(row("Ignore Spelling".into(), Some(MenuChoice::Ignore), 100))
                .child(row("Learn Spelling".into(), Some(MenuChoice::Learn), 101));
        }
        if let Some(id) = &menu.history {
            if menu.mark.is_some() {
                list = list.child(div().h(px(1.)).my(px(4.)).bg(tc().selected));
            }
            list = list.child(row(
                "History".into(),
                Some(MenuChoice::History(id.clone())),
                102,
            ));
        }
        Some(list.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{MenuChoice, Path, Pos, SET, Selection, Tab, check_with, words_in};
    use office_word::view::WordView;

    fn words(text: &str) -> Vec<&str> {
        words_in(text)
            .into_iter()
            .map(|(a, b)| &text[a..b])
            .collect()
    }

    #[test]
    fn words_skip_numbers_abbreviations_and_addresses() {
        assert_eq!(
            words("Teh isn’t rock'n'roll NASA a b2 x86 42 mail@exmple.com exmple.com/path #tagg"),
            ["Teh", "isn’t", "rock'n'roll"]
        );
        assert_eq!(words("café naïve שלום"), ["café", "naïve", "שלום"]);
        assert_eq!(words("end. Next"), ["end", "Next"]);
    }

    fn tab(paras: &[&str]) -> Tab {
        let mut t = Tab::blank();
        let mut doc = WordView::blank();
        for (i, p) in paras.iter().enumerate() {
            if i > 0 {
                doc.enter()
            }
            doc.insert_text(p);
        }
        t.doc = doc;
        t
    }

    fn checker(words: &[String]) -> Vec<String> {
        words
            .iter()
            .filter(|w| w.starts_with("zz"))
            .cloned()
            .collect()
    }

    fn marked(t: &Tab) -> Vec<String> {
        let mut out: Vec<String> = t.spelling.marks.values().map(|m| m.word.clone()).collect();
        out.sort();
        out
    }

    #[test]
    fn marks_follow_edits_and_wait_for_the_word_being_typed() {
        let mut t = tab(&["one zzbad two", "zzworse", "fine"]);
        // The caret ends the last paragraph, so nothing waits yet.
        let job = t.spelling_job().expect("first check");
        let found = check_with(&job, checker);
        assert!(t.apply_spelling(job, found));
        assert_eq!(marked(&t), ["zzbad", "zzworse"]);
        assert!(t.spelling_job().is_none());
        // Typing a misspelled word at the caret waits until the caret leaves it.
        t.doc.insert_text(" zztyping");
        let job = t.spelling_job().expect("edited block");
        let found = check_with(&job, checker);
        assert!(t.apply_spelling(job, found));
        assert_eq!(marked(&t), ["zzbad", "zzworse"]);
        t.doc.insert_text(" ");
        assert!(!t.caret_left_waiting_word(), "an edit is pending");
        let job = t.spelling_job().unwrap();
        let found = check_with(&job, checker);
        t.apply_spelling(job, found);
        assert_eq!(marked(&t), ["zzbad", "zztyping", "zzworse"]);
        // A new paragraph above shifts the marks below it.
        t.doc
            .set_selection(Selection::caret(Pos::new(Path::top(0), 0)));
        t.doc.enter();
        let job = t.spelling_job().unwrap();
        let found = check_with(&job, checker);
        t.apply_spelling(job, found);
        let mut paths: Vec<u32> = t.spelling.marks.values().map(|m| m.path[0]).collect();
        paths.sort();
        assert_eq!(paths, [1, 2, 3]);
        let shown = t
            .doc
            .overlay(&mut office_engine::measure::FixedMeasurer::default());
        assert_eq!(shown.marks.iter().filter(|m| m.5 == SET).count(), 3);
    }

    #[test]
    fn the_word_under_the_pointer_is_found() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut t = tab(&["zzbad words"]);
        t.doc.layout(&mut host);
        let job = t.spelling_job().unwrap();
        let found = check_with(&job, checker);
        t.apply_spelling(job, found);
        let ov = t.doc.overlay(&mut host);
        let &(page, x, y, w, h, _, _) = ov.marks.iter().find(|m| m.5 == SET).expect("mark");
        let (ox, oy) = t.page_origin(page, 1200.).unwrap();
        let hit = t.spelling_at(&mut host, ox + x + w / 2., oy + y + h / 2., 1200.);
        assert_eq!(hit.map(|m| m.word), Some("zzbad".into()));
        assert!(
            t.spelling_at(&mut host, ox + x + w + 30., oy + y + h / 2., 1200.)
                .is_none()
        );
    }

    #[test]
    fn a_learned_word_stays_clear_when_the_checker_still_flags_it() {
        let mut t = tab(&["zzlearned here"]);
        let job = t.spelling_job().unwrap();
        let found = check_with(&job, checker);
        t.apply_spelling(job, found);
        let mark = t.spelling.marks.values().next().unwrap().clone();
        t.open_word_menu(Some(mark), 0., 0., vec![], None);
        assert_eq!(t.choose(MenuChoice::Learn), Some("zzlearned".into()));
        let job = t.spelling_job().expect("full recheck");
        let found = check_with(&job, checker);
        t.apply_spelling(job, found);
        assert!(marked(&t).is_empty());
    }

    #[test]
    fn a_stale_check_is_dropped_and_retried() {
        let mut t = tab(&["zzbad"]);
        let job = t.spelling_job().unwrap();
        let found = check_with(&job, checker);
        t.doc.insert_text("x");
        assert!(!t.apply_spelling(job, found));
        assert!(t.spelling_job().is_some());
    }

    #[test]
    fn menu_replaces_the_word_or_ignores_it() {
        let mut t = tab(&["say zzhelo now"]);
        let job = t.spelling_job().unwrap();
        let found = check_with(&job, checker);
        t.apply_spelling(job, found);
        let mark = t.spelling.marks.values().next().unwrap().clone();
        t.open_word_menu(Some(mark.clone()), 10., 10., vec!["hello".into()], None);
        assert_eq!(t.choose(MenuChoice::Replace("hello".into())), None);
        assert_eq!(
            office_core::model::blocks_text(t.doc.body()),
            "say hello now"
        );
        // Ignoring a word rechecks the whole document without it.
        let mut t = tab(&["zzkeep zzkeep"]);
        let job = t.spelling_job().unwrap();
        let found = check_with(&job, checker);
        t.apply_spelling(job, found);
        let mark = t.spelling.marks.values().next().unwrap().clone();
        t.open_word_menu(Some(mark), 0., 0., vec![], None);
        t.choose(MenuChoice::Ignore);
        let job = t.spelling_job().expect("full recheck");
        let found = check_with(&job, checker);
        t.apply_spelling(job, found);
        assert!(marked(&t).is_empty());
    }
}

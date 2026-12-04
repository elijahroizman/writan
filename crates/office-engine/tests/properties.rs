//! Property tests for the engine: case-insensitive replacing over any text, undo history,
//! paragraph layout (bidi, line breaking, hit testing, the caret), the shape preset table, and
//! editing a paragraph by offsets.

use office_core::drawing::{Rgb, Rgba};
use office_core::model::{Image, Inline, Paragraph, Run, RunProps};
use office_core::units::{Emu, FontSize};
use office_engine::history::{History, Step};
use office_engine::measure::{FixedMeasurer, Measure};
use office_engine::para::{self, Align, Ctx, FragKind, Item, ItemKind, LineEnd, ParaLayout, ParaSpec, StyleId, Styles};
use office_engine::style::TextStyle;
use office_engine::text;
use proptest::prelude::*;

// ---- text::replace_ci ----

/// Characters whose case changes are awkward: lengths that change, letters that lowercase to
/// two, Kelvin, sharp s, and scripts without case.
const TRICKY: &[char] = &[
    'ẞ', 'ß', 'İ', 'ı', 'i', 'I', 'K', 'k', 'K', 'Σ', 'σ', 'ς', 'ǅ', 'ﬃ', 'Å', 'å', 'a', 'A', 'b', 'B', ' ', 'ש', 'ל', 'ו', 'م', 'ر', 'ح',
    '中', '文', '字', '😀', '👍', '\u{301}', '\u{307}',
];

fn tricky_string(max: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(prop_oneof![4 => prop::sample::select(TRICKY), 1 => any::<char>()], 0..max)
        .prop_map(|cs| cs.into_iter().collect())
}

fn lower(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).map(|lc| if lc == 'ς' { 'σ' } else { lc }).collect()
}

/// Character by character: at each character of `text` (left to right, after the last match),
/// whether the lowercase of some whole characters starting there is the query's lowercase.
fn replace_reference(text: &str, query: &str, by: &str) -> (String, bool) {
    if query.is_empty() {
        return (text.to_string(), false);
    }
    let q = lower(query);
    let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
    let mut out = String::new();
    let mut copied = 0;
    let mut any = false;
    let mut k = 0;
    while k < starts.len() - 1 {
        let a = starts[k];
        let hit = starts[k + 1..].iter().position(|&b| lower(&text[a..b]) == q);
        match hit {
            Some(n) => {
                let b = starts[k + 1 + n];
                out.push_str(&text[copied..a]);
                out.push_str(by);
                copied = b;
                any = true;
                k += 1 + n;
            }
            None => k += 1,
        }
    }
    out.push_str(&text[copied..]);
    (out, any)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn replace_ci_matches_the_reference(text in tricky_string(24), query in tricky_string(4), by in tricky_string(3)) {
        let expected = replace_reference(&text, &query, &by);
        prop_assert_eq!(text::contains_ci(&text, &query), expected.1);
        prop_assert_eq!(text::replace_ci(&text, &query, &by), expected);
    }

    #[test]
    fn replace_ci_finds_a_query_taken_from_the_text(text in tricky_string(24), a in any::<prop::sample::Index>(), n in 1usize..4) {
        let chars: Vec<char> = text.chars().collect();
        prop_assume!(!chars.is_empty());
        let start = a.index(chars.len());
        let query: String = chars[start..(start + n).min(chars.len())].iter().collect();
        let (out, any) = text::replace_ci(&text, &query.to_uppercase(), "\u{0}");
        prop_assert_eq!((out.clone(), any), replace_reference(&text, &query.to_uppercase(), "\u{0}"));
        // The original casing of the query is always found when its lowercase is.
        let (_, found) = text::replace_ci(&text, &query, "");
        prop_assert!(found);
    }
}

#[test]
fn replace_ci_on_letters_that_change_length() {
    for (text, query) in [("ẞİ", "ß"), ("ẞİ", "i"), ("İİİ", "i̇"), ("Kelvin K", "k"), ("ﬃ", "ffi"), ("ΣΑΣ", "σ")] {
        assert_eq!(text::replace_ci(text, query, "_"), replace_reference(text, query, "_"), "{text:?} / {query:?}");
    }
}

// ---- history ----

#[derive(Clone, Debug, PartialEq)]
struct Add(u32);
impl Step for Add {}

#[derive(Clone, Debug)]
enum Op {
    Record(bool),
    Burst(usize),
    Undo,
    UndoAll,
    Redo,
    Seal,
    Begin,
    End,
    Save,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        8 => any::<bool>().prop_map(Op::Record),
        1 => (1usize..700).prop_map(Op::Burst),
        4 => Just(Op::Undo),
        1 => Just(Op::UndoAll),
        3 => Just(Op::Redo),
        2 => Just(Op::Seal),
        2 => Just(Op::Begin),
        2 => Just(Op::End),
        1 => Just(Op::Save),
    ]
}

/// The history and a model document it undoes and redoes: the values recorded, in order.
struct Model {
    h: History<Add, usize>,
    doc: Vec<u32>,
    next: u32,
    depth: usize,
    saved: (u64, Vec<u32>),
}

impl Model {
    fn new() -> Model {
        Model { h: History::new(), doc: Vec::new(), next: 0, depth: 0, saved: (0, Vec::new()) }
    }

    fn record(&mut self, typing: bool) {
        self.next += 1;
        let before = self.doc.len();
        self.doc.push(self.next);
        self.h.record(vec![Add(self.next)], before, self.doc.len(), typing.then_some("typing"));
    }

    fn undo(&mut self) -> bool {
        self.depth = 0;
        let Some(e) = self.h.undo() else { return false };
        for s in e.steps.iter().rev() {
            assert_eq!(self.doc.pop(), Some(s.0), "undo takes off what was recorded last");
        }
        assert_eq!(self.doc.len(), e.before, "undo restores the selection from before");
        true
    }

    fn redo(&mut self) {
        if let Some(e) = self.h.redo() {
            assert_eq!(self.doc.len(), e.before);
            self.doc.extend(e.steps.iter().map(|s| s.0));
            assert_eq!(self.doc.len(), e.after);
        }
    }

    fn apply(&mut self, op: &Op) {
        match *op {
            Op::Record(typing) => self.record(typing),
            Op::Burst(n) => (0..n).for_each(|_| self.record(false)),
            Op::Undo => {
                self.undo();
            }
            Op::UndoAll => while self.undo() {},
            Op::Redo => self.redo(),
            Op::Seal => self.h.seal(),
            Op::Begin => {
                self.depth += 1;
                self.h.begin_group(self.doc.len());
            }
            Op::End => {
                self.depth = self.depth.saturating_sub(1);
                self.h.end_group();
            }
            Op::Save => {
                if self.depth == 0 {
                    self.saved = (self.h.version(), self.doc.clone());
                }
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Between commands, a document showing the saved version is the saved document: undoing
    /// back past what the history keeps never looks saved when it isn't.
    #[test]
    fn history_never_looks_saved_when_it_isnt(ops in prop::collection::vec(op(), 1..60)) {
        let mut m = Model::new();
        for op in &ops {
            m.apply(op);
            if m.depth == 0 && m.h.version() == m.saved.0 {
                prop_assert_eq!(&m.doc, &m.saved.1, "clean after {:?}", op);
            }
        }
    }

    #[test]
    fn undo_and_redo_are_inverse(ops in prop::collection::vec(op(), 1..40)) {
        let mut m = Model::new();
        for op in &ops {
            m.apply(op);
        }
        m.h.end_group();
        m.depth = 0;
        let doc = m.doc.clone();
        let mut undone = 0;
        while m.undo() {
            undone += 1;
        }
        for _ in 0..undone {
            m.redo();
        }
        prop_assert_eq!(m.doc, doc);
    }

    /// However groups nest, everything recorded from the outermost begin to its end is one undo.
    #[test]
    fn nested_groups_are_one_undo(before in 0usize..3, shape in prop::collection::vec(0u8..3, 1..30)) {
        let mut m = Model::new();
        for _ in 0..before {
            m.record(false);
            m.h.seal();
        }
        let start = m.doc.clone();
        m.h.begin_group(m.doc.len());
        let mut depth = 1;
        for s in &shape {
            match s {
                0 => {
                    m.h.begin_group(m.doc.len());
                    depth += 1;
                }
                1 if depth > 1 => {
                    m.h.end_group();
                    depth -= 1;
                }
                _ => m.record(false),
            }
        }
        // Inner groups never close the outer one.
        if m.doc != start {
            prop_assert!(m.h.can_undo());
        }
        for _ in 0..depth {
            m.h.end_group();
        }
        let full = m.doc.clone();
        if full != start {
            prop_assert!(m.undo());
            prop_assert_eq!(&m.doc, &start);
            m.redo();
            prop_assert_eq!(&m.doc, &full);
        }
    }

    #[test]
    fn past_the_limit_undoing_everything_stays_unsaved(n in 501usize..800, saves_late in any::<bool>()) {
        let mut m = Model::new();
        m.apply(&Op::Burst(n));
        if saves_late {
            m.apply(&Op::Save);
        }
        m.apply(&Op::UndoAll);
        prop_assert!(!m.doc.is_empty());
        prop_assert_ne!(m.h.version(), m.saved.0);
    }
}

// ---- paragraph layout ----

fn setup() -> (FixedMeasurer, Measure, Styles, StyleId) {
    let mut measure = Measure::new();
    let mut styles = Styles::new();
    // 10 px text: 5 px a character, 2.5 a space; ascent 8, descent 2.
    let props = RunProps { size: Some(FontSize::from_points(7.5)), ..Default::default() };
    let s = styles.add(&mut measure, TextStyle::from_props(&props, 10.0, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 }));
    (FixedMeasurer::default(), measure, styles, s)
}

#[derive(Clone, Debug)]
enum Seg {
    Text(String),
    Tab,
    Break,
    Picture(f64, f64),
}

const LATIN: &str = "abcdefxyz0123";
const HEBREW: &str = "שלוםעולם";
const ARABIC: &str = "مرحبابكم";
const CJK: &str = "中文字体排版";

fn word(alphabet: &'static str) -> impl Strategy<Value = String> {
    let chars: Vec<char> = alphabet.chars().collect();
    prop::collection::vec(prop::sample::select(chars), 1..8).prop_map(|cs| cs.into_iter().collect())
}

fn seg(pictures: bool) -> impl Strategy<Value = Seg> {
    let text = prop_oneof![
        4 => word(LATIN),
        2 => word(HEBREW),
        2 => word(ARABIC),
        1 => word(CJK),
        1 => Just("😀".to_string()),
        3 => Just(" ".to_string()),
        1 => Just("  ".to_string()),
    ];
    prop_oneof![
        12 => text.prop_map(Seg::Text),
        1 => Just(Seg::Tab),
        1 => Just(Seg::Break),
        (if pictures { 2 } else { 0 }) => (1.0f64..80.0, 1.0f64..90.0).prop_map(|(w, h)| Seg::Picture(w, h)),
    ]
}

/// A paragraph spec from segments, one item each (text runs next to each other join).
fn spec_of(segs: &[Seg], s: StyleId) -> ParaSpec {
    let mut spec = ParaSpec::plain("", s);
    let mut text = String::new();
    let mut items: Vec<Item> = Vec::new();
    for (k, seg) in segs.iter().enumerate() {
        let start = text.len() as u32;
        let kind = match seg {
            Seg::Text(t) => {
                text.push_str(t);
                if let Some(Item { end, kind: ItemKind::Text(_), .. }) = items.last_mut() {
                    if *end == start {
                        *end = text.len() as u32;
                        continue;
                    }
                }
                ItemKind::Text(s)
            }
            Seg::Tab => {
                text.push('\t');
                ItemKind::Tab(s)
            }
            Seg::Break => {
                text.push('\n');
                ItemKind::Break(s)
            }
            Seg::Picture(w, h) => {
                text.push(text::OBJECT);
                ItemKind::Object { width: *w, height: *h, inline: k as u32 }
            }
        };
        items.push(Item { start, end: text.len() as u32, kind });
    }
    spec.text = text;
    spec.items = items;
    spec
}

fn check_lines(spec: &ParaSpec, l: &ParaLayout) -> Result<(), TestCaseError> {
    prop_assert!(!l.lines.is_empty());
    prop_assert_eq!(l.lines[0].start, 0);
    prop_assert_eq!(l.lines.last().unwrap().end as usize, spec.text.len());
    prop_assert_eq!(l.lines.last().unwrap().ends, LineEnd::Para);
    for (i, line) in l.lines.iter().enumerate() {
        prop_assert!(line.start <= line.end);
        prop_assert!(spec.text.is_char_boundary(line.start as usize) && spec.text.is_char_boundary(line.end as usize));
        if let Some(next) = l.lines.get(i + 1) {
            prop_assert_eq!(line.end, next.start, "lines partition the text");
            prop_assert!(next.top >= line.top + line.height - 1e-6, "lines stack");
        }
        // Frags in text order, inside the line, on character boundaries, never overlapping
        // (in the text or on the page).
        let frags: Vec<_> = line.frags.iter().filter(|f| !matches!(f.kind, FragKind::Label { .. })).collect();
        let mut at = line.start;
        for f in &frags {
            prop_assert!(f.start >= at && f.end >= f.start && f.end <= line.end, "{:?} in {}..{}", f, line.start, line.end);
            prop_assert!(spec.text.is_char_boundary(f.start as usize) && spec.text.is_char_boundary(f.end as usize));
            prop_assert!(f.width >= -1e-9);
            at = f.end;
        }
        let mut by_x: Vec<_> = frags.iter().map(|f| (f.x, f.x + f.width)).collect();
        by_x.sort_by(|a, b| a.0.total_cmp(&b.0));
        for w in by_x.windows(2) {
            prop_assert!(w[0].1 <= w[1].0 + 0.01, "frags overlap on the page: {:?}", by_x);
        }
        // The caret's bar is inside the line.
        let (top, h) = line.bar();
        prop_assert!(top >= -1e-6 && h > 0.0 && top + h <= line.height + 1e-6, "bar {:?} in a line {} tall", (top, h), line.height);
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn lines_partition_the_text_in_any_direction(
        segs in prop::collection::vec(seg(true), 0..24),
        rtl in any::<bool>(),
        align in prop::sample::select(vec![Align::Left, Align::Center, Align::Right, Align::Justify]),
        width in 12.0f64..400.0,
    ) {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut spec = spec_of(&segs, s);
        spec.rtl = rtl;
        spec.align = align;
        let l = para::layout(&mut ctx, &spec, width);
        check_lines(&spec, &l)?;
        // Every offset has a caret on some line, and a line's caret stays on that line.
        for (off, _) in spec.text.char_indices().chain([(spec.text.len(), ' ')]) {
            let (x, li) = l.caret(&mut ctx, &spec, off as u32, false);
            prop_assert!(li < l.lines.len());
            prop_assert!(x.is_finite());
        }
    }

    /// The single-run ASCII fast path and the general path break lines in the same places.
    #[test]
    fn ascii_fast_path_matches_the_general_path(
        words in prop::collection::vec(prop_oneof![3 => "[a-z0-9]{1,9}", 1 => " {1,3}"], 1..30),
        split in any::<prop::sample::Index>(),
        width in 10.0f64..300.0,
    ) {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let text: String = words.concat();
        let fast = ParaSpec::plain(&text, s);
        prop_assert_eq!(fast.items.len(), 1);
        let cut = split.index(text.len() + 1) as u32;
        let mut general = fast.clone();
        general.items = vec![Item { start: 0, end: cut, kind: ItemKind::Text(s) }, Item { start: cut, end: text.len() as u32, kind: ItemKind::Text(s) }];
        general.items.retain(|i| i.end > i.start);
        if general.items.len() == 1 {
            // Still one item: make the general path go through a second, empty-of-text one.
            general.items.push(Item { start: text.len() as u32, end: text.len() as u32, kind: ItemKind::Hidden });
        }
        let a = para::layout(&mut ctx, &fast, width);
        let b = para::layout(&mut ctx, &general, width);
        let shape = |l: &ParaLayout| l.lines.iter().map(|x| (x.start, x.end, x.ends, x.top, x.height)).collect::<Vec<_>>();
        prop_assert_eq!(shape(&a), shape(&b));
        check_lines(&fast, &a)?;
    }

    /// On a line all one direction, the offset under an offset's caret is that offset.
    #[test]
    fn hit_testing_round_trips_on_one_direction_lines(
        words in prop::collection::vec(prop_oneof![3 => "[a-z]{1,8}", 1 => Just(" ".to_string())], 1..30),
        hebrew in any::<bool>(),
        width in 20.0f64..300.0,
    ) {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // Hebrew in a right-to-left paragraph, the same shape as the Latin.
        let heb: Vec<char> = HEBREW.chars().collect();
        let text: String = words.concat().chars().map(|c| if hebrew && c != ' ' { heb[(c as usize) % heb.len()] } else { c }).collect();
        let mut spec = ParaSpec::plain(&text, s);
        spec.rtl = hebrew;
        let l = para::layout(&mut ctx, &spec, width);
        check_lines(&spec, &l)?;
        for (li, line) in l.lines.iter().enumerate() {
            let body = &spec.text[line.start as usize..line.end as usize];
            // The end of a wrapped line is the next line's start: a click there goes before the
            // trailing space, or the last character of a word broken across lines.
            let trimmed = body.trim_end_matches(' ').len();
            let end = match line.ends {
                LineEnd::Wrap if trimmed < body.len() => line.start + trimmed as u32,
                LineEnd::Wrap => para::prev_boundary(&spec.text, line.end).max(line.start),
                _ => line.end,
            };
            for off in (line.start..=end).filter(|&o| spec.text.is_char_boundary(o as usize)) {
                let x = para::x_in_line(&mut ctx, &spec, line, off);
                let back = l.offset_at(&mut ctx, &spec, li, x);
                prop_assert_eq!(back, off, "line {} {:?}: x {}", li, body, x);
            }
        }
    }

    /// A picture taller than the text: the caret is as tall as the picture and the text, not
    /// the spacing above it.
    #[test]
    fn the_caret_keeps_to_a_pictures_height(
        before in "[a-z ]{0,10}",
        h in 1.0f64..200.0,
        w in 1.0f64..60.0,
        after in "[a-z ]{0,10}",
        spacing in prop::sample::select(vec![1.0, 1.15, 1.5, 2.0, 3.0]),
    ) {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut segs = Vec::new();
        if !before.is_empty() {
            segs.push(Seg::Text(before.clone()));
        }
        segs.push(Seg::Picture(w, h));
        if !after.is_empty() {
            segs.push(Seg::Text(after.clone()));
        }
        let mut spec = spec_of(&segs, s);
        spec.spacing = para::Spacing::Multiple(spacing);
        let l = para::layout(&mut ctx, &spec, 1000.0);
        check_lines(&spec, &l)?;
        let line = &l.lines[0];
        let (top, bar) = line.bar();
        prop_assert!(bar + 1e-6 >= h.min(line.height), "bar {} for a picture {} tall", bar, h);
        prop_assert!(top + bar <= line.height + 1e-6);
    }
}

// ---- shape presets ----

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    /// The preset table reads the same with Windows line endings, or a mix.
    #[test]
    fn preset_table_reads_the_same_with_any_line_endings(crlf in prop::collection::vec(any::<bool>(), 64), w in 0.0f64..500.0, h in 0.0f64..500.0) {
        const TABLE: &str = include_str!("../src/geometry/presets.dat");
        let mut mixed = String::with_capacity(TABLE.len() * 2);
        for (i, line) in TABLE.split_inclusive('\n').enumerate() {
            match line.strip_suffix('\n') {
                Some(body) if crlf[i % crlf.len()] => {
                    mixed.push_str(body);
                    mixed.push_str("\r\n");
                }
                _ => mixed.push_str(line),
            }
        }
        let mixed: &'static str = Box::leak(mixed.into_boxed_str());
        let lf = office_engine::geometry::evaluate_table(TABLE, w, h);
        let other = office_engine::geometry::evaluate_table(mixed, w, h);
        prop_assert!(lf.iter().any(|(name, _)| *name == "rect"));
        prop_assert_eq!(lf, other);
    }
}

// ---- editing a paragraph by offsets ----

#[derive(Clone, Debug)]
enum Part {
    Run(String, bool),
    Picture,
}

fn part() -> impl Strategy<Value = Part> {
    prop_oneof![
        6 => (tricky_string(6).prop_filter("text", |s| !s.is_empty()), any::<bool>()).prop_map(|(t, b)| Part::Run(t, b)),
        1 => Just(Part::Picture),
    ]
}

fn paragraph(parts: &[Part]) -> Paragraph {
    let content = parts
        .iter()
        .map(|p| match p {
            Part::Run(t, bold) => {
                Inline::Text(Run::new(t.as_str()).with_props(RunProps { bold: bold.then_some(true), ..Default::default() }))
            }
            Part::Picture => Inline::Image(Image {
                media: "m".into(),
                width: Emu(1),
                height: Emu(1),
                name: String::new(),
                description: None,
                origin: Default::default(),
            }),
        })
        .collect();
    Paragraph { content, ..Default::default() }
}

fn floor(s: &str, at: u32) -> usize {
    let mut i = (at as usize).min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// No run is empty, and the spans of the flat text cover it.
fn well_formed(p: &Paragraph) -> Result<(), TestCaseError> {
    prop_assert!(!p.content.iter().any(|i| matches!(i, Inline::Text(r) if r.text.is_empty())), "an empty run: {:?}", p.content);
    let f = text::flat(p);
    prop_assert_eq!(f.text.len() as u32, text::len(p));
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn inserting_puts_the_text_at_the_offset(parts in prop::collection::vec(part(), 0..6), at in any::<u32>(), s in tricky_string(5)) {
        let mut p = paragraph(&parts);
        let before = text::flat(&p).text;
        let at = at % (before.len() as u32 + 2);
        text::insert_text(&mut p, at, &s, None);
        let cut = floor(&before, at);
        prop_assert_eq!(text::flat(&p).text, format!("{}{}{}", &before[..cut], s, &before[cut..]));
        well_formed(&p)?;
    }

    #[test]
    fn deleting_removes_the_range(parts in prop::collection::vec(part(), 0..6), a in any::<u32>(), b in any::<u32>()) {
        let mut p = paragraph(&parts);
        let before = text::flat(&p).text;
        let n = before.len() as u32 + 1;
        let (a, b) = ((a % n).min(b % n), (a % n).max(b % n));
        text::delete(&mut p, a, b);
        let (ca, cb) = (floor(&before, a), floor(&before, b));
        prop_assert_eq!(text::flat(&p).text, format!("{}{}", &before[..ca], &before[cb..]));
        well_formed(&p)?;
    }

    #[test]
    fn splitting_then_joining_gives_the_paragraph_back(parts in prop::collection::vec(part(), 0..6), at in any::<u32>()) {
        let p = paragraph(&parts);
        well_formed(&p)?;
        let whole = text::flat(&p).text;
        let at = at % (whole.len() as u32 + 1);
        let (mut a, b) = text::split(&p, at);
        let cut = floor(&whole, at);
        prop_assert_eq!(text::flat(&a).text, &whole[..cut]);
        prop_assert_eq!(text::flat(&b).text, &whole[cut..]);
        well_formed(&a)?;
        well_formed(&b)?;
        text::join(&mut a, b);
        prop_assert_eq!(text::flat(&a).text, whole);
        well_formed(&a)?;
    }

    /// Splitting a run anywhere, even inside a character, leaves the text as it was and no
    /// empty run behind.
    #[test]
    fn a_boundary_anywhere_keeps_the_text(parts in prop::collection::vec(part(), 0..6), at in any::<u32>()) {
        let mut p = paragraph(&parts);
        let whole = text::flat(&p).text;
        let at = at % (whole.len() as u32 + 2);
        let i = text::boundary(&mut p, at);
        prop_assert!(i <= p.content.len());
        prop_assert_eq!(text::flat(&p).text, whole.clone());
        well_formed(&p)?;
        // The inline it returns starts at the offset, rounded down to a character.
        let start: u32 = p.content[..i].iter().map(text::inline_len).sum();
        prop_assert!(start as usize <= floor(&whole, at));
    }

    #[test]
    fn slices_and_formatting_keep_the_text(parts in prop::collection::vec(part(), 0..6), a in any::<u32>(), b in any::<u32>()) {
        let mut p = paragraph(&parts);
        let whole = text::flat(&p).text;
        let n = whole.len() as u32 + 1;
        let (a, b) = ((a % n).min(b % n), (a % n).max(b % n));
        let slice = text::slice(&p, a, b);
        let sliced = text::flat(&Paragraph { content: slice, ..Default::default() }).text;
        prop_assert_eq!(sliced, &whole[floor(&whole, a)..floor(&whole, b)]);
        text::format(&mut p, a, b, &|r| r.italic = Some(true));
        prop_assert_eq!(text::flat(&p).text, whole);
        well_formed(&p)?;
    }
}

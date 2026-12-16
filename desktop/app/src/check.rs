// Word's inspector checks the same body paragraphs and direct formatting as
// src/check/word.ts. Every action is tied to a revision of the open document.
use office_engine::{
    pos::{self, Path, Pos, Selection},
    text,
};
use office_word::view::WordView;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
enum Fix {
    Delete,
    Break,
    Font(String),
    Size(u32),
    ReplaceFont(String, Vec<Path>),
}
#[derive(Clone, Debug)]
pub struct Problem {
    path: Path,
    pub label: String,
    fix: Option<Fix>,
}
impl Problem {
    pub fn button(&self) -> Option<String> {
        Some(match self.fix.as_ref()? {
            Fix::Delete => "Delete it".into(),
            Fix::Break => "Start it on the next page".into(),
            Fix::ReplaceFont(s, _) => format!("Use {s}"),
            Fix::Font(s) if !s.is_empty() => format!("Use {s}"),
            Fix::Size(n) if *n != 0 => format!("Use {} pt", *n as f64 / 100.),
            _ => "Match the rest".into(),
        })
    }
    pub fn select(&self, v: &mut WordView, fix: bool) -> Result<(), &'static str> {
        v.exit_header_footer();
        let select = |v: &mut WordView, path: &Path| {
            if let Some(p) = pos::para(v.body(), path) {
                v.set_selection(Selection {
                    anchor: Pos::new(path.clone(), 0),
                    focus: Pos::new(path.clone(), text::len(p)),
                });
            }
        };
        select(v, &self.path);
        if fix {
            match &self.fix {
                Some(Fix::Delete) => v.delete_blocks(&[], self.path.block(), self.path.block())?,
                Some(Fix::Break) => {
                    v.set_selection(Selection::caret(Pos::new(self.path.clone(), 0)));
                    v.page_break();
                }
                Some(Fix::Font(s)) => v.set_font(s),
                Some(Fix::Size(n)) => v.set_size((n + 25) / 50),
                Some(Fix::ReplaceFont(s, paths)) => {
                    v.begin_group();
                    for path in paths {
                        select(v, path);
                        v.set_font(s);
                    }
                    v.end_group();
                }
                None => {}
            }
        }
        Ok(())
    }
}

impl crate::Tab {
    pub fn check_layout(&mut self, w: &gpui::Window) {
        self.doc
            .layout_full(&mut crate::Host(w.text_system().clone()));
        self.check = Some((
            self.doc.revision(),
            inspect(&self.doc, &w.text_system().all_font_names()),
        ));
    }
}

fn heading(style: &str) -> bool {
    let s = style.to_lowercase();
    matches!(s.as_str(), "title" | "subtitle")
        || s.strip_prefix("heading ")
            .is_some_and(|n| n.parse::<u32>().is_ok())
}

fn substitute(name: &str) -> String {
    let has = |terms: &[&str]| terms.iter().any(|term| name.contains(term));
    if has(&["mono", "courier", "consolas", "menlo", "code", "typewriter"]) {
        "Courier New"
    } else if (name.contains("serif") && !name.contains("sans"))
        || has(&[
            "times",
            "georgia",
            "garamond",
            "cambria",
            "book",
            "palatino",
            "baskerville",
            "minion",
            "caladea",
        ])
    {
        "Times New Roman"
    } else {
        "Arial"
    }
    .into()
}

pub fn inspect(v: &WordView, installed: &[String]) -> Vec<Problem> {
    let mut problems = vec![];
    let mut paras = BTreeMap::new();
    let mut at = pos::story_start(v.body()).map(|p| p.path);
    while let Some(path) = at {
        at = pos::next_para(v.body(), &path);
        if let Some(p) = pos::para(v.body(), &path) {
            let n = paras.len() + 1;
            let style = v.para_style(p).0.unwrap_or_else(|| "Normal".into());
            if heading(&style)
                && text::flat(p)
                    .text
                    .chars()
                    .all(|c| c.is_whitespace() || c == '\u{200b}')
            {
                problems.push(Problem {
                    path: path.clone(),
                    label: format!("Paragraph {n} · This {style} heading is empty."),
                    fix: (path.depth() == 0 && v.body().len() > 1).then_some(Fix::Delete),
                });
            }
            paras.insert(path.0, (n, style));
        }
    }
    for split in v.split_paragraphs() {
        let Some((n, _)) = paras.get(&split.path.0) else {
            continue;
        };
        let Some(p) = pos::para(v.body(), &split.path) else {
            continue;
        };
        if split.path.depth() != 0 || text::flat(p).text.contains(['\x0b', '\x0c']) {
            continue;
        }
        let (which, page) = match split.pages.as_slice() {
            [(page, 1), ..] => ("first", page + 1),
            [.., (page, 1)] => ("last", page + 1),
            _ => continue,
        };
        problems.push(Problem {
            path: split.path,
            label: format!("Page {page} · The {which} line of paragraph {n} is alone on the page."),
            fix: (split.fits && split.pages.len() == 2).then_some(Fix::Break),
        });
    }
    let looks = v.direct_looks();
    let mut groups = BTreeMap::new();
    for look in &looks {
        if let Some((_, style)) = paras.get(&look.path)
            && look.path.len() == 1
            && !heading(style)
        {
            groups.entry(style).or_insert_with(Vec::new).push(look);
        }
    }
    for (style, group) in groups {
        if group.len() < 3 {
            continue;
        }
        for font in [true, false] {
            let mut total = BTreeMap::new();
            let mut majorities = vec![];
            let mut all = 0;
            for look in &group {
                let values = if font {
                    look.fonts.clone()
                } else {
                    look.sizes
                        .iter()
                        .map(|(val, n)| (val.map(|s| s.to_string()), *n))
                        .collect()
                };
                let mut best = 0;
                let mut value = None;
                for (val, n) in values {
                    all += n;
                    *total.entry(val.clone()).or_insert(0) += n;
                    if n > best {
                        best = n;
                        value = val;
                    }
                }
                if best * 2 >= look.chars && value.is_some() {
                    majorities.push((&look.path, value))
                }
            }
            let Some((usual, _)) = total.into_iter().find(|(_, n)| 4 * n >= 3 * all) else {
                continue;
            };
            for (path, value) in majorities {
                if value == usual {
                    continue;
                }
                let n = paras[path].0;
                let (what, fix) = if font {
                    ("font", Fix::Font(usual.clone().unwrap_or_default()))
                } else {
                    (
                        "size",
                        Fix::Size(
                            usual
                                .as_ref()
                                .and_then(|s| s.parse().ok())
                                .unwrap_or_default(),
                        ),
                    )
                };
                problems.push(Problem {
                    path: Path(path.clone()),
                    label: format!(
                        "Paragraph {n} · The {what} differs from the rest of the {style} text."
                    ),
                    fix: Some(fix),
                });
            }
        }
    }
    for family in v.document_fonts() {
        let key = family.to_lowercase();
        if family.starts_with('+')
            || matches!(
                key.as_str(),
                "calibri"
                    | "calibri light"
                    | "cambria"
                    | "cambria math"
                    | "arial"
                    | "helvetica"
                    | "helvetica neue"
                    | "arial nova"
                    | "times new roman"
                    | "times"
                    | "courier new"
                    | "courier"
            )
            || installed.iter().any(|f| f.eq_ignore_ascii_case(&family))
        {
            continue;
        }
        let paths: Vec<_> = looks
            .iter()
            .filter(|l| l.fonts.iter().any(|(f, _)| f.as_ref() == Some(&family)))
            .map(|l| Path(l.path.clone()))
            .collect();
        problems.push(Problem {
            path: paths.first().cloned().unwrap_or_else(|| Path::top(0)),
            label: format!("{family} isn’t on this computer. Line breaks may differ."),
            fix: (!paths.is_empty()).then(|| Fix::ReplaceFont(substitute(&key), paths)),
        });
    }
    problems
}

#[test]
fn repair_and_undo_font_problems() {
    let mut v = WordView::blank();
    v.insert_text("most of the document is in this style");
    v.enter();
    v.insert_text("more text");
    v.enter();
    v.insert_text("small");
    v.set_selection(Selection {
        anchor: Pos::new(Path::top(2), 0),
        focus: Pos::new(Path::top(2), 5),
    });
    v.set_font("WritanMissingMono");
    v.set_size(16);
    let issues = inspect(&v, &[]);
    assert_eq!(issues.len(), 3);
    let missing = issues
        .iter()
        .find(|p| p.label.contains("WritanMissingMono"))
        .unwrap();
    missing.select(&mut v, true).unwrap();
    assert_eq!(
        v.direct_looks()[2].fonts[0].0.as_deref(),
        Some("Courier New")
    );
    assert!(v.undo());
    assert_eq!(
        v.direct_looks()[2].fonts[0].0.as_deref(),
        Some("WritanMissingMono")
    );
    issues[0].select(&mut v, true).unwrap();
    assert_eq!(v.direct_looks()[2].fonts[0].0, None);
    issues[1].select(&mut v, true).unwrap();
    assert_eq!(v.direct_looks()[2].sizes[0].0, None);
}

/// Read the resolved shapes so inherited positions and fonts are checked too.
pub fn inspect_slides(
    deck: &mut office_slides::view::SlidesView,
    host: &mut crate::Host,
    installed: &[String],
) -> Vec<(usize, u32, String)> {
    let (width, height) = deck.size();
    let mut issues = Vec::new();
    for i in 0..deck.slides().len() {
        let shapes = deck.elements(host, i);
        for (index, e) in shapes.iter().enumerate() {
            let Ok(id) = e.id.parse::<u32>() else {
                continue;
            };
            if e.x < -1. || e.y < -1. || e.x + e.width > width + 1. || e.y + e.height > height + 1.
            {
                issues.push((i, id, format!("{} extends past the slide edge", e.name)));
            }
            if let Some(font) = e.text_style.as_ref().and_then(|t| t.font_family.as_ref())
                && !font.is_empty()
                && !font.starts_with('+')
                && !installed.iter().any(|name| name.eq_ignore_ascii_case(font))
            {
                issues.push((i, id, format!("{} uses a missing font · {font}", e.name)));
            }
            if shapes[..index].iter().any(|other| {
                let offset = (e.x - other.x).abs();
                (1.0..=3.0).contains(&offset)
                    && e.width > 10.
                    && (e.width - other.width).abs() < 2.
                    && (e.y >= other.y + other.height || other.y >= e.y + e.height)
            }) {
                issues.push((i, id, format!("{} is slightly out of alignment", e.name)));
            }
        }
    }
    issues
}

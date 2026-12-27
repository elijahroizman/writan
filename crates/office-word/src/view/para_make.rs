//! What a paragraph has besides its indents and spacing: tab stops, borders, shading, and what keeps it
//! with others on a page. They're in the paragraph's own markup, laid over its style's, and only what
//! differs from the style is written. Like `style_make`, the code loads on demand.

use office_core::formats::docx::{val, PPR};
use office_core::model::{Origin, Paragraph};
use office_core::sort::sort_by;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use serde::{Deserialize, Serialize};

use super::WordView;
use crate::styles::PBDR;
use crate::{style_markup, word, StyleKind};

/// How the selected paragraphs are, or what to change. Of the selection, a setting that isn't the same in
/// all of it is `None`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ParaFormat {
    pub keep_next: Option<bool>,
    pub keep_lines: Option<bool>,
    pub page_break_before: Option<bool>,
    /// The stops all of them have. Changing these leaves the ones only some have.
    pub tabs: Option<Vec<TabStop>>,
    /// Whether some have others too. Only read.
    pub tabs_differ: bool,
    /// The sides with a line, or the sides to change.
    pub borders: Option<Vec<Side>>,
    /// `RRGGBB`, or `""` for none.
    pub shading: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TabStop {
    /// Twentieths of a point from the margin.
    pub at: i64,
    /// Word's names: `left`, `center`, `right`, `decimal`, `bar`.
    pub kind: String,
    /// `none`, `dot`, `hyphen`, `underscore`, `middleDot`.
    pub leader: String,
}

/// A line beside a paragraph: `top`, `bottom`, `left`, `right`, or `between` it and one like it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Side {
    pub side: String,
    /// Word's name for the line (`single`, `double`, `dashed`, `dotted`…), or `none`.
    pub line: String,
    /// Eighths of a point.
    pub size: i64,
    /// `RRGGBB`, or `auto`.
    pub color: String,
}

const SIDES: [&str; 5] = ["top", "left", "bottom", "right", "between"];
const FLAGS: [&str; 3] = ["keepNext", "keepLines", "pageBreakBefore"];
/// Word's own limit for a tab stop, 22 inches.
const FARTHEST: i64 = 31_680;

/// The stops in a `w:tabs`, by place.
fn stops(ppr: &Element) -> Vec<TabStop> {
    let attr = |e: &Element, name: &str, other: &str| e.attr_ns(ns::W, name).unwrap_or(other).to_string();
    let tabs = ppr.child(ns::W, "tabs").into_iter().flat_map(|t| t.children_named(ns::W, "tab"));
    tabs.filter_map(|t| {
        let kind = match attr(t, "val", "left").as_str() {
            // The names of the strict format, and of a list's stop in older files.
            "start" | "num" => "left".into(),
            "end" => "right".into(),
            _ => attr(t, "val", "left"),
        };
        Some(TabStop { at: t.attr_ns(ns::W, "pos")?.parse().ok()?, kind, leader: attr(t, "leader", "none") })
    })
    .collect()
}

/// A border's child by its side, which the strict format calls the start and end.
fn border<'a>(ppr: &'a Element, side: &str) -> Option<&'a Element> {
    let all = ppr.child(ns::W, "pBdr")?;
    let strict = match side {
        "left" => "start",
        "right" => "end",
        side => side,
    };
    all.child(ns::W, side).or_else(|| all.child(ns::W, strict))
}

fn fill(shd: &Element) -> String {
    office_core::formats::docx::read_shading(shd).map_or_else(String::new, |c| c.resolve(&|_| None).rgb.hex())
}

/// Lays `over`, a style's or a paragraph's `w:pPr`, on what's under it.
fn lay(under: &mut ParaFormat, over: &Element) {
    let flag = |name: &str| over.child(ns::W, name).map(|e| val(e).and_then(parse_bool).unwrap_or(true));
    under.keep_next = flag("keepNext").or(under.keep_next);
    under.keep_lines = flag("keepLines").or(under.keep_lines);
    under.page_break_before = flag("pageBreakBefore").or(under.page_break_before);
    let tabs = under.tabs.get_or_insert_default();
    for new in stops(over) {
        tabs.retain(|t| t.at != new.at);
        if new.kind != "clear" {
            tabs.push(new);
        }
    }
    sort_by(tabs, |a, b| a.at.cmp(&b.at));
    let sides = under.borders.get_or_insert_default();
    for name in SIDES {
        let Some(e) = border(over, name) else { continue };
        sides.retain(|s| s.side != name);
        let line = val(e).unwrap_or("single");
        if !matches!(line, "none" | "nil") {
            let size = e.attr_ns(ns::W, "sz").and_then(|v| v.parse().ok()).unwrap_or(4);
            let color = e.attr_ns(ns::W, "color").unwrap_or("auto").to_string();
            sides.push(Side { side: name.into(), line: line.into(), size, color });
        }
    }
    if let Some(shd) = over.child(ns::W, "shd") {
        under.shading = Some(fill(shd));
    }
}

/// Changes a paragraph's `w:pPr` to be as `want` says, over a style that's as `styled` says.
fn change(ppr: &mut Element, want: &ParaFormat, styled: &ParaFormat) {
    let w = |name: &str, v: &str| Element::new(ns::W, name).with_attr(ns::W, "val", v);
    let flags =
        [(want.keep_next, styled.keep_next), (want.keep_lines, styled.keep_lines), (want.page_break_before, styled.page_break_before)];
    for (name, (want, styled)) in FLAGS.into_iter().zip(flags) {
        let Some(on) = want else { continue };
        if on == styled.unwrap_or(false) {
            ppr.clear(ns::W, &[name]);
        } else {
            ppr.place(if on { Element::new(ns::W, name) } else { w(name, "0") }, PPR);
        }
    }
    if let Some(want) = &want.tabs {
        let none = Vec::new();
        let there = styled.tabs.as_ref().unwrap_or(&none);
        let mut own: Vec<TabStop> = want.iter().filter(|t| !there.contains(t) && t.at.abs() <= FARTHEST).cloned().collect();
        for t in there.iter().filter(|t| !want.iter().any(|w| w.at == t.at)) {
            own.push(TabStop { kind: "clear".into(), ..t.clone() });
        }
        sort_by(&mut own, |a, b| a.at.cmp(&b.at));
        own.dedup_by_key(|t| t.at);
        ppr.clear(ns::W, &["tabs"]);
        if !own.is_empty() {
            let mut tabs = Element::new(ns::W, "tabs");
            for t in own {
                let mut el = w("tab", &t.kind);
                if t.leader != "none" && t.kind != "clear" && !t.leader.is_empty() {
                    el.set_attr(ns::W, "leader", &t.leader);
                }
                tabs.push(el.with_attr(ns::W, "pos", t.at.to_string()));
            }
            ppr.place(tabs, PPR);
        }
    }
    if let Some(sides) = &want.borders {
        let mut all = ppr.child(ns::W, "pBdr").cloned().unwrap_or_else(|| Element::new(ns::W, "pBdr"));
        for s in sides.iter().filter(|s| SIDES.contains(&s.side.as_str())) {
            let was = border(ppr, &s.side);
            let off = matches!(s.line.as_str(), "none" | "nil" | "");
            let styled = styled.borders.iter().flatten().any(|b| b.side == s.side);
            all.clear(
                ns::W,
                &[s.side.as_str(), if s.side == "left" { "start" } else { "end" }]
                    [..if matches!(s.side.as_str(), "left" | "right") { 2 } else { 1 }],
            );
            if off && !styled {
                continue;
            }
            let mut el = if off { w(&s.side, "nil") } else { w(&s.side, &s.line) };
            if !off {
                // As far from the text as it was, or as Word puts one.
                let space = was.and_then(|e| e.attr_ns(ns::W, "space"));
                let space = space.unwrap_or(if matches!(s.side.as_str(), "left" | "right") { "4" } else { "1" });
                el.set_attr(ns::W, "sz", s.size.clamp(2, 96).to_string());
                el.set_attr(ns::W, "space", space);
                el.set_attr(ns::W, "color", if s.color.is_empty() { "auto" } else { &s.color });
            }
            all.place(el, PBDR);
        }
        if all.elements().next().is_some() {
            ppr.place(all, PPR);
        } else {
            ppr.clear(ns::W, &["pBdr"]);
        }
    }
    if let Some(color) = &want.shading {
        if color.is_empty() && styled.shading.as_ref().is_none_or(String::is_empty) {
            ppr.clear(ns::W, &["shd"]);
        } else {
            let fill = if color.is_empty() { "auto" } else { color };
            ppr.place(w("shd", "clear").with_attr(ns::W, "color", "auto").with_attr(ns::W, "fill", fill), PPR);
        }
    }
}

/// How a paragraph is, in a style that's as `styled` says.
fn own_format(p: &Paragraph, styled: &ParaFormat) -> ParaFormat {
    let mut out = styled.clone();
    if let Some(ppr) = p.origin.get().and_then(|o| o.child(ns::W, "pPr")) {
        lay(&mut out, ppr);
    }
    out.tabs.get_or_insert_default();
    out.borders.get_or_insert_default();
    out
}

impl WordView {
    /// What a paragraph's style and the document's defaults say.
    fn styled_format(&self, p: &Paragraph) -> ParaFormat {
        let mut out = ParaFormat::default();
        let Some(w) = word(&self.doc) else { return out };
        let default = || w.styles.default_of(StyleKind::Paragraph).map(|s| s.id.as_str());
        for s in w.styles.chain(p.props.style.as_deref().or_else(default).unwrap_or_default()) {
            if let Some((_, el)) = style_markup(&self.doc, &s.id) {
                if let Some(ppr) = el.child(ns::W, "pPr") {
                    lay(&mut out, ppr);
                }
            }
        }
        out
    }

    /// How the selected paragraphs are.
    pub fn para_format(&self) -> ParaFormat {
        let mut all: Option<ParaFormat> = None;
        // Each style's, worked out once.
        let mut styles: Vec<(Option<String>, ParaFormat)> = Vec::new();
        // Enough of a long selection to tell.
        for p in self.selected_paras().iter().take(2000) {
            let known = styles.iter().position(|(id, _)| *id == p.props.style);
            let i = known.unwrap_or_else(|| {
                styles.push((p.props.style.clone(), self.styled_format(p)));
                styles.len() - 1
            });
            let mut one = own_format(p, &styles[i].1);
            one.keep_next.get_or_insert(false);
            one.keep_lines.get_or_insert(false);
            one.page_break_before.get_or_insert(false);
            one.shading.get_or_insert_default();
            all = Some(match all {
                None => one,
                Some(mut a) => {
                    macro_rules! same {
                        ($($f:ident),*) => { $( if a.$f != one.$f { a.$f = None; } )* };
                    }
                    same!(keep_next, keep_lines, page_break_before, borders, shading);
                    let (tabs, others) = (a.tabs.get_or_insert_default(), one.tabs.unwrap_or_default());
                    a.tabs_differ |= *tabs != others;
                    tabs.retain(|t| others.contains(t));
                    a
                }
            });
        }
        all.unwrap_or_default()
    }

    /// Changes the selected paragraphs: only what `want` says something about.
    pub fn set_para_format(&mut self, want: &ParaFormat) {
        let mut paras = self.selected_paras();
        let shared = want.tabs.as_ref().and_then(|_| self.para_format().tabs).unwrap_or_default();
        for p in &mut paras {
            let styled = self.styled_format(p);
            let mut want = want.clone();
            if let Some(tabs) = &mut want.tabs {
                let own = own_format(p, &styled).tabs.unwrap_or_default();
                let new = tabs.clone();
                tabs.extend(own.into_iter().filter(|t| !shared.contains(t) && !new.iter().any(|n| n.at == t.at)));
            }
            let mut root = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
            if root.child(ns::W, "pPr").is_none() {
                root.children.insert(0, office_core::xml::Node::Element(Element::new(ns::W, "pPr")));
            }
            change(root.child_or_insert(ns::W, "pPr"), &want, &styled);
            p.origin = Origin::new(root);
        }
        self.put_selected(paras);
    }
}

//! What a paragraph has besides its indents and spacing: tab stops, borders, shading, and what keeps it
//! with others on a page. They're in the paragraph's own markup, laid over its style's, and only what
//! differs from the style is written. Like `style_make`, the code loads on demand.

use office_core::drawing::Theme;
use office_core::formats::docx::{read_shading, val, PPR};
use office_core::model::{Origin, Paragraph};
use office_core::sort::sort_by;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, Node};
use serde::{Deserialize, Serialize};

use super::resolve::{named_color, paint_color, put_color, tidy_color, FILL, INK};
use super::WordView;
use crate::styles::PBDR;
use crate::{para_defaults, style_markup, word, StyleKind};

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
    /// Points between it and the text. Left out, it stays as it was, or is as Word puts one.
    pub space: Option<i64>,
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

pub(super) fn fill(shd: &Element, theme: Option<&Theme>) -> String {
    read_shading(shd).map_or_else(String::new, |c| named_color(shd, FILL, paint_color(theme, &c).rgb.hex()))
}

/// Lays `over`, a style's or a paragraph's `w:pPr`, on what's under it.
fn lay(under: &mut ParaFormat, over: &Element, theme: Option<&Theme>) {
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
    // In one order, wherever each comes from.
    let mut was = under.borders.take().unwrap_or_default();
    let sides = under.borders.get_or_insert_default();
    for name in SIDES {
        let old = was.iter().position(|s| s.side == name).map(|i| was.remove(i));
        let Some(e) = border(over, name) else {
            sides.extend(old);
            continue;
        };
        let line = val(e).unwrap_or("single");
        if !matches!(line, "none" | "nil") {
            let size = e.attr_ns(ns::W, "sz").and_then(|v| v.parse().ok()).unwrap_or(4);
            let color = side_color(e);
            let space = e.attr_ns(ns::W, "space").and_then(|v| v.parse().ok()).unwrap_or(0);
            sides.push(Side { side: name.into(), line: line.into(), size, color, space: Some(space) });
        }
    }
    if let Some(shd) = over.child(ns::W, "shd") {
        under.shading = Some(fill(shd, theme));
    }
}

/// The color of a border in a file.
pub(super) fn side_color(border: &Element) -> String {
    let hex = one_way(border.attr_ns(ns::W, "color").unwrap_or("auto"));
    if hex == "auto" {
        hex
    } else {
        named_color(border, INK, hex)
    }
}

/// A border's color, written one way.
fn one_way(c: &str) -> String {
    if c.is_empty() || c.eq_ignore_ascii_case("auto") {
        "auto".into()
    } else {
        tidy_color(c)
    }
}

/// Puts a border's color on it, just as `was` has it when that's the same.
pub(super) fn color_side(border: &mut Element, color: &str, was: Option<&Element>) {
    if let Some(was) = was.filter(|w| side_color(w) == one_way(color)) {
        for k in INK.iter().chain(&["color"]) {
            if let Some(v) = was.attr_ns(ns::W, k) {
                border.set_attr(ns::W, k, v);
            }
        }
        return;
    }
    put_color(border, "color", INK, &one_way(color));
}

/// Changes a paragraph's `w:pPr` to be as `want` says, from how it is `now`, over a style that's as `styled`
/// says.
fn change(ppr: &mut Element, want: &ParaFormat, now: &ParaFormat, styled: &ParaFormat) {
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
        let find = |of: &ParaFormat, side: &str| of.borders.iter().flatten().find(|b| b.side == side).cloned();
        for s in sides.iter().filter(|s| SIDES.contains(&s.side.as_str())) {
            let (was, styled) = (find(now, &s.side), find(styled, &s.side));
            let beside = matches!(s.side.as_str(), "left" | "right");
            let there = was.as_ref().or(styled.as_ref()).and_then(|b| b.space);
            let to = (!matches!(s.line.as_str(), "none" | "nil" | "")).then(|| Side {
                size: s.size.clamp(2, 96),
                color: one_way(&s.color),
                // Word's own distances, and as far as it goes.
                space: Some(s.space.or(there).unwrap_or(if beside { 4 } else { 1 }).clamp(0, 31)),
                ..s.clone()
            });
            if to == was {
                continue;
            }
            all.clear(ns::W, &[&s.side]);
            if beside {
                all.clear(ns::W, &[if s.side == "left" { "start" } else { "end" }]);
            }
            if to == styled {
                continue;
            }
            all.place(
                match to {
                    None => w(&s.side, "nil"),
                    Some(to) => {
                        let mut el = w(&s.side, &to.line).with_attr(ns::W, "sz", to.size.to_string()).with_attr(
                            ns::W,
                            "space",
                            to.space.unwrap_or(0).to_string(),
                        );
                        color_side(&mut el, &to.color, border(ppr, &s.side));
                        el
                    }
                },
                PBDR,
            );
        }
        if all.elements().next().is_some() {
            ppr.place(all, PPR);
        } else {
            ppr.clear(ns::W, &["pBdr"]);
        }
    }
    if let Some(color) = want.shading.as_ref().map(|c| tidy_color(c)).filter(|c| now.shading.as_deref().unwrap_or("") != c) {
        if styled.shading.as_deref().unwrap_or("") == color {
            ppr.clear(ns::W, &["shd"]);
        } else {
            let fill = if color.is_empty() { "auto" } else { &color };
            let mut shd = w("shd", "clear").with_attr(ns::W, "color", "auto");
            put_color(&mut shd, "fill", FILL, fill);
            ppr.place(shd, PPR);
        }
    }
}

/// How a paragraph is, in a style that's as `styled` says.
fn own_format(p: &Paragraph, styled: &ParaFormat, theme: Option<&Theme>) -> ParaFormat {
    let mut out = styled.clone();
    if let Some(ppr) = p.origin.get().and_then(|o| o.child(ns::W, "pPr")) {
        lay(&mut out, ppr, theme);
    }
    out.tabs.get_or_insert_default();
    out.borders.get_or_insert_default();
    out
}

impl WordView {
    /// What a paragraph's style and the document's defaults say, which `known` keeps for each style.
    fn styled_format<'a>(&self, p: &Paragraph, known: &'a mut Vec<(Option<String>, ParaFormat)>) -> &'a ParaFormat {
        let i = known.iter().position(|(id, _)| *id == p.props.style).unwrap_or_else(|| {
            known.push((p.props.style.clone(), self.style_format(p)));
            known.len() - 1
        });
        &known[i].1
    }

    fn style_format(&self, p: &Paragraph) -> ParaFormat {
        let mut out = ParaFormat::default();
        let Some(w) = word(&self.doc) else { return out };
        let theme = self.doc.theme.as_ref();
        if let Some(ppr) = para_defaults(&self.doc) {
            lay(&mut out, &ppr, theme);
        }
        let default = || w.styles.default_of(StyleKind::Paragraph).map(|s| s.id.as_str());
        for s in w.styles.chain(p.props.style.as_deref().or_else(default).unwrap_or_default()) {
            if let Some((_, el)) = style_markup(&self.doc, &s.id) {
                if let Some(ppr) = el.child(ns::W, "pPr") {
                    lay(&mut out, ppr, theme);
                }
            }
        }
        out
    }

    /// How the selected paragraphs are.
    pub fn para_format(&self) -> ParaFormat {
        let mut all: Option<ParaFormat> = None;
        let mut styles = Vec::new();
        // Enough of a long selection to tell.
        for p in self.selected_paras().iter().take(2000) {
            let mut one = own_format(p, self.styled_format(p, &mut styles), self.doc.theme.as_ref());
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
        let (mut styles, mut changed) = (Vec::new(), false);
        for p in &mut paras {
            let styled = self.styled_format(p, &mut styles);
            let now = own_format(p, styled, self.doc.theme.as_ref());
            let mut want = want.clone();
            if let Some(tabs) = &mut want.tabs {
                let own = now.tabs.iter().flatten().cloned();
                let new = tabs.clone();
                tabs.extend(own.filter(|t| !shared.contains(t) && !new.iter().any(|n| n.at == t.at)));
            }
            let was = p.origin.get().and_then(|o| o.child(ns::W, "pPr")).cloned().unwrap_or_else(|| Element::new(ns::W, "pPr"));
            let mut ppr = was.clone();
            change(&mut ppr, &want, &now, styled);
            // One that's so already stays as it was, and isn't a tracked change.
            if ppr.same_content(&was) {
                continue;
            }
            let mut root = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
            root.clear(ns::W, &["pPr"]);
            if ppr.elements().next().is_some() {
                root.children.insert(0, Node::Element(ppr));
            }
            p.origin = Origin::new(root);
            changed = true;
        }
        // Nor is it one to undo.
        if changed {
            self.put_selected(paras);
        }
    }
}

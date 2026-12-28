//! Formatting inside a cell: a word in bold, a footnote mark raised. Excel keeps such text as
//! runs, each with a font of its own that replaces the cell's.

use std::sync::Arc;

use office_core::model::{Baseline, Document, Run, RunProps, Strike, Value};
use office_core::units::FontSize;
use office_engine::measure::Measure;
use office_engine::para::{self, Ctx, ItemKind, ParaSpec, Styles};

use serde::{Deserialize, Serialize};

use super::commands::FormatPatch;
use super::fills;
use crate::styles::Dxf;
use crate::{CellFormat, Font};

/// How text looks, as the page has it while a cell is edited (`runs.ts`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextLook {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// In points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub strike: bool,
    /// `single` or `double`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<String>,
    /// `super` or `sub`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vert: Option<String>,
    /// As [`fills::say`] says it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextRun {
    pub text: String,
    /// Empty for one that looks as the cell does.
    pub look: TextLook,
}

/// How a cell's text looks, and its parts if they look different.
#[derive(Debug, Serialize)]
pub struct CellText {
    pub base: TextLook,
    /// What it says, if that's text and not a formula's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs: Option<Vec<TextRun>>,
}

fn look(doc: &Document, f: &Font) -> TextLook {
    TextLook {
        font: f.name.clone(),
        size: f.size,
        bold: f.bold,
        italic: f.italic,
        strike: f.strike,
        underline: f
            .underline
            .as_deref()
            .filter(|u| *u != "none")
            .map(|u| if u.starts_with("double") { "double" } else { "single" }.into()),
        vert: f.vert_align.as_deref().map(|v| v.trim_end_matches("script").into()),
        color: f.color.as_ref().map(|c| fills::say(doc, c)),
    }
}

pub(super) fn read(doc: &Document, cell: &Font, value: Option<&Value>) -> CellText {
    let run = |r: &Run| TextRun {
        text: r.text.clone(),
        look: if r.props.is_empty() { TextLook::default() } else { look(doc, &font(cell, &r.props)) },
    };
    let text = value.filter(|v| matches!(v, Value::Text(_) | Value::Rich(_))).map(Value::display);
    CellText {
        base: look(doc, cell),
        text,
        runs: if let Some(Value::Rich(runs)) = value { Some(runs.iter().map(run).collect()) } else { None },
    }
}

/// What the runs come to as a cell's value. `None` if no part looks different.
pub(super) fn value(runs: &[TextRun]) -> Option<Value> {
    let run = |r: &TextRun| {
        let l = &r.look;
        let props = RunProps {
            font: l.font.clone(),
            size: l.size.map(|s| FontSize::from_points(s.clamp(1.0, 409.0))),
            bold: l.bold.then_some(true),
            italic: l.italic.then_some(true),
            underline: l.underline.clone(),
            strike: l.strike.then_some(Strike::Single),
            color: l.color.as_deref().and_then(fills::picked),
            baseline: l.vert.as_ref().map(|v| if v == "super" { Baseline::Superscript } else { Baseline::Subscript }),
            ..Default::default()
        };
        Run { text: r.text.clone(), props, ..Default::default() }
    };
    runs.iter().any(|r| r.look != TextLook::default()).then(|| Value::Rich(runs.iter().map(run).collect()))
}

/// The font a run is in. One that says nothing is in the cell's (as text before the first
/// formatted part is). One that says anything says all of it: what it leaves out is off, or
/// automatic for the color.
fn font(cell: &Font, run: &RunProps) -> Font {
    if run.is_empty() {
        return cell.clone();
    }
    Font {
        name: run.font.clone().or_else(|| cell.name.clone()),
        size: run.size.map(FontSize::points).or(cell.size),
        bold: run.bold == Some(true),
        italic: run.italic == Some(true),
        underline: run.underline.clone(),
        strike: run.strike.is_some_and(|s| s != Strike::None),
        color: run.color.clone(),
        vert_align: run.baseline.map(|b| if b == Baseline::Superscript { "superscript" } else { "subscript" }.into()),
        scheme: None,
    }
}

/// The runs' styles, in a cell with this format and maybe a conditional one over it.
pub(super) fn styles(
    doc: &Document,
    styles: &mut Styles,
    measure: &mut Measure,
    cell: &CellFormat,
    look: Option<&Dxf>,
    runs: &[Run],
) -> Vec<para::StyleId> {
    let mut format = cell.clone();
    let mut style = |run: &Run| {
        format.font = font(&cell.font, &run.props);
        if let Some(look) = look {
            look.apply(&mut format);
        }
        super::style_of(doc, styles, measure, &format)
    };
    runs.iter().map(&mut style).collect()
}

/// A paragraph of `shown`, which has the runs' text in it, maybe with text of the number
/// format's around it (`_(@_)`). `styles` has one style for each run.
pub(super) fn para(shown: &str, runs: &[Run], styles: &[para::StyleId], cell: para::StyleId) -> ParaSpec {
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    let Some(before) = shown.find(&text) else { return ParaSpec::plain(shown, cell) };
    let mut spec = ParaSpec::plain("", cell);
    let after = (&shown[before + text.len()..], cell);
    let parts = runs.iter().zip(styles).map(|(r, &style)| (r.text.as_str(), style));
    for (text, style) in std::iter::once((&shown[..before], cell)).chain(parts).chain([after]) {
        let start = spec.text.len() as u32;
        spec.text.push_str(text);
        spec.items.extend(ParaSpec::plain(text, style).items.into_iter().map(|mut item| {
            item.start += start;
            item.end += start;
            item
        }));
    }
    spec
}

/// How wide a paragraph's longest line is, without wrapping.
pub(super) fn width(ctx: &mut Ctx, spec: &ParaSpec) -> f64 {
    let (mut widest, mut line) = (0.0f64, 0.0);
    for item in &spec.items {
        match item.kind {
            ItemKind::Text(style) | ItemKind::Tab(style) => {
                line += ctx.text_width(style, &spec.text[item.start as usize..item.end as usize]);
                widest = widest.max(line);
            }
            _ => line = 0.0,
        }
    }
    widest
}

/// The runs with their text changed to `text`: what's the same at the start and the end keeps its
/// formatting, and what's new between takes that of the character before it. `None` if most of
/// the text is new, which has only the cell's format, unless it was edited `in_place` and still has
/// parts that look different.
pub(super) fn with_text(runs: &[Run], text: &str, in_place: bool) -> Option<Arc<[Run]>> {
    let old: Vec<(char, usize)> = runs.iter().enumerate().flat_map(|(i, r)| r.text.chars().map(move |c| (c, i))).collect();
    let new: Vec<char> = text.chars().collect();
    let start = old.iter().zip(&new).take_while(|(a, b)| a.0 == **b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a.0 == **b).count();
    let rewritten = (start + end) * 2 < old.len();
    if new.is_empty() || rewritten && !in_place {
        return None;
    }
    let mut out: Vec<Run> = Vec::new();
    let mut from = usize::MAX;
    let first = old.first()?.1;
    for (i, &c) in new.iter().enumerate() {
        let run = match i {
            _ if i < start => old[i].1,
            _ if i >= new.len() - end => old[old.len() - (new.len() - i)].1,
            _ => start.checked_sub(1).map_or(first, |before| old[before].1),
        };
        if run != from {
            out.push(Run { text: String::new(), ..runs[run].clone() });
            from = run;
        }
        out.last_mut()?.text.push(c);
    }
    (!rewritten || out.len() > 1).then(|| out.into())
}

/// The runs with a change to the cell's font made to each of them too, as Excel does.
pub(super) fn format(runs: &[Run], patch: &FormatPatch) -> Arc<[Run]> {
    let change = |run: &Run| {
        let mut run = run.clone();
        if patch.whole.is_some() {
            run.props = RunProps::default();
        }
        // One that says nothing follows the cell.
        if run.props.is_empty() {
            return run;
        }
        let p = &mut run.props;
        if let Some(on) = patch.bold {
            p.bold = on.then_some(true);
        }
        if let Some(on) = patch.italic {
            p.italic = on.then_some(true);
        }
        if let Some(on) = patch.underline {
            p.underline = on.then(|| "single".into());
        }
        if let Some(on) = patch.strike {
            p.strike = on.then_some(Strike::Single);
        }
        if let Some(name) = &patch.font {
            p.font = Some(name.clone());
        }
        if let Some(size) = patch.size {
            p.size = Some(FontSize::from_points(size.clamp(1.0, 409.0)));
        }
        if let Some(c) = &patch.color {
            p.color = fills::picked(c);
        }
        run
    };
    runs.iter().map(change).collect()
}

#[cfg(test)]
mod tests {
    use office_core::model::{CellRef, Kind};

    use super::super::SheetsView;
    use super::*;

    fn raised(text: &str, vert: Option<&str>) -> TextRun {
        let look = vert.map(|v| TextLook {
            font: Some("Calibri".into()),
            size: Some(11.0),
            vert: Some(v.into()),
            color: Some("#ED7D31@accent2".into()),
            ..Default::default()
        });
        TextRun { text: text.into(), look: look.unwrap_or_default() }
    }

    #[test]
    fn parts_of_a_cells_text_go_in_and_come_back() {
        let a1 = CellRef::new(0, 0);
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, a1, "=1+1");
        let runs = vec![raised("1", None), raised("2", Some("super"))];
        v.set_runs(0, a1, &runs);
        assert_eq!((v.cell_info(0, a1).input.as_str(), v.cell_info(0, a1).align), ("12", None), "it's text, though it looks like a number");
        let mut again = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
        let read = again.cell_text(0, a1);
        assert_eq!((read.text.as_deref(), read.runs.unwrap()), (Some("12"), runs.clone()));
        // Without any that look different it's typed as ever, though those of the cell were.
        again.set_runs(0, a1, &[raised("12", None)]);
        assert_eq!(again.cell_text(0, a1).text, None);
        again.undo();
        assert_eq!(again.cell_text(0, a1).runs, Some(runs));
        v.undo();
        assert_eq!(v.cell_info(0, a1).input, "=1+1");
    }
}

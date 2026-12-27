//! Formatting inside a cell: a word in bold, a footnote mark raised. Excel keeps such text as
//! runs, each with a font of its own that replaces the cell's.

use std::sync::Arc;

use office_core::drawing::{Color, Rgb};
use office_core::model::{Baseline, Document, Run, RunProps, Strike};
use office_core::units::FontSize;
use office_engine::measure::Measure;
use office_engine::para::{self, Ctx, ItemKind, ParaSpec, Styles};

use super::commands::FormatPatch;
use crate::styles::Dxf;
use crate::{CellFormat, Font};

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
            p.color = Rgb::parse(c).map(Color::rgb);
        }
        run
    };
    runs.iter().map(change).collect()
}

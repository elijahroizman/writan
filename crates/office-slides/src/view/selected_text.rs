//! How the text that's selected looks, for the inspector: the words or cells being edited, or all the text in the
//! shapes picked. And the columns a shape's text is in.

use office_core::drawing::color::say;
use office_core::formats::dml::{read_para_props, read_run_props};
use office_core::model::{Baseline, Block, Frame, FrameContent, Inline, LineSpacing, Origin, Paragraph, RunProps, Slide};
use office_core::units::{Emu, FontSize};
use office_core::xml::{ns, Element};
use office_engine::pos::{self, Path};
use office_engine::text as run_text;
use serde_json::{json, Value};

use super::commands::{frame_blocks, frame_math_tag};
use super::elements::TextLook;
use super::painter::para_markup;
use super::text::{self, Paint, LINE_EM};
use super::SlidesView;

const POINT: f64 = 12_700.0;
/// The space between new columns: with none, as PowerPoint has it, their lines run into each other.
const GAP: i64 = 228_600;

pub(super) fn is_text(f: &Frame) -> bool {
    matches!(f.content, FrameContent::Shape { connector: false, .. } | FrameContent::Table { .. }) && frame_math_tag(f).is_none()
}

fn picked<'a>(frames: &'a [Frame], ids: Option<&[u32]>, out: &mut Vec<&'a Frame>) {
    for f in frames.iter().filter(|f| ids.is_none_or(|ids| ids.contains(&f.id))) {
        match &f.content {
            FrameContent::Group { frames } => picked(frames, None, out),
            _ if is_text(f) => out.push(f),
            _ => {}
        }
    }
}

/// Past this many paragraphs, what the rest look like isn't looked at: it's worked out again on every key.
const MOST: usize = 64;

/// The one look all of them have, with `null` for what isn't alike.
fn alike(mut looks: impl Iterator<Item = Value>) -> Option<Value> {
    let mut all = looks.next()?;
    for look in looks {
        let Value::Object(look) = look else { continue };
        for (key, value) in look {
            match all.get_mut(&key) {
                Some(now) if *now != value => *now = Value::Null,
                Some(_) => {}
                // A table has no columns.
                None => all[key] = value,
            }
        }
    }
    Some(all)
}

/// A paragraph of a frame's, by its place in the frame's text.
fn paragraph<'a>(f: &'a Frame, path: &Path) -> Option<&'a Paragraph> {
    match (&f.content, path.cell()) {
        (FrameContent::Shape { text: Some(body), .. }, _) => body.paragraphs.get(path.block() as usize),
        (FrameContent::Table { table }, Some((_, r, c))) => {
            match table.rows.get(r as usize)?.cells.get(c as usize)?.blocks.get(path.block() as usize)? {
                Block::Paragraph(p) => Some(p),
                _ => None,
            }
        }
        _ => None,
    }
}

impl SlidesView {
    /// How the selected text looks, as [`TextLook`] has it, with its paragraphs' spacing in points and its
    /// columns. What isn't alike in all of it is `null`.
    pub fn selected_text(&self) -> Option<Value> {
        let slide = self.shown()?;
        if let Some(e) = &self.sel.editing {
            let f = slide.frames.iter().find(|f| f.id == e.frame)?;
            let (from, to) = e.sel.ordered();
            let none = Paragraph::default();
            if e.sel.is_collapsed() {
                let p = paragraph(f, &from.path).unwrap_or(&none);
                let here =
                    Paragraph { content: run_text::run_at(p, from.offset).cloned().map(Inline::Text).into_iter().collect(), ..p.clone() };
                return self.text_now(slide, f, &here, &from.path);
            }
            let blocks = frame_blocks(f);
            let paths = pos::paras_between(&blocks, &from.path, &to.path);
            return alike(paths.iter().take(MOST).filter_map(|path| {
                let p = pos::para(&blocks, path)?;
                let start = if *path == from.path { from.offset } else { 0 };
                let end = if *path == to.path { to.offset } else { run_text::len(p) };
                self.text_now(slide, f, &Paragraph { content: run_text::slice(p, start, end), ..p.clone() }, path)
            }));
        }
        let mut frames = Vec::new();
        picked(&slide.frames, Some(&self.sel.frames), &mut frames);
        alike(
            frames
                .into_iter()
                .take(MOST)
                .flat_map(|f| {
                    let blocks = frame_blocks(f);
                    let mut paths = Vec::new();
                    let mut at = pos::story_start(&blocks).map(|p| p.path);
                    while let Some(path) = at.filter(|_| paths.len() < MOST) {
                        at = pos::next_para(&blocks, &path);
                        paths.push(path);
                    }
                    paths.into_iter().filter_map(|path| self.text_now(slide, f, pos::para(&blocks, &path)?, &path)).collect::<Vec<_>>()
                })
                .take(MOST),
        )
    }

    /// How a paragraph's text looks, or what's typed in it next when there's a caret.
    fn text_now(&self, slide: &Slide, f: &Frame, p: &Paragraph, path: &Path) -> Option<Value> {
        let cell = path.cell().map(|(_, r, c)| (r, c));
        let (under, para_under) = self.under(slide, f, p, cell);
        let under = read_run_props(&under);
        let paint = Paint::new(&self.doc, slide);
        let next = self.pending.as_ref().filter(|_| self.sel.editing.is_some());
        let mark = p.mark.as_deref().cloned().unwrap_or_default();
        let mut own: Vec<&RunProps> = next.map_or_else(|| p.runs().map(|r| &r.props).collect(), |next| vec![next]);
        if own.is_empty() {
            own.push(&mark);
        }
        own.dedup();
        let looks: Vec<_> = own
            .into_iter()
            .map(|own| {
                let mut run = under.clone();
                run.overlay(own);
                run.font = run.font.map(|font| paint.theme().and_then(|t| t.font(&font)).map_or(font, str::to_string));
                run
            })
            .collect();
        let (para, mut props) = (para_markup(p), read_para_props(&para_under));
        props.overlay(&p.props);
        // A share of a line comes to so many points.
        let line = looks[0].size.unwrap_or(FontSize::from_points(18.0)).points() * LINE_EM;
        let space = |name: &str| {
            let said = [&para, &para_under].into_iter().find_map(|el| el.child(ns::A, name));
            let of = |unit: &str| said?.child(ns::A, unit)?.attr("val")?.parse::<f64>().ok();
            let points = of("spcPts").map(|v| v / 100.0).or_else(|| Some(of("spcPct")? / 100_000.0 * line));
            (points.unwrap_or(0.0) * 10.0).round() / 10.0
        };
        let mut look = alike(looks.iter().map(|run| {
            let mut look = json!(TextLook::of(&paint, run, run.color.as_ref(), props.align));
            look["script"] = json!(match run.baseline {
                Some(Baseline::Superscript) => "super",
                Some(Baseline::Subscript) => "sub",
                None => "none",
            });
            look["highlight"] = json!(run.highlight.as_ref().map_or_else(|| "none".into(), |c| say(c, paint.color(c))));
            look
        }))?;
        look["lineSpacing"] = match props.line_spacing {
            Some(LineSpacing::Exactly(e) | LineSpacing::AtLeast(e)) => json!(format!("{} pt", (e.points() * 10.0).round() / 10.0)),
            Some(LineSpacing::Multiple(m)) => json!((m.fraction() * 100.0).round() / 100.0),
            None => json!(1.0),
        };
        look["level"] = json!(p.props.level.unwrap_or(0));
        look["spaceBefore"] = json!(space("spcBef"));
        look["spaceAfter"] = json!(space("spcAft"));
        if cell.is_none() {
            let body = text::cascade(&self.doc, &self.art, slide, f).body();
            look["columns"] = json!(body.columns);
            look["columnGap"] = json!((body.column_gap * 72.0 / 96.0 * 10.0).round() / 10.0);
        }
        Some(look)
    }

    /// Puts the text of the selected shapes in columns, with a gap between them in points.
    pub fn set_columns(&mut self, count: Option<usize>, gap: Option<f64>) {
        let Some(slide) = self.shown().cloned() else { return };
        let mut after = slide.clone();
        let ids = self.sel.frames.clone();
        for f in after.frames.iter_mut().filter(|f| ids.contains(&f.id)) {
            self.columns_in(&slide, f, count, gap);
        }
        self.change_slide(self.sel.active, None, |s| *s = after);
    }

    fn columns_in(&self, slide: &Slide, f: &mut Frame, count: Option<usize>, gap: Option<f64>) {
        if let FrameContent::Group { frames } = &mut f.content {
            return frames.iter_mut().for_each(|f| self.columns_in(slide, f, count, gap));
        }
        if !is_text(f) {
            return;
        }
        let now = text::cascade(&self.doc, &self.art, slide, f).body();
        let FrameContent::Shape { text, .. } = &mut f.content else { return };
        let body = text.get_or_insert_with(Default::default);
        let mut origin = body.origin.get().cloned().unwrap_or_else(|| {
            Element::new(ns::P, "txBody").with_child(Element::new(ns::A, "bodyPr")).with_child(Element::new(ns::A, "lstStyle"))
        });
        let pr = origin.child_or_insert(ns::A, "bodyPr");
        if let Some(count) = count {
            pr.set_attr("", "numCol", count.clamp(1, 16).to_string());
            // Text that doesn't wrap is in one column whatever this says.
            if count > 1 && !now.wrap {
                pr.set_attr("", "wrap", "square");
            }
        }
        let gap = gap
            .map(|points| Emu((points.clamp(0.0, 1584.0) * POINT).round() as i64))
            .or((now.column_gap == 0.0 && count > Some(1)).then_some(Emu(GAP)));
        if let Some(gap) = gap {
            pr.set_attr("", "spcCol", gap.0.to_string());
        }
        body.origin = Origin::new(origin);
    }
}

#[cfg(test)]
#[path = "selected_text_tests.rs"]
mod tests;

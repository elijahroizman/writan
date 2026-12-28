//! How the text that's selected looks, for the inspector: the words or cells being edited, or all the text in the
//! shapes picked. And the columns a shape's text is in.

use office_core::drawing::look::say;
use office_core::formats::dml::{read_para_props, read_run_props};
use office_core::model::{Baseline, Frame, FrameContent, LineSpacing, Origin, Paragraph, Slide};
use office_core::units::{Emu, FontSize};
use office_core::xml::{ns, Element};
use office_engine::{pos, text as run_text};
use serde_json::{json, Value};

use super::commands::{frame_blocks, frame_math_tag};
use super::elements::TextLook;
use super::painter::{mark_markup, para_markup, run_markup};
use super::text::{self, Paint, LINE_EM};
use super::SlidesView;

const POINT: f64 = 12_700.0;
/// The space between new columns: with none, as PowerPoint has it, their lines run into each other.
const GAP: i64 = 228_600;

fn is_text(f: &Frame) -> bool {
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

impl SlidesView {
    /// How the selected text looks, as [`TextLook`] has it, with its paragraph's spacing in points and its
    /// columns. What isn't alike in all the shapes picked is `null`.
    pub fn selected_text(&self) -> Option<Value> {
        let slide = self.shown()?;
        if let Some(e) = &self.sel.editing {
            let f = slide.frames.iter().find(|f| f.id == e.frame)?;
            let (from, _) = e.sel.ordered();
            let at = from.offset + u32::from(!e.sel.is_collapsed());
            return Some(self.text_now(slide, f, pos::para(&frame_blocks(f), &from.path)?, at, from.path.cell().map(|(_, r, c)| (r, c))));
        }
        let mut frames = Vec::new();
        picked(&slide.frames, Some(&self.sel.frames), &mut frames);
        let mut looks = frames.into_iter().filter_map(|f| {
            let blocks = frame_blocks(f);
            let start = pos::story_start(&blocks)?;
            Some(self.text_now(slide, f, pos::para(&blocks, &start.path)?, 0, start.path.cell().map(|(_, r, c)| (r, c))))
        });
        let mut all = looks.next()?;
        for look in looks {
            for (key, value) in all.as_object_mut()? {
                if look[key.as_str()] != *value {
                    *value = Value::Null;
                }
            }
        }
        Some(all)
    }

    fn text_now(&self, slide: &Slide, f: &Frame, p: &Paragraph, at: u32, cell: Option<(u32, u32)>) -> Value {
        let (under, para_under) = self.under(slide, f, p, cell);
        let own = self.pending.clone().filter(|_| self.sel.editing.is_some());
        let own = own.unwrap_or_else(|| read_run_props(&run_text::run_at(p, at).map_or_else(|| mark_markup(p), run_markup)));
        let mut run = read_run_props(&under);
        run.overlay(&own);
        let paint = Paint::new(&self.doc, slide);
        run.font = run.font.map(|font| paint.theme().and_then(|t| t.font(&font)).map_or(font, str::to_string));
        let (para, mut props) = (para_markup(p), read_para_props(&para_under));
        props.overlay(&p.props);
        // A share of a line comes to so many points.
        let line = run.size.unwrap_or(FontSize::from_points(18.0)).points() * LINE_EM;
        let space = |name: &str| {
            let said = [&para, &para_under].into_iter().find_map(|el| el.child(ns::A, name));
            let of = |unit: &str| said?.child(ns::A, unit)?.attr("val")?.parse::<f64>().ok();
            let points = of("spcPts").map(|v| v / 100.0).or_else(|| Some(of("spcPct")? / 100_000.0 * line));
            (points.unwrap_or(0.0) * 10.0).round() / 10.0
        };
        let mut look = json!(TextLook::of(&paint, &run, run.color.as_ref(), props.align));
        look["lineSpacing"] = match props.line_spacing {
            Some(LineSpacing::Exactly(e) | LineSpacing::AtLeast(e)) => json!(format!("{} pt", (e.points() * 10.0).round() / 10.0)),
            Some(LineSpacing::Multiple(m)) => json!((m.fraction() * 100.0).round() / 100.0),
            None => json!(1.0),
        };
        look["spaceBefore"] = json!(space("spcBef"));
        look["spaceAfter"] = json!(space("spcAft"));
        look["script"] = json!(match run.baseline {
            Some(Baseline::Superscript) => "super",
            Some(Baseline::Subscript) => "sub",
            None => "none",
        });
        look["highlight"] = json!(run.highlight.as_ref().map(|c| say(c, paint.color(c))));
        if cell.is_none() {
            let body = text::cascade(&self.doc, &self.art, slide, f).body();
            look["columns"] = json!(body.columns);
            look["columnGap"] = json!((body.column_gap * 72.0 / 96.0 * 10.0).round() / 10.0);
        }
        look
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
        let none = text::cascade(&self.doc, &self.art, slide, f).body().column_gap == 0.0;
        let FrameContent::Shape { text, .. } = &mut f.content else { return };
        let body = text.get_or_insert_with(Default::default);
        let mut origin = body.origin.get().cloned().unwrap_or_else(|| {
            Element::new(ns::P, "txBody").with_child(Element::new(ns::A, "bodyPr")).with_child(Element::new(ns::A, "lstStyle"))
        });
        let pr = origin.child_or_insert(ns::A, "bodyPr");
        if let Some(count) = count {
            pr.set_attr("", "numCol", count.clamp(1, 16).to_string());
        }
        let gap =
            gap.map(|points| Emu((points.clamp(0.0, 1584.0) * POINT).round() as i64)).or((none && count > Some(1)).then_some(Emu(GAP)));
        if let Some(gap) = gap {
            pr.set_attr("", "spcCol", gap.0.to_string());
        }
        body.origin = Origin::new(origin);
    }
}

#[cfg(test)]
#[path = "selected_text_tests.rs"]
mod tests;

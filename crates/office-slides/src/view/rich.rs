//! Text copied and pasted with its formatting. Between slides it goes as what the text says itself, so that the rest follows the
//! box it's put in, as in PowerPoint. In a new box there's nothing to follow, so it's put in as it looked. Other documents and
//! apps get and give [`office_engine::rich`].

use office_core::formats::dml::{read_para_props, read_run_props, PPR};
use office_core::model::{Block, Frame, FrameContent, Inline, Origin, Paragraph, Run, Slide};
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node};
use office_engine::collab::{send_content, take_content};
use office_engine::edit::{self, Edit};
use office_engine::measure::Measurer;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::rich::{RichList, RichPara, RichRun};
use office_engine::text;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::commands::{delete_text, frame_blocks, frame_math_tag, set_bullet};
use super::painter::para_markup;
use super::placeholder::merged;
use super::text::Paint;
use super::SlidesView;

/// What marks a paragraph as one of a list, or not.
const MARKS: [&str; 4] = ["buNone", "buChar", "buAutoNum", "buBlip"];
/// How much further in each level of a list is.
const STEP: i64 = 457_200;

/// Copied text, as each place it can go needs it.
#[derive(Serialize)]
pub struct Copied {
    rich: Vec<RichPara>,
    text: Value,
}

#[derive(Default, Serialize, Deserialize)]
struct OnSlide {
    /// What it says itself.
    own: Vec<Paragraph>,
    /// With what it got from its box and layout written out.
    look: Vec<Paragraph>,
}

impl SlidesView {
    /// The selected text, or all of it in the shapes picked.
    pub fn copy_rich(&self) -> Option<Copied> {
        let slide = self.shown()?;
        let (mut on, mut rich) = (OnSlide::default(), Vec::new());
        if let Some(e) = &self.sel.editing {
            let f = slide.frames.iter().find(|f| f.id == e.frame)?;
            let blocks = frame_blocks(f);
            let (from, to) = e.sel.ordered();
            let cells = pos::cells_between(&blocks, &e.sel.anchor.path, &e.sel.focus.path);
            let within = |path: &Path| match (&cells, path.cell()) {
                (Some([a, b]), Some((_, r, c))) => (a.1..=b.1).contains(&(r as usize)) && (a.2..=b.2).contains(&(c as usize)),
                _ => true,
            };
            let paths = pos::paras_between(&blocks, &from.path, &to.path).into_iter().filter(within);
            self.take(
                slide,
                f,
                &blocks,
                paths,
                |path, p| match cells {
                    Some(_) => (0, text::len(p)),
                    None => (if *path == from.path { from.offset } else { 0 }, if *path == to.path { to.offset } else { text::len(p) }),
                },
                (&mut on, &mut rich),
            );
        } else {
            for f in slide.frames.iter().filter(|f| self.sel.frames.contains(&f.id)) {
                self.take_frame(slide, f, (&mut on, &mut rich));
            }
        }
        if rich.iter().all(|p| p.runs.is_empty()) {
            return None;
        }
        Some(Copied { rich, text: json!({ "own": send_content(&(), &on.own), "look": send_content(&(), &on.look) }) })
    }

    fn take_frame(&self, slide: &Slide, f: &Frame, out: (&mut OnSlide, &mut Vec<RichPara>)) {
        let (on, rich) = out;
        if let FrameContent::Group { frames } = &f.content {
            return frames.iter().for_each(|f| self.take_frame(slide, f, (&mut *on, &mut *rich)));
        }
        if frame_math_tag(f).is_some() {
            return;
        }
        let blocks = frame_blocks(f);
        let Some((start, end)) = pos::story_start(&blocks).zip(pos::story_end(&blocks)) else { return };
        let paths = pos::paras_between(&blocks, &start.path, &end.path).into_iter();
        self.take(slide, f, &blocks, paths, |_, p| (0, text::len(p)), (on, rich));
    }

    /// Adds the paragraphs at `paths`, of each the part `range` gives. The cells of a table's row become one, with tabs between
    /// them, as in the plain text.
    fn take(
        &self,
        slide: &Slide,
        f: &Frame,
        blocks: &[Block],
        paths: impl Iterator<Item = Path>,
        range: impl Fn(&Path, &Paragraph) -> (u32, u32),
        (on, rich): (&mut OnSlide, &mut Vec<RichPara>),
    ) {
        let paint = Paint::new(&self.doc, slide);
        let mut before: Option<Path> = None;
        for path in paths {
            let Some(p) = pos::para(blocks, &path) else { continue };
            let (from, to) = range(&path, p);
            let mut own = Paragraph { content: text::slice(p, from, to), ..p.clone() };
            crate::drop_part_refs(&mut own);
            let look = self.look_of(slide, f, &own, &path);
            let mut plain = rich_of(&paint, &look);
            let row = |path: &Path| path.cell().map(|(t, r, _)| (t, r));
            if before.as_ref().is_some_and(|b| row(&path).is_some() && row(b) == row(&path)) {
                let same = before.as_ref().is_some_and(|b| b.cell() == path.cell());
                let between = if same { "\n" } else { "\t" };
                for (list, next) in [(&mut on.own, own), (&mut on.look, look)] {
                    if let Some(last) = list.last_mut() {
                        last.content.push(Inline::Text(Run::new(between)));
                        last.content.extend(next.content);
                    }
                }
                if let Some(last) = rich.last_mut() {
                    last.push(RichRun { text: between.into(), ..Default::default() });
                    plain.runs.into_iter().for_each(|r| last.push(r));
                }
            } else {
                on.own.push(own);
                on.look.push(look);
                rich.push(std::mem::take(&mut plain));
            }
            before = Some(path);
        }
    }

    /// A paragraph with what it gets from around it written out: its bullet, spacing, size and font. A shape's own ink stays with
    /// the shape, as it's for what the shape is filled with.
    fn look_of(&self, slide: &Slide, f: &Frame, p: &Paragraph, path: &Path) -> Paragraph {
        let (run, para) = self.under(slide, f, p, path.cell().map(|(_, r, c)| (r, c)));
        let mut under = read_run_props(&run);
        if f.placeholder.is_none() {
            under.color = None;
        }
        let mut p = p.clone();
        let mut own = para_markup(&p);
        own.clear(ns::A, &["defRPr"]);
        let mut all = merged("pPr", [&para, &own], PPR);
        all.remove_attr("", "lvl");
        p.props = office_core::model::ParaProps { level: p.props.level, ..read_para_props(&all) };
        let mut origin = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::A, "p"));
        origin.remove_children(ns::A, "pPr");
        origin.children.insert(0, Node::Element(all));
        p.origin = Origin::new(origin);
        for r in p.runs_mut() {
            let own = std::mem::replace(&mut r.props, under.clone());
            r.props.overlay(&own);
        }
        p
    }

    /// Pastes text with its formatting where [`Self::paste_text`] puts it. `text` is from [`Self::copy_rich`], when it was copied
    /// from a slide.
    pub fn paste_rich(&mut self, host: &mut dyn Measurer, rich: &[RichPara], text: Option<&Value>) {
        let part = |name: &str| take_content::<(), Vec<Paragraph>>(&(), text?.get(name)?).filter(|p| !p.is_empty());
        let from_slide = part("own").zip(part("look"));
        let (own, look) = from_slide.unwrap_or_else(|| {
            let paragraphs: Vec<Paragraph> = rich.iter().map(paragraph_of).collect();
            (paragraphs.clone(), paragraphs)
        });
        if own.is_empty() {
            return;
        }
        self.paste_with(host, &mut |v, new| {
            let paragraphs = if new { look.clone() } else { own.clone() };
            v.pending = None;
            v.edit_text(None, |blocks, sel| insert_paragraphs(blocks, sel, paragraphs));
        });
    }
}

/// What a paragraph that says all of its look comes to in another document.
fn rich_of(paint: &Paint, p: &Paragraph) -> RichPara {
    let mut out = RichPara::default();
    out.set_align(p.props.align);
    let mark = p.origin.get().and_then(|o| o.child(ns::A, "pPr")).and_then(|pr| pr.elements().find(|e| MARKS.contains(&e.local.as_str())));
    let numbered = mark.is_some_and(|m| m.is(ns::A, "buAutoNum"));
    out.list = mark.filter(|m| !m.is(ns::A, "buNone")).map(|_| RichList { numbered, level: p.props.level.unwrap_or(0).min(8) });
    for r in p.runs() {
        let mut run = RichRun::of(r.text.clone(), &r.props, r.link.as_deref(), &|c| paint.color(c).rgb.hex());
        run.font = run.font.map(|f| paint.theme().and_then(|t| t.font(&f)).map_or(f, str::to_string));
        out.push(run);
    }
    out
}

/// A paragraph from another document or app, with its list as a slide has it.
fn paragraph_of(rich: &RichPara) -> Paragraph {
    let mut p = rich.to_paragraph();
    let Some(list) = rich.list else { return p };
    set_bullet(&mut p, Some(list.numbered));
    let deeper = Emu(STEP * i64::from(list.level.min(8)));
    if let Some(start) = &mut p.props.indent_start {
        start.0 += deeper.0;
    }
    p
}

/// Puts paragraphs over what's selected: the first goes on the line that's there and the last takes what comes after it. A line
/// with nothing on it becomes the pasted paragraph, list and all.
fn insert_paragraphs(blocks: &mut Vec<Block>, sel: &Selection, mut paragraphs: Vec<Paragraph>) -> Edit {
    let mut e = delete_text(blocks, sel);
    let at = e.selection.as_ref().map_or_else(|| sel.focus.clone(), |s| s.focus.clone());
    let Some(p) = pos::para(blocks, &at.path) else { return e };
    let (head, tail) = text::split(p, at.offset);
    let (before, after) = (text::len(&head) > 0, text::len(&tail) > 0);
    let Some(mut last) = paragraphs.pop() else { return e };
    let alone = paragraphs.is_empty();
    let mut offset = text::len(&last);
    // What the line's own paragraph says stays when there's text of it left.
    let dressed = |like: &Paragraph, content: Vec<Inline>| Paragraph { content, ..like.clone() };
    if after && !(alone && before) {
        last = dressed(&tail, last.content);
    }
    if alone && before {
        offset += text::len(&head);
        last = dressed(&head, [head.content.clone(), last.content].concat());
    }
    last.content.extend(tail.content.iter().cloned());
    if last.mark.is_none() {
        last.mark.clone_from(&tail.mark);
    }
    if let Some(first) = paragraphs.first_mut().filter(|_| before) {
        *first = dressed(&head, [head.content.clone(), std::mem::take(&mut first.content)].concat());
    }
    let n = paragraphs.len() as u32;
    let all = paragraphs.into_iter().chain([last]).map(Block::Paragraph).collect();
    edit::push(&mut e.splices, edit::replace(blocks, at.path.container(), at.path.block(), 1, all));
    e.selection = Some(Selection::caret(Pos::new(at.path.sibling(at.path.block() + n), offset)));
    e
}

#[cfg(test)]
#[path = "rich_tests.rs"]
mod tests;

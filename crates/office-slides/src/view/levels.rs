//! A paragraph's level in its list: Tab at the start of one, and the inspector's buttons.

use office_core::formats::dml::read_para_props;
use office_core::model::{Frame, FrameContent, Origin, Paragraph, Slide};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::pos::{self, Path};
use office_engine::text;

use super::commands::{for_each_paragraph, frame_blocks, with_frame_blocks};
use super::selected_text::is_text;
use super::text::{cascade, LVL_NAMES};
use super::SlidesView;

/// How much further in a level is where nothing the text inherits says.
const STEP: i64 = 457_200;

const MARKS: [&str; 4] = ["buNone", "buChar", "buAutoNum", "buBlip"];

/// The bullet or number markup gives, or the `a:buNone` that takes it away.
fn mark(ppr: &Element) -> Option<&Element> {
    ppr.elements().find(|e| MARKS.contains(&e.local.as_str()))
}

fn own_mark(p: &Paragraph) -> Option<&Element> {
    mark(p.origin.get()?.child(ns::A, "pPr")?)
}

fn shows(mark: Option<&Element>) -> bool {
    mark.is_some_and(|m| m.local != "buNone")
}

/// Takes a paragraph's own bullet and where it's put off it.
fn as_inherited(p: &mut Paragraph) {
    if let Some(mut el) = p.origin.get().cloned() {
        if let Some(ppr) = el.child_mut(ns::A, "pPr") {
            ppr.clear(ns::A, &MARKS);
            ppr.clear(ns::A, &["buFont"]);
        }
        p.origin = Origin::new(el);
    }
    (p.props.indent_start, p.props.indent_first_line) = (None, None);
}

impl SlidesView {
    /// The list styles a frame's paragraphs inherit, least specific first. A table's have none.
    fn lists<'a>(&'a self, slide: &Slide, f: &'a Frame) -> Vec<&'a Element> {
        match f.content {
            FrameContent::Table { .. } => Vec::new(),
            _ => cascade(&self.doc, &self.art, slide, f).lists,
        }
    }

    /// Tab at the start of a list's paragraph, or with whole ones selected: moves them a level in, or out with `shift`.
    /// False when that isn't where the caret is.
    pub(super) fn tab_level(&mut self, shift: bool) -> bool {
        let Some((slide, e)) = self.shown().zip(self.sel.editing.as_ref()) else { return false };
        let Some(f) = slide.frames.iter().find(|f| f.id == e.frame) else { return false };
        let blocks = frame_blocks(f);
        let (from, to) = e.sel.ordered();
        let paths = pos::paras_between(&blocks, &from.path, &to.path);
        let len = pos::para(&blocks, &to.path).map_or(0, text::len);
        if paths.len() < 2 && (from.offset > 0 || !(e.sel.is_collapsed() || to.offset == len)) {
            return false;
        }
        // Text in a placeholder with bullets at some levels is in a list at the others too.
        let lists = self.lists(slide, f);
        let inherits = LVL_NAMES.iter().any(|name| shows(lists.iter().rev().find_map(|l| mark(l.child(ns::A, name)?))));
        let listed = inherits || paths.iter().filter_map(|path| pos::para(&blocks, path)).any(|p| shows(own_mark(p)));
        if listed {
            self.change_level(if shift { -1 } else { 1 });
        }
        listed
    }

    /// Moves the paragraphs being edited, or all in the selected shapes, `by` levels in, or out if it's less than 0.
    pub fn change_level(&mut self, by: i8) {
        let Some(slide) = self.shown() else { return };
        let mut after = slide.clone();
        match &self.sel.editing {
            Some(e) => {
                let Some(f) = after.frames.iter_mut().find(|f| f.id == e.frame) else { return };
                let (from, to) = e.sel.ordered();
                let paths = pos::paras_between(&frame_blocks(f), &from.path, &to.path);
                self.level_in(slide, f, by, Some(&paths));
            }
            None => {
                for f in after.frames.iter_mut().filter(|f| self.sel.frames.contains(&f.id)) {
                    self.level_in(slide, f, by, None);
                }
            }
        }
        self.change_slide(self.sel.active, None, |s| *s = after);
    }

    fn level_in(&self, slide: &Slide, f: &mut Frame, by: i8, paths: Option<&[Path]>) {
        if let FrameContent::Group { frames } = &mut f.content {
            return frames.iter_mut().for_each(|f| self.level_in(slide, f, by, paths));
        }
        if !is_text(f) {
            return;
        }
        let lists = self.lists(slide, f);
        let start = |name: &&str| lists.iter().rev().find_map(|l| read_para_props(l.child(ns::A, name)?).indent_start);
        let starts = LVL_NAMES.each_ref().map(|name| start(name).unwrap_or_default().0);
        let marks = LVL_NAMES.each_ref().map(|name| lists.iter().rev().find_map(|l| mark(l.child(ns::A, name)?)).cloned());
        let mut change = |p: &mut Paragraph| {
            let was = p.props.level.unwrap_or(0).min(8);
            let now = was.saturating_add_signed(by).min(8);
            if now == was {
                return;
            }
            p.props.level = (now > 0).then_some(now);
            // A bullet that's its level's anyway changes with the level.
            let char = |m: Option<&Element>| m.and_then(|m| m.attr("char")).map(str::to_string);
            let [before, after] = [was, now].map(|l| marks[l as usize].as_ref());
            if shows(after) && char(own_mark(p)).is_some_and(|c| char(before) == Some(c)) {
                as_inherited(p);
            }
            let step = starts[now as usize] - starts[was as usize];
            // It goes where its level is, unless it says itself where it starts. Then it moves as far as the levels are
            // apart, and so it does where they aren't.
            if p.props.indent_start.is_some() || step == 0 {
                let at = p.props.indent_start.map_or(starts[was as usize], |e| e.0);
                let by = if step == 0 { STEP * (i64::from(now) - i64::from(was)) } else { step };
                // Not with its bullet out of the box.
                let least = p.props.indent_first_line.map_or(0, |e| (-e.0).max(0));
                p.props.indent_start = Some(Emu((at + by).max(least)));
            }
        };
        match paths {
            Some(paths) => with_frame_blocks(f, |blocks| {
                for path in paths {
                    pos::para_mut(blocks, path).into_iter().for_each(&mut change);
                }
            }),
            None => for_each_paragraph(f, &mut change),
        }
    }
}

#[cfg(test)]
mod tests {
    use office_engine::measure::FixedMeasurer;
    use office_engine::pos::{Pos, Selection};

    use super::super::tests::{deck, slide_xml, themed};
    use super::*;

    fn at(v: &mut SlidesView, from: (u32, u32), to: (u32, u32)) {
        let pos = |(p, o)| Pos::new(Path::top(p), o);
        v.set_text_sel(Selection { anchor: pos(from), focus: pos(to) });
    }

    fn paras(v: &SlidesView, id: u32) -> Vec<(Option<u8>, Option<i64>, String)> {
        let all = v.frame(id).unwrap().paragraphs();
        all.iter().map(|p| (p.props.level, p.props.indent_start.map(|e| e.0), p.plain_text())).collect()
    }

    #[test]
    fn tab_moves_a_placeholders_paragraphs_to_the_layouts_levels() {
        let mut m = FixedMeasurer::default();
        let mut v = themed();
        v.set_active(1);
        let body = v.slides()[1].frames.iter().find(|f| f.paragraphs().len() > 2).unwrap().id;
        v.begin_edit(&mut m, body, None);
        at(&mut v, (1, 0), (1, 0));
        let before = paras(&v, body);
        v.tab(false);
        // The layout says where it starts and what its bullet is.
        assert_eq!(paras(&v, body)[1], (Some(1), None, before[1].2.clone()));
        assert_eq!(paras(&v, body)[2], before[2]);
        let bullets = |v: &mut SlidesView| {
            let items = v.paint(&mut FixedMeasurer::default(), 1).items;
            office_engine::display::texts(&items).into_iter().filter(|t| t.chars().count() == 1).collect::<String>()
        };
        assert_eq!(bullets(&mut v), "•–•");
        v.tab(true);
        v.tab(true);
        assert_eq!(bullets(&mut v), "•••");
        assert_eq!(paras(&v, body)[1].0, None);
        (0..2).for_each(|_| assert!(v.undo()));
        assert_eq!(paras(&v, body), before);
        // Whole paragraphs that are selected move together, and as far as there are levels.
        at(&mut v, (0, 2), (1, 1));
        (0..12).for_each(|_| v.tab(false));
        assert_eq!(paras(&v, body).iter().map(|p| p.0).collect::<Vec<_>>()[..3], [Some(8), Some(8), None]);
        assert_eq!(paras(&v, body)[0].2, before[0].2);
        (0..8).for_each(|_| assert!(v.undo()));
        assert_eq!(paras(&v, body), before);
        // Anywhere else in the text, it's a tab.
        at(&mut v, (1, 2), (1, 2));
        v.tab(false);
        assert!(paras(&v, body)[1].2[2..].starts_with('\t'));
    }

    #[test]
    fn a_text_boxs_own_list_moves_by_as_much() {
        let mut m = FixedMeasurer::default();
        let mut v = SlidesView::open(&deck(&[&["One"]])).unwrap();
        v.begin_edit(&mut m, 2, None);
        at(&mut v, (0, 0), (0, 0));
        v.tab(false);
        assert_eq!(paras(&v, 2)[0].2, "\tOne", "no list");
        v.undo();
        v.toggle_bullets("bullet");
        at(&mut v, (0, 0), (0, 0));
        let flat = paras(&v, 2);
        v.tab(false);
        assert_eq!(paras(&v, 2), [(Some(1), Some(342_900 + STEP), "One".to_string())]);
        assert!(slide_xml(&v.save().unwrap(), 0).contains(r#"lvl="1""#));
        v.tab(true);
        assert_eq!(paras(&v, 2), flat);
        v.end_edit();
        v.select_frames(vec![2]);
        v.change_level(1);
        assert_eq!(v.selected_text().unwrap()["level"], 1);
    }
}

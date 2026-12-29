//! Text on its way between a Word document and a slide or another app, with its look worked out ([`office_engine::rich`]).
//! Between Word documents it's copied as Word's own content.

use office_core::model::{Block, Inline, Paragraph, Run, RunProps};
use office_core::units::FontSize;
use office_engine::pos;
use office_engine::rich::{RichList, RichPara, RichRun};
use office_engine::text;

use super::{resolve, StoryId, WordView};
use crate::{word, ListKind};

/// The most paragraphs that are copied with their look: working it out for a whole book would hold up a copy that goes
/// back into Word.
const MOST: usize = 2000;

impl WordView {
    /// The selected text with how it looks. None of it when it's a drawing that's selected, or too much.
    pub fn copy_rich(&self) -> Vec<RichPara> {
        if self.sel.is_collapsed() || self.selected_drawing().is_some() || self.selected_image().is_some() {
            return Vec::new();
        }
        let blocks = self.blocks(self.story);
        let (from, to) = self.sel.ordered();
        let paths = pos::paras_between(blocks, &from.path, &to.path);
        if paths.len() > MOST {
            return Vec::new();
        }
        let cells = self.cells_selected().map(|(_, cells)| cells);
        let mut out: Vec<RichPara> = Vec::new();
        let mut before: Option<pos::Path> = None;
        for path in paths {
            let Some(p) = pos::para(blocks, &path) else { continue };
            let within = |(rows, cols): ((usize, usize), (usize, usize)), r: u32, c: u32| {
                (rows.0..=rows.1).contains(&(r as usize)) && (cols.0..=cols.1).contains(&(c as usize))
            };
            if let (Some([rows, cols]), Some((_, r, c))) = (cells, path.cell()) {
                if !within((rows, cols), r, c) {
                    continue;
                }
            }
            let start = if path == from.path && cells.is_none() { from.offset } else { 0 };
            let end = if path == to.path && cells.is_none() { to.offset } else { text::len(p) };
            let rich = self.rich_of(blocks, &path, p, (start, end));
            // The cells of a row become one paragraph with tabs between them, as in the plain text.
            let row = |path: &pos::Path| path.cell().map(|(t, r, _)| (path.0.len(), t, r));
            match (before.as_ref().filter(|b| row(b).is_some() && row(b) == row(&path)), out.last_mut()) {
                (Some(b), Some(last)) => {
                    let between = if b.cell() == path.cell() { "\n" } else { "\t" };
                    last.push(RichRun { text: between.into(), ..Default::default() });
                    rich.runs.into_iter().for_each(|r| last.push(r));
                }
                _ => out.push(rich),
            }
            before = Some(path);
        }
        out
    }

    fn rich_of(&self, blocks: &[Block], path: &pos::Path, p: &Paragraph, (from, to): (u32, u32)) -> RichPara {
        let styles = word(&self.doc).map(|w| &w.styles);
        let theme = self.doc.theme.as_ref();
        let table = resolve::table_run(&self.extras, blocks, path);
        let mut out = RichPara::default();
        out.set_align(styles.map_or(p.props.align, |s| s.resolve_para(&p.props).align));
        out.list = crate::list_of(&self.doc, p).filter(|(num, _)| num != "0").and_then(|(num, level)| {
            let numbered = self.list_kind(&num)? == ListKind::Numbers;
            Some(RichList { numbered, level })
        });
        for inline in text::slice(p, from, to) {
            let Inline::Text(r) = inline else { continue };
            if r.tracked.deleted.is_some() {
                continue;
            }
            let look = styles.map_or_else(|| r.props.clone(), |s| s.resolve_run_in(table.as_ref(), &p.props, &r.props, theme));
            let hex = |c: &office_core::drawing::Color| resolve::paint_color(theme, c).rgb.hex();
            let mut run = RichRun::of(r.text, &look, r.link.as_deref(), &hex);
            run.font.get_or_insert_with(|| resolve::DEFAULT_FONT.into());
            run.size.get_or_insert(10.0);
            // Black is what Word writes in when nothing says otherwise.
            run.color = run.color.filter(|c| !c.eq_ignore_ascii_case("000000"));
            out.push(run);
        }
        out
    }

    /// Pastes text from a slide, with its formatting.
    pub fn paste_rich(&mut self, rich: &[RichPara]) {
        if !self.picked_in.is_empty() {
            self.open_selected();
        }
        if self.leave_prompt() {
            self.paste_rich(rich);
            return self.end_group();
        }
        // Only one paragraph's text can go in a control in a line.
        if rich.len() > 1 && self.breaks_line().is_some() {
            let line = |p: &RichPara| p.runs.iter().map(|r| r.text.as_str()).collect::<String>();
            return self.insert_text(&rich.iter().map(line).collect::<Vec<_>>().join("\n"));
        }
        self.begin_group();
        let lists = self.story == StoryId::Body && !self.closed() && rich.iter().any(|p| p.list.is_some());
        if lists {
            self.add_style("ListParagraph");
        }
        let base = crate::list_paragraph_base(&self.doc);
        // One list as long as nothing comes between.
        let mut list: Option<(ListKind, String)> = None;
        let mut blocks = Vec::new();
        for from in rich {
            let mut p = from.to_paragraph();
            p.props.level = None;
            for r in p.content.iter_mut().filter_map(|i| if let Inline::Text(r) = i { Some(r) } else { None }) {
                r.props = in_word(r);
            }
            match from.list.filter(|_| lists) {
                Some(l) => {
                    let kind = if l.numbered { ListKind::Numbers } else { ListKind::Bullets };
                    let num = match list.take().filter(|(k, _)| *k == kind) {
                        Some((_, num)) => num,
                        None => self.new_list(kind),
                    };
                    crate::set_paragraph_list(&mut p, base.clone(), Some((&num, l.level.min(8))));
                    list = Some((kind, num));
                }
                None => list = None,
            }
            blocks.push(Block::Paragraph(p));
        }
        match blocks.as_slice() {
            [Block::Paragraph(p)] if rich[0].list.is_none() || !self.on_empty_line() => self.paste_inline(p.clone()),
            [] => {}
            _ => {
                let e = self.insert_blocks(blocks);
                self.apply_edit(e, None);
            }
        }
        self.end_group();
        self.stale = true;
    }

    fn on_empty_line(&self) -> bool {
        self.sel.is_collapsed() && pos::para(self.blocks(self.story), &self.sel.focus.path).is_some_and(|p| text::len(p) == 0)
    }
}

/// How words that came from a slide look in Word, where a link is blue and underlined.
fn in_word(r: &Run) -> RunProps {
    let mut props = r.props.clone();
    if r.link.is_some() {
        super::commands::as_link(&mut props);
    }
    // Between a slide's sizes and Word's, which go by half points.
    props.size = props.size.map(|s| FontSize::from_points((s.points() * 2.0).round() / 2.0));
    props
}

#[cfg(test)]
#[path = "rich_tests.rs"]
mod tests;

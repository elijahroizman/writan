//! What the editor's toolbar and inspector show: the selection's formatting, the table or
//! picture it's in, undo, pages.

use office_core::drawing::ColorBase;
use office_core::formats::docx::val;
use office_core::model::{Baseline, Inline, LineSpacing, ParaProps, RunProps, Strike};
use office_core::units::Emu;
use office_core::xml::ns;
use office_engine::pos;
use office_engine::text;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::{image_crop, StoryId, WordView};
use crate::{word, StoryKind, StyleKind};

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WordState {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub small_caps: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub font: Option<String>,
    /// Half-points.
    pub size: Option<u32>,
    /// Space between letters, in twentieths of a point.
    pub spacing: Option<i64>,
    /// `RRGGBB`.
    pub color: Option<String>,
    /// Word's highlight name.
    pub highlight: Option<String>,
    pub style: Option<String>,
    /// The text's own style, over its paragraph's.
    pub text_style: Option<String>,
    /// Goes up whenever the styles change.
    pub styles_version: u32,
    /// As on the page: a right-to-left paragraph aligned to its start is `right`.
    pub align: Option<&'static str>,
    /// The paragraph is right to left.
    pub rtl: bool,
    /// `bullet` or `numbered`.
    pub list: Option<String>,
    /// Set on the paragraph itself (not from its style).
    pub line_spacing: Option<f64>,
    /// The selected paragraphs' indents and spacing, their style and list included; `None` for
    /// each that isn't the same in all of them.
    pub indents: ParaIndents<Option<i64>>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub dirty: bool,
    /// Text is selected (not just a caret).
    pub has_selection: bool,
    pub table: Option<TableState>,
    pub image: Option<ImageState>,
    /// A drawing is selected.
    pub drawing: bool,
    /// The alt text of the picture or drawing that's selected, or of the table the caret is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<office_core::drawing::AltText>,
    /// It can be marked decorative.
    pub decorates: bool,
    /// The text of a box is being edited.
    pub text_box: bool,
    /// `header` or `footer` while one is being edited.
    pub header_footer: Option<&'static str>,
    /// The footnote or endnote being edited, by index.
    pub note: Option<usize>,
    pub link: Option<String>,
    /// Tag (`writan:excel-link:<id>`) when the caret is in a linked Excel table or a linked chart is selected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_tag: Option<String>,
    /// Tag (`writan:latex:{...}`) when an inline LaTeX math image is selected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub math_tag: Option<String>,
    /// Edits are recorded as tracked changes.
    pub tracking: bool,
    /// Tracked changes have been made here with no name to sign them (see `set_author`).
    pub unsigned: bool,
    /// Tracked changes show with their marks (not as the text would be with them accepted).
    pub markup: bool,
    /// The content control the caret is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<super::ControlState>,
    /// What the document lets people do with it, if that's not everything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restriction: Option<super::RestrictionState>,
    /// Goes up when an edit isn't made because what it's in doesn't allow it.
    pub refused: u32,
}

/// A paragraph's indents and spacing in twentieths of a point, as Word's Paragraph dialog has them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ParaIndents<T> {
    /// From the page's margins to the edges of the text. On the side the text starts at (the
    /// right in a right-to-left paragraph), that's the first line's edge with a hanging indent.
    pub left: T,
    pub right: T,
    /// The first line's extra indent; negative for a hanging indent.
    pub first_line: T,
    pub before: T,
    pub after: T,
}

impl ParaIndents<i64> {
    /// What a paragraph's properties, with its style's and list's filled in, come to.
    pub(crate) fn of(p: &ParaProps) -> Self {
        let tw = |e: Option<Emu>| e.map_or(0, |e| e.twips());
        let (start, end) = (tw(p.indent_start) + tw(p.indent_first_line).min(0), tw(p.indent_end));
        let (left, right) = if p.rtl == Some(true) { (end, start) } else { (start, end) };
        ParaIndents { left, right, first_line: tw(p.indent_first_line), before: tw(p.space_before), after: tw(p.space_after) }
    }
}

impl ParaIndents<Option<i64>> {
    /// Sets these on a paragraph's own properties; `now` is what it has altogether.
    pub(crate) fn set(&self, now: ParaIndents<i64>, rtl: bool, props: &mut ParaProps) {
        // Word's own limit, 22 inches.
        const MOST: i64 = 31_680;
        let within = |v: Option<i64>, least: i64| v.map(|v| v.clamp(least, MOST));
        let (left, right, first_line) = (within(self.left, -MOST), within(self.right, -MOST), within(self.first_line, -MOST));
        let (start, end, now_start) = if rtl { (right, left, now.right) } else { (left, right, now.left) };
        if start.is_some() || first_line.is_some() {
            let first = first_line.unwrap_or(now.first_line);
            props.indent_start = Some(Emu::from_twips(start.unwrap_or(now_start) - first.min(0)));
            if first_line.is_some() {
                props.indent_first_line = Some(Emu::from_twips(first));
            }
        }
        if let Some(end) = end {
            props.indent_end = Some(Emu::from_twips(end));
        }
        if let Some(before) = within(self.before, 0) {
            props.space_before = Some(Emu::from_twips(before));
        }
        if let Some(after) = within(self.after, 0) {
            props.space_after = Some(Emu::from_twips(after));
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableState {
    pub rows: usize,
    pub columns: usize,
    /// Its style, by id, and what it's called.
    pub style: Option<String>,
    pub style_name: Option<String>,
    /// How wide the selected columns are, in twips, if that's the same for all of them.
    pub column_width: Option<i64>,
    /// Its first row repeats on each page.
    pub header_rows: bool,
    /// More than one cell is selected.
    pub cells: bool,
    /// Which parts have the look its style gives them: the first and last row and column, and banded rows and columns.
    pub look: std::collections::BTreeMap<&'static str, bool>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageState {
    pub width_emu: i64,
    pub height_emu: i64,
    /// Percent cut from each side.
    pub crop: CropState,
    pub can_crop: bool,
    pub can_resize: bool,
    pub rotation_degrees: f64,
    pub media: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct CropState {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleOption {
    pub style_id: String,
    pub name: String,
    /// A style for text, not paragraphs.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub character: bool,
    /// Made by someone, not one of Word's own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub custom: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
}

/// A section's columns of text.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Columns {
    pub count: u32,
    /// The space between columns that are alike.
    pub space_twips: i64,
    /// A line between them.
    pub line: bool,
    /// Each one's width and the space after it, when they aren't alike.
    pub widths_twips: Vec<(i64, i64)>,
}

/// The header or footer being edited.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderState {
    /// The pages it's on: `first`, `even` or `default`.
    pub pages: &'static str,
    /// It's the one of the section before. `None` in the first section, which has none before it.
    pub linked: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSetup {
    pub page_width_twips: i64,
    pub page_height_twips: i64,
    pub orientation: &'static str,
    pub margins_twips: Margins,
    /// Which section the caret is in, from 0, and how many there are.
    pub section: usize,
    pub sections: usize,
    /// Where it starts, as [`Section::start`](crate::sections::Section::start) says it.
    pub start: String,
    pub columns: Columns,
    /// The section's first page has its own header and footer, and the document's even pages have theirs.
    pub first_page: bool,
    pub even_pages: bool,
    /// The header or footer being edited.
    pub header: Option<HeaderState>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Margins {
    pub top: i64,
    pub bottom: i64,
    pub left: i64,
    pub right: i64,
}

impl WordView {
    /// The selection's formatting and surroundings.
    pub fn state(&self) -> WordState {
        self.state_now()
    }

    pub(crate) fn state_now(&self) -> WordState {
        let blocks = self.blocks(self.story);
        let (from, to) = self.sel.ordered();
        let mut st = WordState {
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
            dirty: self.is_dirty(),
            has_selection: !self.sel.is_collapsed()
                && self.selected_image().is_none()
                && self.selected_math().is_none()
                && self.selected_drawing().is_none(),
            drawing: self.selected_drawing().is_some(),
            alt: self.alt_text(),
            decorates: self.can_be_decorative(),
            text_box: self.editing_box(),
            header_footer: self.editing_header_footer().map(|k| if k == StoryKind::Header { "header" } else { "footer" }),
            note: self.editing_note(),
            link: self.link(),
            tracking: self.tracking(),
            unsigned: !self.unsigned.borrow().is_empty(),
            markup: self.markup_shown(),
            control: self.control_state(),
            restriction: self.restriction_state(),
            refused: self.refused(),
            ..Default::default()
        };
        let Some(p) = pos::para(blocks, &from.path) else { return st };
        // Formatting: accumulate toggle & uniformity flags in a single pass over the runs the
        // selection covers (up to 2,000), avoiding cloning every RunProps into a Vec or doing
        // int -> String -> parse round-trips for size and spacing.
        let theme = self.doc.theme.as_ref();
        let in_table = |path: &pos::Path| super::resolve::table_run(&self.extras, blocks, path);
        let resolve = |table: &Option<RunProps>, para: &office_core::model::Paragraph, direct: &RunProps| match word(&self.doc) {
            Some(w) => w.styles.resolve_run_in(table.as_ref(), &para.props, direct, theme),
            None => direct.clone(),
        };
        let mut acc = RunAccum::new(theme);
        if self.sel.is_collapsed() {
            let direct = self.pending.clone().unwrap_or_else(|| text::props_at(p, from.offset));
            acc.push(&resolve(&in_table(&from.path), p, &direct));
        } else {
            'runs: for path in pos::paras_between(blocks, &from.path, &to.path) {
                let Some(q) = pos::para(blocks, &path) else { continue };
                let a = if path == from.path { from.offset } else { 0 };
                let b = if path == to.path { to.offset } else { text::len(q) };
                let flat = text::flat(q);
                let table = in_table(&path);
                for (i, inline) in q.content.iter().enumerate() {
                    let (s, e) = flat.spans[i];
                    if let Inline::Text(r) = inline {
                        if e > a && s < b {
                            acc.push(&resolve(&table, q, &r.props));
                        }
                    }
                }
                if acc.count > 2000 {
                    break 'runs;
                }
            }
            if acc.count == 0 {
                acc.push(&resolve(&in_table(&from.path), p, &text::props_at(p, from.offset)));
            }
        }
        acc.finish(word(&self.doc), &mut st);
        st.styles_version = self.styles_version;
        let para = match word(&self.doc) {
            Some(w) => w.styles.resolve_para(&p.props),
            None => p.props.clone(),
        };
        st.style = para.style.clone();
        st.rtl = para.rtl == Some(true);
        st.align = Some(match (para.align, st.rtl) {
            (Some(office_core::model::Align::Center), _) => "center",
            (Some(office_core::model::Align::Justify | office_core::model::Align::Distribute), _) => "justify",
            (Some(office_core::model::Align::Right), false) | (Some(office_core::model::Align::Left) | None, true) => "right",
            _ => "left",
        });
        st.line_spacing = match p.props.line_spacing {
            Some(LineSpacing::Multiple(m)) => Some((m.fraction() * 100.0).round() / 100.0),
            _ => None,
        };
        st.indents = if from.path == to.path {
            let one = self.indents_of_resolved(&from.path, p, para);
            ParaIndents {
                left: Some(one.left),
                right: Some(one.right),
                first_line: Some(one.first_line),
                before: Some(one.before),
                after: Some(one.after),
            }
        } else {
            self.indents_between(&from.path, &to.path)
        };
        if self.story == StoryId::Body {
            if let Some((num, _)) = crate::list_of(&self.doc, p).filter(|(n, _)| n != "0") {
                let bullet =
                    word(&self.doc).and_then(|w| w.numbering.levels(&num)).and_then(|l| l.first()).is_some_and(|l| l.format == "bullet");
                st.list = Some(if bullet { "bullet" } else { "numbered" }.into());
            }
        }
        if let Some((_, _, col, t)) = self.table_at_caret() {
            let selected = self.cells_selected();
            let style = t.style.clone().or_else(|| self.extras.default_table.clone());
            let named = style.as_ref().and_then(|id| word(&self.doc)?.styles.get(id)).map(|s| display_name(&s.name));
            st.table = Some(TableState {
                rows: t.rows.len(),
                columns: t.columns.len().max(t.rows.first().map(|r| r.cells.len()).unwrap_or(0)),
                column_width: {
                    let (first, last) = selected.as_ref().map_or((col as usize, col as usize), |s| s.1[1]);
                    let mut widths = t.columns.iter().take(last + 1).skip(first).map(|w| w.twips());
                    // (Twips and pixels round differently: a hair's difference is none.)
                    widths.next().filter(|a| widths.all(|b| (a - b).abs() <= 2))
                },
                header_rows: t.rows.first().is_some_and(|r| r.header),
                cells: selected.is_some(),
                style,
                style_name: named,
                look: super::resolve::table_flags(t).into(),
            });
            st.link_tag = super::commands::table_link_tag(t).filter(|tag| tag.starts_with(super::EXCEL_LINK_PREFIX));
        }
        if let Some((_, _, tag)) = self.selected_math_raw() {
            st.math_tag = Some(tag);
        }
        if let Some((_, _, img)) = self.selected_image() {
            if let Some(tag) = img.description.as_deref().filter(|t| t.starts_with(super::EXCEL_LINK_PREFIX)) {
                st.link_tag = Some(tag.to_string());
            }
            if let Some(tag) = img.description.as_deref().filter(|t| t.starts_with(super::LATEX_MATH_PREFIX)) {
                st.math_tag = Some(tag.to_string());
            }
            let crop = image_crop(img).unwrap_or([0.0; 4]);
            let rot = img
                .origin
                .get()
                .and_then(|o| o.descendant(office_core::xml::ns::A, "xfrm"))
                .and_then(|x| x.attr("rot"))
                .and_then(|r| r.parse::<f64>().ok())
                .unwrap_or(0.0)
                / 60_000.0;
            st.image = Some(ImageState {
                width_emu: img.width.0,
                height_emu: img.height.0,
                crop: CropState { left: crop[0] * 100.0, top: crop[1] * 100.0, right: crop[2] * 100.0, bottom: crop[3] * 100.0 },
                can_crop: true,
                can_resize: true,
                rotation_degrees: rot,
                media: img.media.clone(),
            });
        } else if let Some((drawing, pic)) = self.selected_picture() {
            st.link_tag = super::drawing_edit::link_tag(drawing).map(str::to_string);
            let part = super::drawings::story_part(&self.doc, self.story);
            if let Some(media) = part.and_then(|part| self.picture_media(&part, pic)) {
                let (width, height) = super::drawings::extent(drawing);
                let crop = office_core::formats::dml::read_src_rect(pic).unwrap_or([0.0; 4]).map(|v| v * 100.0);
                let (rotation_degrees, flips) = super::drawings::turned(pic.child(office_core::xml::ns::PIC, "spPr"));
                st.image = Some(ImageState {
                    width_emu: width.0,
                    height_emu: height.0,
                    crop: CropState { left: crop[0], top: crop[1], right: crop[2], bottom: crop[3] },
                    // (The page shows the picture the way round it is in its file while it's cropped.)
                    can_crop: flips == (false, false),
                    can_resize: true,
                    rotation_degrees,
                    media,
                });
            }
        }
        st
    }

    /// Fast-path indent computation reusing an already-resolved base `ParaProps`.
    fn indents_of_resolved(&self, path: &pos::Path, p: &office_core::model::Paragraph, mut r: ParaProps) -> ParaIndents<i64> {
        let blocks = self.blocks(self.story);
        if let Some(w) = word(&self.doc) {
            if let Some(table) = super::resolve::table_para(&self.extras, blocks, path) {
                let mut own = ParaProps::default();
                for style in r.style.as_deref().map(|id| w.styles.chain(id)).unwrap_or_default() {
                    own.overlay(&style.para);
                }
                own.overlay(&p.props);
                r.space_before = own.space_before.or(table.space_before).or(r.space_before);
                r.space_after = own.space_after.or(table.space_after).or(r.space_after);
                r.line_spacing = own.line_spacing.or(table.line_spacing).or(r.line_spacing);
                r.align = own.align.or(table.align).or(r.align);
            }
        }
        let list = crate::list_of(&self.doc, p).filter(|(n, _)| n != "0");
        let level = list.and_then(|(n, l)| self.extras.levels.get(&n)?.get(l as usize));
        let start = p.props.indent_start.or(level.and_then(|l| l.indent_start)).or(r.indent_start);
        let first_line = p.props.indent_first_line.or(level.and_then(|l| l.first_line)).or(r.indent_first_line);
        ParaIndents::of(&ParaProps { indent_start: start, indent_first_line: first_line, ..r })
    }

    /// A paragraph's indents and spacing, from itself, its list and its style. The spacing takes in
    /// a table style's when `path` says where the paragraph is.
    pub(crate) fn indents_of(&self, path: Option<&pos::Path>, p: &office_core::model::Paragraph) -> ParaIndents<i64> {
        let outside = pos::Path(Vec::new());
        let r = super::resolve::resolve_para(&self.doc, &self.extras, self.blocks(self.story), path.unwrap_or(&outside), &p.props);
        let list = crate::list_of(&self.doc, p).filter(|(n, _)| n != "0");
        let level = list.and_then(|(n, l)| self.extras.levels.get(&n)?.get(l as usize));
        // The same order as laying it out (resolve.rs): its own, its list level's, its style's.
        let start = p.props.indent_start.or(level.and_then(|l| l.indent_start)).or(r.indent_start);
        let first_line = p.props.indent_first_line.or(level.and_then(|l| l.first_line)).or(r.indent_first_line);
        ParaIndents::of(&ParaProps { indent_start: start, indent_first_line: first_line, ..r })
    }

    fn indents_between(&self, from: &pos::Path, to: &pos::Path) -> ParaIndents<Option<i64>> {
        let blocks = self.blocks(self.story);
        let mut paths = pos::paras_between(blocks, from, to).into_iter().filter_map(|path| Some((pos::para(blocks, &path)?, path)));
        let Some((first, path)) = paths.next() else { return Default::default() };
        let one = self.indents_of(Some(&path), first);
        let mut all = ParaIndents {
            left: Some(one.left),
            right: Some(one.right),
            first_line: Some(one.first_line),
            before: Some(one.before),
            after: Some(one.after),
        };
        // Enough of a long selection to tell, as for its text's formatting.
        for (p, path) in paths.take(2000) {
            let q = self.indents_of(Some(&path), p);
            let keep = |a: &mut Option<i64>, b: i64| *a = a.filter(|a| *a == b);
            keep(&mut all.left, q.left);
            keep(&mut all.right, q.right);
            keep(&mut all.first_line, q.first_line);
            keep(&mut all.before, q.before);
            keep(&mut all.after, q.after);
        }
        all
    }

    /// A paragraph's style for AI agents: its name as Word's menus show it, `None` for the
    /// default style (Normal), and the style id Enter gives the paragraph after it when that's
    /// another (a heading's body text).
    pub fn para_style(&self, p: &office_core::model::Paragraph) -> (Option<String>, Option<String>) {
        let (Some(w), Some(id)) = (word(&self.doc), p.props.style.as_ref()) else { return (None, None) };
        let Some(s) = w.styles.get(id) else { return (Some(id.clone()), None) };
        (if s.default { None } else { Some(display_name(&s.name)) }, w.styles.next(s))
    }

    /// Whether a paragraph starts a new page by its own or its style's settings ("Page break before").
    pub fn starts_page(&self, p: &office_core::model::Paragraph) -> bool {
        let default = || word(&self.doc).and_then(|w| w.styles.styles.iter().find(|s| s.default && s.kind == StyleKind::Paragraph));
        let style = p.props.style.as_deref().or_else(|| default().map(|s| s.id.as_str()));
        let own = p.origin.get().and_then(|o| o.child(office_core::xml::ns::W, "pPr"));
        self.extras.para(style, own).page_break_before == Some(true)
    }

    /// Styles to offer: the document's quick styles, the ones people made and the caret's, with Word's
    /// common built-in styles. A style that's the text half of a paragraph's isn't one of its own.
    pub fn style_options(&self) -> Vec<StyleOption> {
        let Some(w) = word(&self.doc) else { return Vec::new() };
        let here = pos::para(self.blocks(self.story), &self.sel.focus.path).and_then(|p| p.props.style.as_deref());
        let offered = |s: &&crate::Style| match s.kind {
            StyleKind::Paragraph => (!s.hidden && (s.quick || s.custom)) || s.default || here == Some(s.id.as_str()),
            StyleKind::Character => !s.hidden && (s.quick || s.custom) && !s.default && s.link.is_none(),
            _ => false,
        };
        let option = |s: &crate::Style| StyleOption {
            style_id: s.id.clone(),
            name: display_name(&s.name),
            character: s.kind == StyleKind::Character,
            custom: s.custom,
            based_on: s.based_on.clone(),
        };
        let mut out: Vec<StyleOption> = w.styles.styles.iter().filter(offered).map(option).collect();
        for (id, name) in [
            ("Normal", "Normal"),
            ("Title", "Title"),
            ("Subtitle", "Subtitle"),
            ("Heading1", "Heading 1"),
            ("Heading2", "Heading 2"),
            ("Heading3", "Heading 3"),
            ("Quote", "Quote"),
        ] {
            if !out.iter().any(|o| o.style_id == id || o.name == name) {
                out.push(StyleOption { style_id: id.into(), name: name.into(), character: false, custom: false, based_on: None });
            }
        }
        out
    }

    /// The style Enter gives after each paragraph style, by style id: every paragraph style in the
    /// document's style sheet, and the built-in styles `style_options` offers but the sheet lacks.
    pub fn style_nexts(&self) -> BTreeMap<String, String> {
        let Some(w) = word(&self.doc) else { return BTreeMap::new() };
        let mut out = BTreeMap::new();
        for s in w.styles.styles.iter().filter(|s| s.kind == StyleKind::Paragraph) {
            if let Some(next) = w.styles.next(s) {
                out.insert(s.id.clone(), next);
            }
        }
        for o in self.style_options() {
            if w.styles.get(&o.style_id).is_some() {
                continue;
            }
            let next = crate::styles::builtin(&o.style_id).and_then(|el| el.child(ns::W, "next").and_then(val).map(str::to_string));
            if let Some(next) = next {
                out.insert(o.style_id, next);
            }
        }
        out
    }

    /// Which header or footer is being edited.
    fn header_state(&self) -> Option<HeaderState> {
        let kind = self.editing_header_footer()?;
        let section = self.pages.get(self.story_page)?.section;
        let pages = self.page_kind(self.story_page);
        let s = &self.sections.get(section)?.section;
        let own = if kind == crate::StoryKind::Header { &s.headers } else { &s.footers };
        Some(HeaderState { pages, linked: (section > 0).then(|| !own.iter().any(|(ty, _)| ty == pages)) })
    }

    pub fn page_setup_state(&self) -> PageSetup {
        let s = self.page_setup();
        let tw = |e: office_core::units::Emu| e.twips();
        PageSetup {
            page_width_twips: tw(s.page_width),
            page_height_twips: tw(s.page_height),
            orientation: if s.landscape || s.page_width > s.page_height { "landscape" } else { "portrait" },
            margins_twips: Margins {
                top: tw(s.margin_top),
                bottom: tw(s.margin_bottom),
                left: tw(s.margin_left),
                right: tw(s.margin_right),
            },
            section: self.section_shown(),
            sections: self.sections.len().max(1),
            start: s.start.clone(),
            columns: Columns {
                count: s.columns,
                space_twips: tw(s.column_space),
                line: s.column_line,
                widths_twips: s.column_widths.iter().map(|(w, space)| (tw(*w), tw(*space))).collect(),
            },
            first_page: s.title_page,
            even_pages: self.extras.even_headers,
            header: self.header_state(),
        }
    }

    /// Each body paragraph's font and size set on its text rather than by its style, with how
    /// many characters have each (`None`: what the style gives), for the layout check's mixed
    /// fonts and sizes. Sizes are in hundredths of a point. Paragraphs without text are left out.
    pub fn direct_looks(&self) -> Vec<DirectLook> {
        let mut out = Vec::new();
        let blocks = self.blocks(StoryId::Body);
        let mut at = pos::story_start(blocks).map(|p| p.path);
        while let Some(path) = at {
            if let Some(p) = pos::para(blocks, &path) {
                let mut look = DirectLook { path: path.0.clone(), chars: 0, fonts: Vec::new(), sizes: Vec::new() };
                for r in p.runs() {
                    let n = r.text.chars().filter(|c| !c.is_whitespace()).count();
                    if n == 0 {
                        continue;
                    }
                    look.chars += n;
                    add_count(&mut look.fonts, r.props.font.clone(), n);
                    add_count(&mut look.sizes, r.props.size.map(|s| s.0), n);
                }
                if look.chars > 0 {
                    out.push(look);
                }
            }
            if out.len() > 5000 {
                break;
            }
            at = pos::next_para(blocks, &path);
        }
        out
    }

    /// The fonts the document's text uses, for the font menu.
    pub fn document_fonts(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let blocks = self.blocks(StoryId::Body);
        let mut at = pos::story_start(blocks).map(|p| p.path);
        let mut n = 0;
        while let Some(path) = at {
            if let Some(p) = pos::para(blocks, &path) {
                for r in p.runs() {
                    if let Some(f) = &r.props.font {
                        if !out.contains(f) {
                            out.push(f.clone());
                        }
                    }
                }
            }
            n += 1;
            if n > 5000 {
                break;
            }
            at = pos::next_para(blocks, &path);
        }
        out
    }

    /// Whether the document has an equation anywhere (body, headers, footers, notes), so the app
    /// can send the math font before laying it out.
    pub fn has_math(&self) -> bool {
        fn any(blocks: &[office_core::model::Block]) -> bool {
            blocks.iter().any(|b| match b {
                office_core::model::Block::Paragraph(p) => {
                    p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if super::math::equation(xml).is_some()))
                }
                office_core::model::Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).any(|c| any(&c.blocks)),
                office_core::model::Block::Raw { .. } => false,
            })
        }
        any(self.blocks(StoryId::Body))
            || word(&self.doc).is_some_and(|w| w.headers.iter().any(|s| any(&s.blocks)) || w.notes.iter().any(|n| any(&n.blocks)))
    }
}

/// Word's style names as its menus show them ("heading 1" is "Heading 1").
pub(super) fn display_name(name: &str) -> String {
    let mut c = name.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// A paragraph's directly set fonts and sizes ([`WordView::direct_looks`]).
#[derive(Clone, Debug, Serialize)]
pub struct DirectLook {
    pub path: Vec<u32>,
    /// Characters other than spaces.
    pub chars: usize,
    pub fonts: Vec<(Option<String>, usize)>,
    pub sizes: Vec<(Option<u32>, usize)>,
}

/// Single-pass accumulator for run formatting across a selection, avoiding `Vec<RunProps>`
/// cloning, multi-pass scanning, and integer-to-string-to-parse round-trips.
struct RunAccum<'a> {
    theme: Option<&'a office_core::drawing::Theme>,
    count: usize,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    small_caps: bool,
    superscript: bool,
    subscript: bool,
    font_same: bool,
    font: Option<String>,
    size_same: bool,
    size: Option<u32>,
    first_size_none: bool,
    spacing_same: bool,
    spacing: i64,
    text_style_same: bool,
    text_style: Option<String>,
    color_say_same: bool,
    color_say: Option<String>,
    first_color: Option<office_core::drawing::Color>,
    color_hex_same: bool,
    color_hex: Option<String>,
    highlight_same: bool,
    highlight: Option<String>,
}

impl<'a> RunAccum<'a> {
    fn new(theme: Option<&'a office_core::drawing::Theme>) -> Self {
        Self {
            theme,
            count: 0,
            bold: true,
            italic: true,
            underline: true,
            strike: true,
            small_caps: true,
            superscript: true,
            subscript: true,
            font_same: true,
            font: None,
            size_same: true,
            size: None,
            first_size_none: false,
            spacing_same: true,
            spacing: 0,
            text_style_same: true,
            text_style: None,
            color_say_same: true,
            color_say: None,
            first_color: None,
            color_hex_same: true,
            color_hex: None,
            highlight_same: true,
            highlight: None,
        }
    }

    fn highlight_str(r: &RunProps) -> Option<String> {
        r.highlight.as_ref().map(|c| match &c.base {
            ColorBase::Preset { name } => name.clone(),
            ColorBase::Rgb { value } => value.hex(),
            _ => String::new(),
        })
    }

    fn push(&mut self, r: &RunProps) {
        // Right-to-left runs show Word's complex-script formatting, as Word's toolbar does.
        let complex = (r.rtl == Some(true)).then(|| super::resolve::complex_props(r));
        let bold = complex.as_ref().map_or(r.bold, |c| c.bold) == Some(true);
        let italic = complex.as_ref().map_or(r.italic, |c| c.italic) == Some(true);
        let font = complex.as_ref().map_or(r.font.as_deref(), |c| c.font.as_deref()).unwrap_or(super::resolve::DEFAULT_FONT);
        let size = complex.as_ref().map_or(r.size, |c| c.size).map(|s| s.half_points());
        let spacing = r.spacing.map_or(0, Emu::twips);

        self.bold &= bold;
        self.italic &= italic;
        self.underline &= r.underline.as_deref().is_some_and(|u| u != "none");
        self.strike &= r.strike.is_some_and(|s| s != Strike::None);
        self.small_caps &= r.small_caps == Some(true) && r.caps != Some(true);
        self.superscript &= r.baseline == Some(Baseline::Superscript);
        self.subscript &= r.baseline == Some(Baseline::Subscript);

        if self.count == 0 {
            self.font = Some(font.to_string());
            self.size = size;
            self.first_size_none = size.is_none();
            self.spacing = spacing;
            self.text_style = r.style.clone();
            self.color_say = r.color.as_ref().map(|c| super::resolve::say_color(self.theme, c));
            self.first_color = r.color.clone();
            self.highlight = Self::highlight_str(r);
        } else {
            if self.font_same && self.font.as_deref() != Some(font) {
                self.font_same = false;
            }
            if self.size_same && self.size != size {
                self.size_same = false;
            }
            if self.spacing_same && self.spacing != spacing {
                self.spacing_same = false;
            }
            if self.text_style_same && self.text_style.as_deref() != r.style.as_deref() {
                self.text_style_same = false;
            }
            if self.color_say_same {
                let say = r.color.as_ref().map(|c| super::resolve::say_color(self.theme, c));
                if say != self.color_say {
                    self.color_say_same = false;
                    let first_hex = self.first_color.as_ref().map(|c| super::resolve::paint_color(self.theme, c).rgb.hex());
                    let cur_hex = r.color.as_ref().map(|c| super::resolve::paint_color(self.theme, c).rgb.hex());
                    if cur_hex == first_hex {
                        self.color_hex = first_hex;
                    } else {
                        self.color_hex_same = false;
                    }
                }
            } else if self.color_hex_same {
                let cur_hex = r.color.as_ref().map(|c| super::resolve::paint_color(self.theme, c).rgb.hex());
                if cur_hex != self.color_hex {
                    self.color_hex_same = false;
                }
            }
            if self.highlight_same && Self::highlight_str(r) != self.highlight {
                self.highlight_same = false;
            }
        }
        self.count += 1;
    }

    fn finish(self, w: Option<&crate::Word>, st: &mut WordState) {
        st.bold = self.bold;
        st.italic = self.italic;
        st.underline = self.underline;
        st.strike = self.strike;
        st.small_caps = self.small_caps;
        st.superscript = self.superscript;
        st.subscript = self.subscript;
        st.font = self.font_same.then_some(self.font).flatten();
        st.size = self.size_same.then_some(self.size).flatten().or_else(|| self.first_size_none.then_some(20));
        st.spacing = self.spacing_same.then_some(self.spacing);
        st.text_style = self
            .text_style_same
            .then_some(self.text_style)
            .flatten()
            .filter(|id| id != super::controls::PROMPT_STYLE && w.is_some_and(|w| w.styles.get(id).is_some()));
        st.color = if self.color_say_same {
            self.color_say
        } else if self.color_hex_same {
            self.color_hex
        } else {
            None
        };
        st.highlight = self.highlight_same.then_some(self.highlight).flatten();
    }
}

pub(super) fn add_count<T: PartialEq>(counts: &mut Vec<(T, usize)>, value: T, n: usize) {
    match counts.iter_mut().find(|(v, _)| *v == value) {
        Some((_, c)) => *c += n,
        None => counts.push((value, n)),
    }
}

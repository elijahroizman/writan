//! Code that only some workbooks or actions need (see [`office_engine::on_demand`]): shapes,
//! slicers, controls, pivot tables, sparklines, charts, page setup & print comments, protection,
//! comments/notes editing, hyperlinks, conditional/validation rule editing, autofill, sort/filter
//! UI plans, outline/grouping commands, and obscure worksheet functions.

use std::cell::Cell;
use std::ops::RangeInclusive;
use std::sync::Arc;

use office_core::drawing::AltText;
use office_core::formats::diagram::as_slide_shape;
use office_core::formats::xlsx::drawings;
use office_core::formats::xlsx::frames::{Frame, Holds};
use office_core::model::{CellRef, ChartKind, Document, Range, Sheet, SheetPicture};
use office_core::units::Emu;
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_engine::display::Item;
use office_engine::measure::Measurer;
use office_engine::on_demand;
use office_engine::para::Ctx;
use office_slides::view::Graphics;

pub use office_engine::on_demand::{arrived, is_here, wanted};

use super::charts::CoveringChart;
use super::controls;
use super::page_setup::{HeaderPlace, PageFields, PagePatch};
use super::protect::{PasswordCheck, ProtectionDraft};
use super::slicers::{self, Labels};
use super::table_look::PivotLook;
use super::{ChartPatch, ChartView, CommentOp, CommentView, Condition, FilterColumn, SheetsView, SortKey, SortPlan, SplitRule};
use crate::eval::{Context, R, V};
use crate::formula::Expr;
use crate::rules::{RuleSpec, RuleView, ValidationSpec};

/// EMUs in a pixel at 96 dpi.
const EMU_PX: f64 = 9525.0;

thread_local! {
    /// Set transiently while evaluating a single formula cell that hit an obscure on-demand
    /// function before `office_sheets_on_demand.wasm` arrived, so the evaluator can record that
    /// exact cell on the workbook's [`crate::calc::CalcEngine`].
    static DEFERRED_CALL: Cell<bool> = const { Cell::new(false) };
}

#[doc(hidden)]
pub fn mark_deferred_call() {
    DEFERRED_CALL.set(true);
}

#[doc(hidden)]
pub fn take_deferred_call() -> bool {
    DEFERRED_CALL.replace(false)
}

on_demand! {
    /// What `picture` on sheet `sheet` shows, in a box `size` pixels big.
    fn shape(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, labels: &mut Labels, sheet: usize, picture: &SheetPicture, size: (f64, f64)
    ) -> Vec<Item>, else Vec::new();
    {
        paint(doc, ctx, drawn, labels, sheet, picture, size).unwrap_or_default()
    }

    /// What a slicer or timeline shows: scrolled to `from` if someone did, in a box `size` pixels big.
    fn slicer(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, labels: &mut Labels, sheet: usize, frame: &Frame,
        shown: (Option<u32>, (f64, f64)),
    ) -> Vec<Item>, else Vec::new();
    {
        let (from, size) = shown;
        let el = slicers::named(doc, ctx, labels, sheet, &frame.name, frame.holds == Holds::Timeline, from, size);
        el.and_then(|el| placed(doc, ctx, drawn, "", el, size)).unwrap_or_default()
    }

    /// What the format painter copies, and painting it.
    fn read_look(view: &mut SheetsView, sheet: usize, range: Range, exact: bool) -> Option<String>, else None;
    {
        view.read_look(sheet, range, exact)
    }

    /// Asks something of the pivot tables, or changes one (see `pivot::ask`).
    fn ask_pivots(view: &mut SheetsView, host: &mut dyn Measurer, ask: &str) -> String, else String::new();
    {
        crate::view::pivot::ask::answer(view, host, ask)
    }

    /// How the styles of a sheet's pivot tables draw them, for one that has any.
    fn styled_pivots(doc: &Document, roots: &[Arc<XmlDoc>]) -> Vec<PivotLook>, else Vec::new();
    {
        roots.iter().filter_map(|x| crate::view::pivot::look::read(doc, &x.root)).flatten().collect()
    }

    fn give_look(view: &mut SheetsView, sheet: usize, at: Range, look: &str, exact: bool) -> bool, else false;
    {
        view.give_look(sheet, at, look, exact)
    }

    /// The outline of each preset shape in a box `w` by `h` pixels (JSON), for choosing one.
    fn outlines(w: f64, h: f64) -> Option<String>, else None;
    {
        serde_json::to_string(&office_engine::geometry::outlines(w, h)).ok()
    }

    // ── Slicer geometry sync (kept in Rust so JS avoids 4 extra WASM JSON calls per edit)
    fn hold_slicers(view: &mut SheetsView) -> (), else ();
    {
        view.hold_slicers();
    }

    fn tidy_slicers(view: &mut SheetsView) -> (), else ();
    {
        view.tidy_slicers();
    }

    fn settle_slicers(view: &mut SheetsView) -> (), else ();
    {
        view.settle_slicers();
    }

    // ── Page setup editing, headers/footers and print comment pages
    fn set_page_setup_json(
        view: &mut SheetsView, sheet: usize, patch: serde_json::Value
    ) -> Result<Result<(), String>, String>, else Ok(Err("Page setup couldn’t be changed right now. Check your connection and try again.".into()));
    {
        let patch: PagePatch = serde_json::from_value(patch).map_err(|e| e.to_string())?;
        Ok(view.set_page_setup_inner(sheet, &patch))
    }

    fn header_items_json(
        view: &mut SheetsView, host: &mut dyn Measurer, sheet: usize, place: &str, fields: &str, width: f64
    ) -> Result<String, String>, else Ok(String::from("{\"height\":0,\"items\":[]}"));
    {
        let place: HeaderPlace = serde_json::from_str(place).map_err(|e| e.to_string())?;
        let fields: PageFields = serde_json::from_str(fields).map_err(|e| e.to_string())?;
        let out = view.header_items_inner(host, sheet, place, &fields, width);
        serde_json::to_string(&out).map_err(|e| e.to_string())
    }

    fn add_header_picture(view: &mut SheetsView, content_type: &str, bytes: &[u8]) -> String, else String::new();
    {
        view.add_header_picture_inner(content_type, bytes)
    }

    fn add_sheet_picture(view: &mut SheetsView, content_type: &str, bytes: &[u8]) -> String, else String::new();
    {
        view.add_sheet_picture_inner(content_type, bytes)
    }

    fn comment_pages(view: &mut SheetsView, host: &mut dyn Measurer, sheet: usize, width: f64, height: f64) -> Vec<Vec<Item>>, else Vec::new();
    {
        view.comment_pages_inner(host, sheet, width, height)
    }

    fn print_extra_boxes(view: &SheetsView, sheet: usize, grid: &crate::view::Grid) -> Vec<(f64, f64, f64, f64)>, else Vec::new();
    {
        let Some(s) = view.sheets().get(sheet) else { return Vec::new() };
        let slicers = crate::view::slicers::frames_of(s);
        s.pictures
            .iter()
            .map(|p| crate::view::shape_edit::reaches(view.doc.package.as_ref(), grid, s, p))
            .chain(slicers.iter().map(|f| grid.chart_rect(&f.at)))
            .chain(view.printed_notes(sheet, grid))
            .collect()
    }

    fn shown_notes(view: &mut SheetsView, host: &mut dyn Measurer, sheet: usize) -> Vec<Item>, else Vec::new();
    {
        view.shown_notes_inner(host, sheet)
    }

    fn black_style(view: &mut SheetsView, style: u32) -> u32, else style;
    {
        view.black_style_inner(style)
    }

    // ── Charts reading, editing, plotting, trendlines and error bars
    fn charts(view: &mut SheetsView, sheet: usize) -> Vec<ChartView>, else Vec::new();
    {
        view.charts_inner(sheet)
    }

    fn covering_charts(view: &mut SheetsView, sheet: usize) -> Vec<CoveringChart>, else Vec::new();
    {
        view.covering_charts_inner(sheet)
    }

    fn add_chart_as(view: &mut SheetsView, sheet: usize, range: Range, kind: ChartKind, combine: bool, id: Option<String>) -> Option<usize>, else None;
    {
        view.add_chart_as_inner(sheet, range, kind, combine, id)
    }

    fn set_chart_json(view: &mut SheetsView, sheet: usize, index: usize, patch: serde_json::Value) -> Result<bool, String>, else Ok(false);
    {
        let patch: ChartPatch = serde_json::from_value(patch).map_err(|e| e.to_string())?;
        Ok(view.set_chart_inner(sheet, index, &patch))
    }

    fn move_chart(view: &mut SheetsView, sheet: usize, index: usize, rect: (f64, f64, f64, f64)) -> (), else ();
    {
        view.move_chart_inner(sheet, index, rect.0, rect.1, rect.2, rect.3);
    }

    fn delete_chart(view: &mut SheetsView, sheet: usize, index: usize) -> (), else ();
    {
        view.delete_chart_inner(sheet, index);
    }

    // ── Protection
    fn protect_json(view: &mut SheetsView, sheet: usize, draft: serde_json::Value) -> Result<Result<(), String>, String>, else Ok(Ok(()));
    {
        let draft: ProtectionDraft = serde_json::from_value(draft).map_err(|e| e.to_string())?;
        Ok(view.protect_inner(sheet, &draft))
    }

    fn password_check(view: &SheetsView, sheet: usize) -> Option<PasswordCheck>, else None;
    {
        view.password_check_inner(sheet)
    }

    // ── Comments and notes editing
    fn comments(view: &SheetsView, sheet: usize) -> Vec<CommentView>, else Vec::new();
    {
        view.comments_inner(sheet)
    }

    fn comment_json(view: &mut SheetsView, sheet: usize, op: serde_json::Value) -> Result<Result<(), String>, String>, else Ok(Ok(()));
    {
        let op: CommentOp = serde_json::from_value(op).map_err(|e| e.to_string())?;
        Ok(view.comment_inner(sheet, &op))
    }

    // ── Hyperlinks
    fn find_place(view: &SheetsView, sheet: usize, place: &str) -> Option<(usize, Range)>, else None;
    {
        view.find_place_inner(sheet, place)
    }

    fn set_link(view: &mut SheetsView, sheet: usize, range: Range, address: Option<&str>) -> Result<(), String>, else Ok(());
    {
        view.set_link_inner(sheet, range, address)
    }

    fn set_link_tip(view: &mut SheetsView, sheet: usize, at: CellRef, tip: &str) -> (), else ();
    {
        view.set_link_tip_inner(sheet, at, tip);
    }

    // ── Conditional formatting, data validation and table editing
    fn conditional_rules(view: &SheetsView, sheet: usize) -> Vec<RuleView>, else Vec::new();
    {
        view.conditional_rules_inner(sheet)
    }

    fn split_rules(view: &SheetsView, sheet: usize, limit: usize) -> Vec<SplitRule>, else Vec::new();
    {
        view.split_rules_inner(sheet, limit)
    }

    fn join_rule(view: &mut SheetsView, sheet: usize, id: &str) -> Result<(), String>, else Ok(());
    {
        view.join_rule_inner(sheet, id)
    }

    fn set_conditional_json(view: &mut SheetsView, sheet: usize, id: Option<&str>, spec: serde_json::Value) -> Result<Result<(), String>, String>, else Ok(Ok(()));
    {
        let spec: RuleSpec = serde_json::from_value(spec).map_err(|e| e.to_string())?;
        Ok(view.set_conditional_inner(sheet, id, &spec))
    }

    fn delete_conditional(view: &mut SheetsView, sheet: usize, id: &str) -> Result<(), String>, else Ok(());
    {
        view.delete_conditional_inner(sheet, id)
    }

    fn set_validation_json(view: &mut SheetsView, sheet: usize, range: Range, spec: serde_json::Value) -> Result<Result<(), String>, String>, else Ok(Ok(()));
    {
        let spec: ValidationSpec = serde_json::from_value(spec).map_err(|e| e.to_string())?;
        Ok(view.set_validation_inner(sheet, range, &spec))
    }

    fn clear_validation(view: &mut SheetsView, sheet: usize, range: Range) -> Result<(), String>, else Ok(());
    {
        view.clear_validation_inner(sheet, range)
    }

    fn create_table(view: &mut SheetsView, sheet: usize, range: Range) -> Result<String, String>, else Err(String::new());
    {
        view.create_table_inner(sheet, range)
    }

    fn rename_table(view: &mut SheetsView, old: &str, new: &str) -> Result<(), String>, else Ok(());
    {
        view.rename_table_inner(old, new)
    }

    fn set_alt_text(view: &mut SheetsView, name: &str, alt: &AltText) -> Result<(), String>, else Ok(());
    {
        view.set_alt_text_inner(name, alt)
    }

    // ── Autofill
    fn fill_locked(view: &SheetsView, sheet: usize, source: Range, target: Option<Range>) -> bool, else false;
    {
        view.fill_locked_inner(sheet, source, target)
    }

    fn autofill(view: &mut SheetsView, sheet: usize, source: Range, target: Range) -> bool, else false;
    {
        view.autofill_inner(sheet, source, target)
    }

    fn autofill_double_click(view: &mut SheetsView, sheet: usize, source: Range) -> bool, else false;
    {
        view.autofill_double_click_inner(sheet, source)
    }

    // ── Sort and filter UI plans / editing
    fn sort_plan(view: &SheetsView, sheet: usize, range: Range) -> Result<SortPlan, String>, else Err(String::new());
    {
        view.sort_plan_inner(sheet, range)
    }

    fn sort_json(view: &mut SheetsView, sheet: usize, range: Range, keys: serde_json::Value, header: Option<bool>) -> Result<Result<(), String>, String>, else Ok(Ok(()));
    {
        let keys: Vec<SortKey> = serde_json::from_value(keys).map_err(|e| e.to_string())?;
        Ok(view.sort_inner(sheet, range, &keys, header))
    }

    fn filter_column(view: &SheetsView, sheet: usize, at: CellRef) -> Option<FilterColumn>, else None;
    {
        view.filter_column_inner(sheet, at)
    }

    fn toggle_filter(view: &mut SheetsView, sheet: usize, range: Range) -> Result<(), String>, else Ok(());
    {
        view.toggle_filter_inner(sheet, range)
    }

    fn set_filter_json(
        view: &mut SheetsView, sheet: usize, at: CellRef, off: &[String], condition: Option<serde_json::Value>
    ) -> Result<Result<(), String>, String>, else Ok(Ok(()));
    {
        let condition: Option<Condition> = match condition {
            Some(v) => Some(serde_json::from_value(v).map_err(|e| e.to_string())?),
            None => None,
        };
        Ok(view.around_shapes(sheet, |v| v.set_filter_inner(sheet, at, off, condition.as_ref())))
    }

    fn clear_filter(view: &mut SheetsView, sheet: usize, at: CellRef) -> Result<(), String>, else Ok(());
    {
        view.clear_filter_inner(sheet, at)
    }

    fn reapply_filter(view: &mut SheetsView, sheet: usize, at: CellRef) -> Result<(), String>, else Ok(());
    {
        view.reapply_filter_inner(sheet, at)
    }

    // ── Outline, grouping and hiding commands
    fn hide_lines(view: &mut SheetsView, sheet: usize, rows: bool, lines: RangeInclusive<u32>, hide: bool) -> Result<(), String>, else Ok(());
    {
        view.hide_lines_inner(sheet, rows, lines, hide)
    }

    fn group_lines(
        view: &mut SheetsView, sheet: usize, rows: bool, which: RangeInclusive<u32>, group: bool
    ) -> Result<(), String>, else Ok(());
    {
        view.group_lines_inner(sheet, rows, which, group)
    }

    fn fold_group(
        view: &mut SheetsView, sheet: usize, rows: bool, level: u8, start: u32, fold: bool
    ) -> Result<(), String>, else Ok(());
    {
        view.fold_group_inner(sheet, rows, level, start, fold)
    }

    fn show_levels(view: &mut SheetsView, sheet: usize, rows: bool, level: u8) -> Result<(), String>, else Ok(());
    {
        view.show_levels_inner(sheet, rows, level)
    }

    fn clear_outline(view: &mut SheetsView, sheet: usize) -> Result<(), String>, else Ok(());
    {
        view.clear_outline_inner(sheet)
    }

    fn set_summary(view: &mut SheetsView, sheet: usize, rows: bool, first: bool) -> Result<(), String>, else Ok(());
    {
        view.set_summary_inner(sheet, rows, first)
    }

    // ── Obscure worksheet functions
    fn obscure_fn(name: &str, list: &[Expr], cx: &mut Context<'_>) -> R, else {
        mark_deferred_call();
        Err("#NAME?")
    };
    {
        crate::functions::call_obscure(name, list, cx)
    }

    fn xmatch_regex_split(pattern: &str, list: &[V], reverse: bool) -> Result<Option<usize>, &'static str>, else {
        mark_deferred_call();
        Err("#NAME?")
    };
    {
        xmatch_regex_inner(pattern, list, reverse)
    }
}

fn xmatch_regex_inner(pattern: &str, list: &[V], reverse: bool) -> Result<Option<usize>, &'static str> {
    let regex = crate::functions::regex::Regex::new(pattern, false)?;
    for step in 0..list.len() {
        let i = if reverse { list.len() - step - 1 } else { step };
        match &list[i] {
            V::Err(e) => return Err(e),
            V::Text(s) if regex.find(&s.chars().collect::<Vec<_>>(), 0)?.is_some() => return Ok(Some(i)),
            _ => {}
        }
    }
    Ok(None)
}

/// Evaluates obscure worksheet functions through `on_demand!` in split WASM builds, or directly
/// in unsplit builds (native, `office-convert-wasm`).
pub(crate) fn eval_obscure(name: &str, list: &[Expr], cx: &mut Context<'_>) -> R {
    #[cfg(feature = "split-on-demand")]
    {
        obscure_fn(name, list, cx)
    }
    #[cfg(not(feature = "split-on-demand"))]
    {
        crate::functions::call_obscure(name, list, cx)
    }
}

/// Evaluates `XMATCH` regex mode (mode 3) through `on_demand!` in split WASM builds, or directly
/// in unsplit builds.
pub(crate) fn xmatch_regex(pattern: &str, list: &[V], reverse: bool) -> Result<Option<usize>, &'static str> {
    #[cfg(feature = "split-on-demand")]
    {
        xmatch_regex_split(pattern, list, reverse)
    }
    #[cfg(not(feature = "split-on-demand"))]
    {
        xmatch_regex_inner(pattern, list, reverse)
    }
}

/// The outline of each preset shape in a box `w` by `h` pixels (JSON), for choosing one.
pub fn shape_outlines(w: f64, h: f64) -> Option<String> {
    outlines(w, h)
}

pub fn set_page_setup_from_json(view: &mut SheetsView, sheet: usize, patch: serde_json::Value) -> Result<Result<(), String>, String> {
    set_page_setup_json(view, sheet, patch)
}

pub fn header_items_from_json(
    view: &mut SheetsView,
    host: &mut dyn Measurer,
    sheet: usize,
    place: &str,
    fields: &str,
    width: f64,
) -> Result<String, String> {
    header_items_json(view, host, sheet, place, fields, width)
}

pub fn set_chart_from_json(view: &mut SheetsView, sheet: usize, index: usize, patch: serde_json::Value) -> Result<bool, String> {
    set_chart_json(view, sheet, index, patch)
}

pub fn protect_from_json(view: &mut SheetsView, sheet: usize, draft: serde_json::Value) -> Result<Result<(), String>, String> {
    protect_json(view, sheet, draft)
}

pub fn comment_from_json(view: &mut SheetsView, sheet: usize, op: serde_json::Value) -> Result<Result<(), String>, String> {
    comment_json(view, sheet, op)
}

pub fn set_conditional_from_json(
    view: &mut SheetsView,
    sheet: usize,
    id: Option<&str>,
    spec: serde_json::Value,
) -> Result<Result<(), String>, String> {
    set_conditional_json(view, sheet, id, spec)
}

pub fn set_validation_from_json(
    view: &mut SheetsView,
    sheet: usize,
    range: Range,
    spec: serde_json::Value,
) -> Result<Result<(), String>, String> {
    set_validation_json(view, sheet, range, spec)
}

pub fn sort_from_json(
    view: &mut SheetsView,
    sheet: usize,
    range: Range,
    keys: serde_json::Value,
    header: Option<bool>,
) -> Result<Result<(), String>, String> {
    sort_json(view, sheet, range, keys, header)
}

pub fn set_filter_from_json(
    view: &mut SheetsView,
    sheet: usize,
    at: CellRef,
    off: &[String],
    condition: Option<serde_json::Value>,
) -> Result<Result<(), String>, String> {
    set_filter_json(view, sheet, at, off, condition)
}

/// Runs `f` while holding and settling slicers if the workbook has any and on-demand code is loaded.
pub fn with_slicers<R>(view: &mut SheetsView, takes_away: bool, f: impl FnOnce(&mut SheetsView) -> R) -> R {
    if !is_here() || !view.has_slicers() {
        return f(view);
    }
    view.begin_group();
    hold_slicers(view);
    let out = f(view);
    if takes_away {
        tidy_slicers(view);
    }
    settle_slicers(view);
    view.end_group();
    out
}

/// Whether the workbook as opened needs code from `office_sheets_on_demand.wasm` right away
/// (charts, comments/notes, or obscure formulas deferred during open).
pub fn needed(view: &SheetsView) -> bool {
    if view.has_deferred_eval() {
        return true;
    }
    view.sheets().iter().enumerate().any(|(i, s)| !s.charts.is_empty() || view.comment_els(i).next().is_some())
}

/// The looks of a sheet's pivot tables. A sheet without any never asks for the code.
pub(super) fn pivot_looks(doc: &Document, s: &Sheet) -> Vec<PivotLook> {
    let parts = || {
        let pkg = doc.package.as_ref()?;
        let parts = pkg.related(s.part.as_deref()?, "pivotTable").ok().filter(|p| !p.is_empty())?;
        Some(parts.iter().filter_map(|(_, p)| pkg.xml_shared(p).ok()).collect::<Vec<_>>())
    };
    parts().map_or_else(Vec::new, |roots| styled_pivots(doc, &roots))
}

impl SheetsView {
    /// Lets go of what was worked out for drawing, as more of what draws has loaded.
    pub fn draw_again(&mut self) {
        self.comments_sent = None;
        if is_here() && self.has_deferred_eval() {
            let keys: Vec<crate::CellKey> = self.calc.as_mut().map(|c| c.deferred.drain().collect()).unwrap_or_default();
            if !keys.is_empty() {
                self.recalculate_deferred(&keys);
                if self.saved != 0 {
                    self.others_changed = true;
                }
            }
        }
        self.changed(None);
    }

    /// Asks something of the workbook's pivot tables, or changes one: JSON both ways (see `pivot::ask`).
    /// Empty while the code that answers hasn't loaded.
    pub fn pivot(&mut self, host: &mut dyn Measurer, ask: &str) -> String {
        ask_pivots(self, host, ask)
    }

    /// How the cells of `range` look (JSON), for [`SheetsView::paint_format`]. `exact`: just those
    /// cells, also where they're all of a column or a row.
    pub fn copy_format(&mut self, sheet: usize, range: Range, exact: bool) -> Option<String> {
        read_look(self, sheet, range, exact)
    }

    /// Makes the cells of `at` look as copied, as one change. One cell's look goes on all of them, and
    /// a block's as a paste puts a block: once from the first cell, or over and over in a selection
    /// that's a whole number of blocks. Rows a filter hides stay as they are.
    /// `exact`: a block repeats to the end of `at`, also past the cells in use of a whole column.
    pub fn paint_format(&mut self, sheet: usize, at: Range, look: &str, exact: bool) -> bool {
        give_look(self, sheet, at, look, exact)
    }
}

fn paint(
    doc: &Document,
    ctx: &mut Ctx,
    drawn: &mut Graphics,
    labels: &mut Labels,
    sheet: usize,
    picture: &SheetPicture,
    (w, h): (f64, f64),
) -> Option<Vec<Item>> {
    if let Some(own) = picture.xml.get().filter(|own| own.local != "graphicFrame") {
        let mut el = as_slide_shape(own.clone(), ns::XDR);
        slicers::draw_in(doc, ctx, labels, sheet, &mut el);
        return placed(doc, ctx, drawn, "", el, (w, h));
    }
    let source = picture.source.as_ref()?;
    let xml = doc.package.as_ref()?.xml_shared(&source.part).ok()?;
    let el = if source.is_legacy() {
        controls::shape(doc, ctx, sheet, xml.root.elements().nth(source.index as usize)?, (w, h))
    } else {
        let el = drawings::drawn_shape(&xml.root, source)?;
        if drawings::slicer_of(el).is_some() {
            slicers::shape(doc, ctx, labels, sheet, el, (w, h))?
        } else if el.local == "graphicFrame" {
            let data = el.path(ns::A, &["graphic", "graphicData"])?;
            let size = (Emu((w * EMU_PX).round() as i64), Emu((h * EMU_PX).round() as i64));
            return Some(office_slides::view::paint_diagram(doc, ctx, drawn, &source.part, data, size, (w, h)));
        } else {
            let mut el = as_slide_shape(el.clone(), ns::XDR);
            slicers::draw_in(doc, ctx, labels, sheet, &mut el);
            el
        }
    };
    placed(doc, ctx, drawn, &source.part, el, (w, h))
}

/// Draws a shape of the drawing `part` in a box of its own.
fn placed(doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, part: &str, mut el: Element, (w, h): (f64, f64)) -> Option<Vec<Item>> {
    // Where it is comes from the cells it's anchored to, not from the place saved with it.
    let props = el.child_mut(ns::P, if el.local == "grpSp" { "grpSpPr" } else { "spPr" })?;
    if props.child(ns::A, "xfrm").is_none() {
        props.children.insert(0, Node::Element(Element::new(ns::A, "xfrm")));
    }
    let xfrm = props.child_mut(ns::A, "xfrm")?;
    // The cells are those of the box it takes up on the sheet when that's turned on its side.
    let turned = xfrm.attr("rot").and_then(|r| r.parse::<i64>().ok()).unwrap_or(0).rem_euclid(180 * 60_000);
    let sideways = (45 * 60_000..135 * 60_000).contains(&turned);
    let (own_w, own_h) = if sideways { (h, w) } else { (w, h) };
    let emu = |px: f64| ((px * EMU_PX).round() as i64).to_string();
    xfrm.children.retain(|n| !matches!(n, Node::Element(e) if matches!(e.local.as_str(), "off" | "ext")));
    let off = Element::new(ns::A, "off").with_attr("", "x", emu((w - own_w) / 2.0)).with_attr("", "y", emu((h - own_h) / 2.0));
    let ext = Element::new(ns::A, "ext").with_attr("", "cx", emu(own_w)).with_attr("", "cy", emu(own_h));
    xfrm.children.splice(0..0, [Node::Element(off), Node::Element(ext)]);
    office_slides::view::paint_drawing(doc, ctx, drawn, part, &el)
}

//! PowerPoint drawing and editing that only some decks or commands need (see
//! [`office_engine::on_demand`]): 3-D shapes, WordArt, charts, SmartArt diagrams, equations,
//! preset/custom shape geometry tables, handles, connector routing, format painter, looks/fills
//! editing, table cell merge/split/borders, comments, animations, clips, themes/designs/masters,
//! starter templates, and slide resizing.
//!
//! `scripts/engine.mjs` splits everything reached only through `split::*` into
//! `office_slides_on_demand.wasm`, along with the static geometry and math `.dat` tables.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;
use std::rc::Rc;
use std::sync::Arc;

use office_core::drawing::look::FillLook;
use office_core::drawing::{Color, Rgba};
use office_core::formats::common::{from_media_ref, media_ref};
use office_core::formats::diagram;
use office_core::formats::pptx;
use office_core::model::{ChartEdit, ChartGrouping, ChartKind, Document, Frame, FrameContent, Slide};
use office_core::opc::Package;
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item};
use office_engine::geometry::{self, Geometry, PathFill, ShapePath};
use office_engine::measure::Measurer;
use office_engine::on_demand;
use office_engine::para::{Ctx, StyleId, Styles};
use office_engine::pos::Path;
use serde_json::Value;

pub use office_engine::on_demand::{arrived, is_here, wanted};

use super::art::{Art, ArtSet};
use super::clips::{self, Clip, NewClip};
use super::comments::{self, CommentOp, CommentView};
use super::connect::{self, GivenPlaces, LinePreview};
use super::design::Design;
use super::draw::{Boxed, Drawer, SlideCtx};
use super::effects::Drawn;
use super::looks::LooksPatch;
use super::math::Placed;
use super::shapes::Adjusting;
use super::solid::Solid;
use super::table_cells::Border;
use super::text::{Paint, TextFlow};
use super::wordart::{Bent, Outlines, Warp};
use super::{SStep, SlidesView};
use crate::timing::{self, Build, Op as TimingOp, Playing, Start};

/// A quiet box where something is that hasn't loaded yet.
pub(super) fn placeholder(w: f64, h: f64) -> Item {
    Item::Path {
        x: 0.0,
        y: 0.0,
        d: if w > 4.0 && h > 4.0 { format!("M0 0H{0}V{1}H0Z", r(w), r(h)) } else { String::new() },
        fill: Some("rgba(127,127,127,0.06)".into()),
        stroke: Some("rgba(127,127,127,0.35)".into()),
        sw: 1.0,
        dash: "dash",
        ink: false,
    }
}

fn fmt_num(out: &mut String, n: f64) {
    let n = if n.abs() < 0.005 { 0.0 } else { n };
    write!(out, "{n:.2}").expect("writing to String");
    if out.as_bytes().last() == Some(&b'0') {
        out.pop();
        if out.as_bytes().last() == Some(&b'0') {
            out.pop();
        }
        if out.as_bytes().last() == Some(&b'.') {
            out.pop();
        }
    }
}

fn rect_geometry(w: f64, h: f64) -> Geometry {
    let mut d = String::with_capacity(48);
    d.push_str("M0,0L");
    fmt_num(&mut d, w);
    d.push_str(",0L");
    fmt_num(&mut d, w);
    d.push(',');
    fmt_num(&mut d, h);
    d.push_str("L0,");
    fmt_num(&mut d, h);
    d.push('Z');
    Geometry { paths: vec![ShapePath { d, fill: PathFill::Norm, stroke: true }], text_rect: (0.0, 0.0, w, h) }
}

/// Evaluates the five basic shape presets (`rect`, `line`, `straightConnector1`, `ellipse`,
/// `roundRect`) analytically without loading `presets.dat`. Returns `None` for any other preset,
/// `custGeom`, or non-numeric `roundRect` adjustment formula.
pub(super) fn basic_geometry(geom: &Element, w: f64, h: f64) -> Option<Geometry> {
    if geom.local.as_str() != "prstGeom" || !w.is_finite() || !h.is_finite() || w < 0.0 || h < 0.0 {
        return None;
    }
    let name = geom.attr("prst")?;
    let has_av = geom.child(ns::A, "avLst").is_some_and(|l| l.children_named(ns::A, "gd").next().is_some());
    match name {
        "rect" if !has_av => Some(rect_geometry(w, h)),
        "line" | "straightConnector1" if !has_av => {
            let mut d = String::with_capacity(32);
            d.push_str("M0,0L");
            fmt_num(&mut d, w);
            d.push(',');
            fmt_num(&mut d, h);
            let fill = if name == "line" { PathFill::Norm } else { PathFill::None };
            Some(Geometry { paths: vec![ShapePath { d, fill, stroke: true }], text_rect: (0.0, 0.0, w, h) })
        }
        "ellipse" if !has_av => {
            let (rx, ry) = (w / 2.0, h / 2.0);
            let (idx, idy) = (rx * std::f64::consts::FRAC_1_SQRT_2, ry * std::f64::consts::FRAC_1_SQRT_2);
            let mut d = String::with_capacity(128);
            d.push_str("M0,");
            fmt_num(&mut d, ry);
            let push_arc = |out: &mut String, x: f64, y: f64| {
                if rx > 0.0 && ry > 0.0 {
                    out.push('A');
                    fmt_num(out, rx);
                    out.push(',');
                    fmt_num(out, ry);
                    out.push_str(",0,0,1,");
                } else {
                    out.push('L');
                }
                fmt_num(out, x);
                out.push(',');
                fmt_num(out, y);
            };
            push_arc(&mut d, rx, 0.0);
            push_arc(&mut d, w, ry);
            push_arc(&mut d, rx, h);
            push_arc(&mut d, 0.0, ry);
            d.push('Z');
            Some(Geometry {
                paths: vec![ShapePath { d, fill: PathFill::Norm, stroke: true }],
                text_rect: (rx - idx, ry - idy, rx + idx, ry + idy),
            })
        }
        "roundRect" => {
            let mut adj = 16_667.0_f64;
            if let Some(list) = geom.child(ns::A, "avLst") {
                for gd in list.children_named(ns::A, "gd") {
                    if gd.attr("name") != Some("adj") {
                        return None;
                    }
                    let val = gd.attr("fmla")?.strip_prefix("val ")?.trim().parse::<f64>().ok()?;
                    if !val.is_finite() {
                        return None;
                    }
                    adj = val;
                }
            }
            let a = adj.clamp(0.0, 50_000.0);
            let x1 = w.min(h) * a / 100_000.0;
            let (x2, y2) = (w - x1, h - x1);
            let il = x1 * 29_289.0 / 100_000.0;
            let mut d = String::with_capacity(160);
            d.push_str("M0,");
            fmt_num(&mut d, x1);
            let push_corner = |out: &mut String, x: f64, y: f64| {
                if x1 > 0.0 {
                    out.push('A');
                    fmt_num(out, x1);
                    out.push(',');
                    fmt_num(out, x1);
                    out.push_str(",0,0,1,");
                } else {
                    out.push('L');
                }
                fmt_num(out, x);
                out.push(',');
                fmt_num(out, y);
            };
            let push_line = |out: &mut String, x: f64, y: f64| {
                out.push('L');
                fmt_num(out, x);
                out.push(',');
                fmt_num(out, y);
            };
            push_corner(&mut d, x1, 0.0);
            push_line(&mut d, x2, 0.0);
            push_corner(&mut d, w, x1);
            push_line(&mut d, w, y2);
            push_corner(&mut d, x2, h);
            push_line(&mut d, x1, h);
            push_corner(&mut d, 0.0, y2);
            d.push('Z');
            Some(Geometry { paths: vec![ShapePath { d, fill: PathFill::Norm, stroke: true }], text_rect: (il, il, w - il, h - il) })
        }
        _ => None,
    }
}

/// Evaluates `geom` at `(w, h)`, using the analytic fast path for basic shapes and falling back
/// to `office_slides_on_demand.wasm` for other presets and `custGeom`.
pub(super) fn geometry_of(geom: &Element, w: f64, h: f64) -> Option<Geometry> {
    if let Some(g) = basic_geometry(geom, w, h) {
        return Some(g);
    }
    full_geometry(geom, w, h)
}

/// Evaluates `geom`'s adjustment handles for basic shapes without loading `handles.dat`.
/// Returns `Some(handles)` when handled directly, `None` when `handles.dat` is needed.
pub(super) fn basic_handles(geom: &Element, w: f64, h: f64) -> Option<Vec<(f64, f64)>> {
    if geom.local.as_str() != "prstGeom" {
        return None;
    }
    match geom.attr("prst")? {
        "rect" | "ellipse" | "line" | "straightConnector1" => Some(Vec::new()),
        "roundRect" => {
            let mut adj = 16_667.0_f64;
            if let Some(list) = geom.child(ns::A, "avLst") {
                for gd in list.children_named(ns::A, "gd") {
                    if gd.attr("name") != Some("adj") {
                        return None;
                    }
                    let val = gd.attr("fmla")?.strip_prefix("val ")?.trim().parse::<f64>().ok()?;
                    if !val.is_finite() {
                        return None;
                    }
                    adj = val;
                }
            }
            let x1 = w.min(h) * adj.clamp(0.0, 50_000.0) / 100_000.0;
            Some(vec![(x1, 0.0)])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_geometry_matches_preset_table() {
        for preset in ["rect", "line", "straightConnector1", "ellipse", "roundRect"] {
            let el = Element::new(ns::A, "prstGeom").with_attr("", "prst", preset);
            let fast = basic_geometry(&el, 240.0, 120.0).expect(preset);
            let full = geometry::of(&el, 240.0, 120.0).expect(preset);
            assert_eq!(fast.paths, full.paths, "paths mismatch for {preset}");
            let (fl, ft, fr, fb) = fast.text_rect;
            let (gl, gt, gr, gb) = full.text_rect;
            assert!(
                (fl - gl).abs() < 0.01 && (ft - gt).abs() < 0.01 && (fr - gr).abs() < 0.01 && (fb - gb).abs() < 0.01,
                "text_rect mismatch for {preset}: {fast:?} vs {full:?}"
            );
        }
        let rounded = Element::new(ns::A, "prstGeom").with_attr("", "prst", "roundRect").with_child(
            Element::new(ns::A, "avLst").with_child(Element::new(ns::A, "gd").with_attr("", "name", "adj").with_attr(
                "",
                "fmla",
                "val 30000",
            )),
        );
        let fast = basic_geometry(&rounded, 200.0, 100.0).unwrap();
        let full = geometry::of(&rounded, 200.0, 100.0).unwrap();
        assert_eq!(fast.paths, full.paths);
        assert_eq!(basic_handles(&rounded, 200.0, 100.0).unwrap(), geometry::handles(&rounded, 200.0, 100.0));
    }
}

on_demand! {
    // ---- Geometry, shape gallery, handles & connectors ----

    fn full_geometry(geom: &Element, w: f64, h: f64) -> Option<Geometry>, else Some(rect_geometry(w, h));
    {
        match geometry::of(geom, w, h) {
            None if geom.is(ns::A, "prstGeom") => geometry::preset("rect", w, h, &[]),
            g => g,
        }
    }

    fn outlines(w: f64, h: f64) -> Option<String>, else None;
    {
        serde_json::to_string(&geometry::outlines(w, h)).ok()
    }

    fn edit_change_shape(view: &mut SlidesView, preset: &str) -> (), else ();
    {
        view.change_shape(preset);
    }

    fn read_adjust_handles(view: &mut SlidesView, host: &mut dyn Measurer) -> Vec<(f64, f64)>, else Vec::new();
    {
        view.adjust_handles_full(host)
    }

    fn read_adjusting(view: &mut SlidesView, host: &mut dyn Measurer, handle: usize, x: f64, y: f64) -> Option<Adjusting>, else None;
    {
        view.adjusting(host, handle, x, y)
    }

    fn edit_adjust(view: &mut SlidesView, id: u32, values: &[(String, f64)]) -> bool, else false;
    {
        view.adjust(id, values)
    }

    fn read_adjustments(view: &SlidesView, id: u32, preset: Option<&str>) -> Vec<(String, f64)>, else Vec::new();
    {
        view.adjustments(id, preset)
    }

    fn read_line_sites(view: &SlidesView) -> Vec<(String, Boxed, Vec<[f64; 2]>)>, else Vec::new();
    {
        view.sites()
    }

    fn read_line_dragged(view: &SlidesView, id: u32, side: usize, at: [f64; 2], to: Option<(u32, usize)>) -> Option<LinePreview>, else None;
    {
        view.end_dragged(id, side, at, to)
    }

    fn edit_line_end(view: &mut SlidesView, id: u32, side: usize, at: [f64; 2], to: Option<(u32, usize)>) -> bool, else false;
    {
        view.set_end(id, side, at, to)
    }

    fn read_lines_following(view: &SlidesView, ids: &[u32], dx: f64, dy: f64) -> Vec<LinePreview>, else Vec::new();
    {
        view.following(ids, dx, dy)
    }

    fn run_follow_lines(view: &SlidesView, before: &Slide, after: &mut Slide) -> (), else ();
    {
        view.follow_lines_inner(before, after);
    }

    fn run_follow_given(view: &mut SlidesView, given: Vec<GivenPlaces>) -> Vec<SStep>, else Vec::new();
    {
        view.follow_given_inner(given)
    }

    fn run_before_following(base: &[Frame], side: Vec<Frame>) -> Vec<Frame>, else side;
    {
        connect::before_following_inner(base, side)
    }

    fn run_connect_follow(base: &[Frame], frames: &mut [Frame]) -> (), else ();
    {
        connect::follow(base, frames, [&|f| f.shape.xfrm.clone(), &|f| f.shape.xfrm.clone()]);
    }

    // ---- 3-D shapes ----

    fn solid_parse(paint: &Paint, scene: Option<&Element>, look: Option<&Element>, with: Option<&Color>) -> Option<Solid>, else None;
    {
        Solid::parse(paint, scene, look, with)
    }

    fn solid_draw(solid: &Solid, drawn: Drawn, fill: Option<Rgba>, b: &Boxed, styles: &Styles) -> Drawn, else drawn;
    {
        let size = |s| styles.get(StyleId(s)).font.size as f64 / 100.0;
        solid.draw(drawn, fill, b, &size)
    }

    // ---- WordArt ----

    fn wordart_draw(ctx: &mut Ctx, flow: &TextFlow, warp: &Warp, w: f64, h: f64, outlines: &mut Outlines) -> Option<Bent>, else None;
    {
        crate::view::wordart::draw(ctx, flow, warp, w, h, outlines)
    }

    fn wordart_dressed(d: &mut Drawer, bent: Bent, part: Option<&str>, space: &Boxed) -> Vec<(usize, Item)>, else Vec::new();
    {
        d.dressed_inner(bent, part, space)
    }

    // ---- Charts ----

    fn chart_draw(
        ctx: &mut Ctx,
        doc: &Document,
        paint: &Paint,
        source: (&str, &[ChartEdit]),
        picture: bool,
        b: Boxed,
        build: Option<Build>,
    ) -> Option<Item>, else Some(placeholder(b.w, b.h));
    {
        crate::view::chart::draw(ctx, doc, paint, source, picture, b, build)
    }

    fn chart_has_series(doc: &Document, target: &str, edits: &[ChartEdit]) -> bool, else true;
    {
        doc.package
            .as_ref()
            .and_then(|pkg| pptx::chart::edited(pkg, target, edits))
            .is_some_and(|xml| crate::view::chart::has_series(&xml.root))
    }

    fn read_chart_info(view: &SlidesView, slide: usize, id: u32) -> Option<String>, else None;
    {
        serde_json::to_string(&view.chart_info(slide, id)).ok()
    }

    fn edit_insert_chart(view: &mut SlidesView, kind: &Value, grouping: &Value) -> Option<String>, else None;
    {
        let kind: ChartKind = serde_json::from_value(kind.clone()).ok()?;
        let grouping: Option<ChartGrouping> = serde_json::from_value(grouping.clone()).ok()?;
        Some(view.insert_chart(kind, grouping.unwrap_or_default()).to_string())
    }

    fn edit_chart_cmd(view: &mut SlidesView, id: u32, edit: &Value) -> bool, else false;
    {
        let Ok(edit) = serde_json::from_value::<ChartEdit>(edit.clone()) else { return false };
        view.edit_chart(id, edit)
    }

    // ---- SmartArt diagrams ----

    fn draw_diagram(
        d: &mut Drawer,
        sctx: &SlideCtx,
        part: &str,
        data: &Element,
        size: (Emu, Emu),
        b: &Boxed,
        built: bool,
    ) -> Option<Vec<Item>>, else Some(vec![placeholder(b.w, b.h)]);
    {
        let pkg = d.doc.package.as_ref()?;
        let frames = d.graphics.diagram(pkg, part, data, size);
        if frames.is_empty() {
            return None;
        }
        let drawing = diagram::drawing_part(pkg, part, data);
        let mut out = Vec::new();
        if !built {
            d.diagram(sctx, drawing.as_deref(), &frames, size, b, &mut out);
            return Some(out);
        }
        let named = |f: &Frame| f.origin.get().and_then(|o| o.attr("modelId")).map(str::to_string);
        for same in frames.chunk_by(|a, b| named(a).is_some() && named(a) == named(b)) {
            let mut items = Vec::new();
            d.diagram(sctx, drawing.as_deref(), same, size, b, &mut items);
            out.extend(crate::view::chart::part(d.ctx, named(&same[0]).unwrap_or_default(), items, None));
        }
        Some(out)
    }

    // ---- Office Math ----

    fn math_place(paint: &Paint, para: &Path, inline: u32, eq: &Element, px: f64, room: f64, color: Rgba) -> Option<(Placed, (f64, f64, f64))>, else None;
    {
        crate::view::math::place_inner(paint, (para, inline), eq, px, room, color)
    }

    fn math_paths(key: u64, scale: f64, layout: &office_math::Layout) -> office_math::CachedPaths, else Rc::new([]);
    {
        office_math::cached_paths(key, scale, layout)
    }

    fn paint_math(tag: &str, w: f64, h: f64) -> Vec<Item>, else vec![placeholder(w, h)];
    {
        crate::view::commands::paint_math_inner(tag, w, h)
    }

    fn math_font(bytes: Vec<u8>) -> bool, else false;
    {
        office_math::set_font(bytes)
    }

    fn math_clear_cache() -> (), else ();
    {
        office_math::clear_cache();
    }

    // ---- Table cells ----

    fn read_table_cells(view: &SlidesView) -> Option<String>, else None;
    {
        serde_json::to_string(&view.cells_look()).ok()
    }

    fn edit_merge_cells(view: &mut SlidesView) -> bool, else false;
    {
        view.merge_cells()
    }

    fn edit_split_cell(view: &mut SlidesView, rows: usize, cols: usize) -> bool, else false;
    {
        view.split_cell(rows, cols)
    }

    fn edit_fill_cells(view: &mut SlidesView, fill: &Value) -> bool, else false;
    {
        let Ok(fill) = serde_json::from_value::<FillLook>(fill.clone()) else { return false };
        view.fill_cells(&fill)
    }

    fn edit_cell_borders(view: &mut SlidesView, sides: &[String], line: &Value) -> bool, else false;
    {
        let Ok(line) = serde_json::from_value::<Option<Border>>(line.clone()) else { return false };
        view.set_borders(sides, line.as_ref())
    }

    // ---- Format painter ----

    fn read_look(view: &SlidesView) -> Option<String>, else None;
    {
        view.copy_format()
    }

    fn give_look(view: &mut SlidesView, look: &str, elsewhere: bool) -> bool, else false;
    {
        view.paint_format(look, elsewhere)
    }

    // ---- Looks & rich background editing ----

    fn read_selected_looks(view: &SlidesView) -> Option<String>, else None;
    {
        serde_json::to_string(&view.selected_looks()).ok()
    }

    fn edit_looks(view: &mut SlidesView, patch: &Value) -> bool, else false;
    {
        let Ok(patch) = serde_json::from_value::<LooksPatch>(patch.clone()) else { return false };
        view.set_looks(&patch)
    }

    fn edit_fill(view: &mut SlidesView, hex: Option<&str>) -> (), else ();
    {
        view.set_fill(hex);
    }

    fn edit_line(view: &mut SlidesView, hex: Option<&str>, width: Option<f64>) -> (), else ();
    {
        view.set_line(hex, width);
    }

    fn read_rich_background(view: &SlidesView, index: usize) -> Option<String>, else None;
    {
        serde_json::to_string(&view.background(index)).ok()
    }

    fn edit_background(view: &mut SlidesView, indexes: &[usize], fill: &Value) -> (), else ();
    {
        if let Ok(fill) = serde_json::from_value::<Option<FillLook>>(fill.clone()) {
            view.set_background(indexes, fill.as_ref());
        }
    }

    // ---- Video & audio clips ----

    fn read_clip(doc: &Document, part: Option<&str>, slide: &Slide, f: &Frame) -> Option<Clip>, else None;
    {
        clips::clip_of_inner(doc.package.as_ref(), part, slide, f)
    }

    fn edit_insert_clip(view: &mut SlidesView, clip: &Value) -> Option<String>, else None;
    {
        let clip: NewClip = serde_json::from_value(clip.clone()).ok()?;
        view.insert_clip(&clip).map(|id| id.to_string())
    }

    fn edit_play_clip(view: &mut SlidesView, id: u32, how: &Value) -> bool, else false;
    {
        let Ok(how) = serde_json::from_value::<Playing>(how.clone()) else { return false };
        view.play_clip(id, how)
    }

    fn edit_poster(view: &mut SlidesView, id: u32, media: &str) -> bool, else false;
    {
        view.set_poster(id, media)
    }

    fn read_clips_playing(slide: &Slide, copies: &[Frame], given: &[(u32, u32)]) -> Vec<(u32, Playing)>, else Vec::new();
    {
        clips::playing_in_inner(slide, copies, given)
    }

    fn edit_clips_add(slide: &mut Slide, clips_list: &[(u32, Playing)]) -> (), else ();
    {
        clips::add_to_inner(slide, clips_list);
    }

    // ---- Themes, layouts, masters, starter templates & slide resize ----

    fn edit_apply_theme(view: &mut SlidesView, name: &str) -> Result<bool, String>, else Ok(false);
    {
        view.apply_theme(name).map_err(|e| e.to_string())
    }

    fn edit_apply_theme_bytes(view: &mut SlidesView, name: &str, bytes: Arc<[u8]>) -> Result<bool, String>, else Ok(false);
    {
        view.apply_theme_arc(name, bytes).map_err(|e| e.to_string())
    }

    fn edit_new_master(view: &mut SlidesView, bytes: &[u8]) -> Result<bool, String>, else Ok(false);
    {
        view.new_master(bytes).map_err(|e| e.to_string())
    }

    fn edit_add_template(view: &mut SlidesView, after: usize, template: &str) -> (), else ();
    {
        view.add_template(after, template);
    }

    fn edit_open_designs(view: &mut SlidesView) -> bool, else false;
    {
        view.edit_designs()
    }

    fn edit_load_designs(view: &mut SlidesView) -> (), else ();
    {
        view.load_designs();
    }

    fn edit_rename_design(view: &mut SlidesView, index: usize, name: &str) -> (), else ();
    {
        view.rename_design(index, name);
    }

    fn edit_insert_placeholder(view: &mut SlidesView, kind: &str) -> Option<u32>, else None;
    {
        view.insert_placeholder(kind)
    }

    fn edit_add_layout(view: &mut SlidesView, index: usize, copy: bool) -> bool, else false;
    {
        view.add_layout(index, copy)
    }

    fn edit_copy_master(view: &mut SlidesView, index: usize) -> bool, else false;
    {
        view.copy_master(index)
    }

    fn edit_move_master(view: &mut SlidesView, index: usize, to: usize) -> bool, else false;
    {
        view.move_master(index, to)
    }

    fn edit_delete_master(view: &mut SlidesView, index: usize) -> bool, else false;
    {
        view.delete_master(index)
    }

    fn edit_theme_color(view: &mut SlidesView, index: usize, slot: &str, hex: &str) -> bool, else false;
    {
        view.set_theme_color(index, slot, hex)
    }

    fn edit_theme_font(view: &mut SlidesView, index: usize, which: &str, name: &str) -> bool, else false;
    {
        view.set_theme_font(index, which, name)
    }

    fn edit_move_layout(view: &mut SlidesView, index: usize, to: usize) -> (), else ();
    {
        view.move_layout(index, to);
    }

    fn edit_delete_layout(view: &mut SlidesView, index: usize) -> bool, else false;
    {
        view.delete_layout(index)
    }

    fn edit_slide_size(view: &mut SlidesView, width: i64, height: i64, fill: bool) -> bool, else false;
    {
        view.set_size(width, height, fill)
    }

    fn pack_chart_parts(pkg: &Package, parts: &[String]) -> Option<Vec<u8>>, else None;
    {
        crate::view::design::carry_parts(pkg, parts)
    }

    fn import_chart_parts(view: &SlidesView, parts: &[String], carried: &[u8]) -> Option<((Design, Design), Vec<String>)>, else None;
    {
        view.bring_parts(parts, carried)
    }

    fn adopt_chart_parts(view: &mut SlidesView, parts: &[String], carried: &[u8]) -> Option<Vec<String>>, else None;
    {
        view.adopt_parts(parts, carried)
    }

    // ---- Animations & comments ----

    fn edit_animate(view: &mut SlidesView, index: usize, op: &Value) -> Result<Vec<(usize, usize)>, String>, else Err("loading".into());
    {
        let op: TimingOp = serde_json::from_value(op.clone()).map_err(|e| e.to_string())?;
        view.animate(index, &op)
    }

    fn read_animations(view: &SlidesView, index: usize) -> Option<String>, else None;
    {
        serde_json::to_string(&view.animations(index)).ok()
    }

    fn run_timing_follow(was: &Slide, now: &mut Slide) -> (), else ();
    {
        timing::follow(was, now);
    }

    fn read_timing_built(slide: &Slide) -> HashMap<u32, Build>, else HashMap::new();
    {
        timing::built(slide)
    }

    fn read_timing_animates(slide: &Slide) -> bool, else true;
    {
        timing::animates(slide)
    }

    fn read_timing_sounds_named(slide: &Slide) -> Vec<String>, else Vec::new();
    {
        timing::sounds_named(slide)
    }

    fn run_timing_merge(
        base: &Slide,
        ours: &Slide,
        theirs: &Slide,
        frames: &[Frame],
        prefer: bool,
    ) -> Option<Option<Element>>, else None;
    {
        timing::merged(base, ours, theirs, frames, prefer)
    }

    fn run_timing_put(slide: &mut Slide, timing_el: Option<Element>) -> (), else ();
    {
        timing::put(slide, timing_el);
    }

    fn copy_timing_same(slide: &Slide, ids: &[u32]) -> Vec<(usize, Start, String)>, else Vec::new();
    {
        timing::copied(slide, ids, &mut |id| Some(id.to_string()))
    }

    fn copy_timing_media(view: &SlidesView, slide: &Slide, ids: &[u32], media_ids: &mut BTreeSet<String>) -> Vec<(usize, Start, String)>, else Vec::new();
    {
        timing::copied(slide, ids, &mut |id| {
            let media = crate::view::draw::related(view.doc.package.as_ref()?, slide.relationship_part().unwrap_or_default(), id)?;
            view.media(&media)?;
            view.media_type(&media)?;
            media_ids.insert(media.clone());
            Some(media_ref(&media))
        })
    }

    fn paste_timing_same(slide: &mut Slide, effects: &[(usize, Start, String)], ids: &[u32]) -> (), else ();
    {
        timing::paste(slide, effects, ids, &mut |id| Some(id.to_string()));
    }

    fn paste_timing_remap(slide: &mut Slide, effects: &[(usize, Start, String)], ids: &[u32], remap: &BTreeMap<String, String>) -> (), else ();
    {
        timing::paste(slide, effects, ids, &mut |id| Some(media_ref(remap.get(from_media_ref(id)?)?)));
    }

    fn collect_timing_sounds(effects: &[(usize, Start, String)], media_ids: &mut BTreeSet<String>) -> (), else ();
    {
        let mut heard = |id: &str| {
            media_ids.extend(from_media_ref(id).map(str::to_string));
            Some(id.to_string())
        };
        effects.iter().for_each(|(.., markup)| timing::sounds_in(markup, &mut heard));
    }

    fn edit_comment(view: &mut SlidesView, index: usize, op: &Value) -> Result<(), String>, else Err("loading".into());
    {
        let op: CommentOp = serde_json::from_value(op.clone()).map_err(|e| e.to_string())?;
        view.comment(index, &op)
    }

    fn read_comment_target(view: &SlidesView) -> Option<String>, else None;
    {
        serde_json::to_string(&view.comment_target()).ok()
    }

    fn read_commented_words(view: &mut SlidesView, host: &mut dyn Measurer) -> Option<String>, else None;
    {
        serde_json::to_string(&view.commented_words(host)).ok()
    }

    fn read_comment_views(slide: &Slide) -> Vec<CommentView>, else Vec::new();
    {
        comments::views(slide)
    }

    fn run_follow_cells(was: &Slide, now: &mut Slide) -> (), else ();
    {
        comments::follow_cells(was, now);
    }
}

// ---- Public wrappers for `office-slides-wasm` ----

pub fn shape_outlines(w: f64, h: f64) -> Option<String> {
    outlines(w, h)
}

pub fn change_shape(view: &mut SlidesView, preset: &str) {
    edit_change_shape(view, preset);
}

pub fn adjusting(view: &mut SlidesView, host: &mut dyn Measurer, handle: usize, x: f64, y: f64) -> Option<Adjusting> {
    read_adjusting(view, host, handle, x, y)
}

pub fn adjust(view: &mut SlidesView, id: u32, values: &[(String, f64)]) -> bool {
    edit_adjust(view, id, values)
}

pub fn adjustments(view: &SlidesView, id: u32, preset: Option<&str>) -> Vec<(String, f64)> {
    read_adjustments(view, id, preset)
}

pub fn line_sites(view: &SlidesView) -> Vec<(String, Boxed, Vec<[f64; 2]>)> {
    read_line_sites(view)
}

pub fn line_dragged(view: &SlidesView, id: u32, side: usize, at: [f64; 2], to: Option<(u32, usize)>) -> Option<LinePreview> {
    read_line_dragged(view, id, side, at, to)
}

pub fn set_end(view: &mut SlidesView, id: u32, side: usize, at: [f64; 2], to: Option<(u32, usize)>) -> bool {
    edit_line_end(view, id, side, at, to)
}

pub fn lines_following(view: &SlidesView, ids: &[u32], dx: f64, dy: f64) -> Vec<LinePreview> {
    read_lines_following(view, ids, dx, dy)
}

pub fn chart_info(view: &SlidesView, slide: usize, id: u32) -> Option<String> {
    read_chart_info(view, slide, id)
}

pub fn insert_chart(view: &mut SlidesView, kind: &Value, grouping: &Value) -> Option<String> {
    edit_insert_chart(view, kind, grouping)
}

pub fn edit_chart(view: &mut SlidesView, id: u32, edit: &Value) -> bool {
    edit_chart_cmd(view, id, edit)
}

pub fn set_math_font(bytes: Vec<u8>) -> bool {
    math_font(bytes)
}

pub fn clear_math_cache() {
    if is_here() {
        math_clear_cache();
    }
}

pub fn table_cells(view: &SlidesView) -> Option<String> {
    read_table_cells(view)
}

pub fn merge_cells(view: &mut SlidesView) -> bool {
    edit_merge_cells(view)
}

pub fn split_cell(view: &mut SlidesView, rows: usize, cols: usize) -> bool {
    edit_split_cell(view, rows, cols)
}

pub fn fill_cells(view: &mut SlidesView, fill: &Value) -> bool {
    edit_fill_cells(view, fill)
}

pub fn set_borders(view: &mut SlidesView, sides: &[String], line: &Value) -> bool {
    edit_cell_borders(view, sides, line)
}

pub fn copy_format(view: &SlidesView) -> Option<String> {
    read_look(view)
}

pub fn paint_format(view: &mut SlidesView, look: &str, elsewhere: bool) -> bool {
    give_look(view, look, elsewhere)
}

pub fn selected_looks(view: &SlidesView) -> Option<String> {
    read_selected_looks(view)
}

pub fn set_looks(view: &mut SlidesView, patch: &Value) -> bool {
    edit_looks(view, patch)
}

pub fn set_fill(view: &mut SlidesView, hex: Option<&str>) {
    edit_fill(view, hex);
}

pub fn set_line(view: &mut SlidesView, hex: Option<&str>, width: Option<f64>) {
    edit_line(view, hex, width);
}

pub fn set_background(view: &mut SlidesView, indexes: &[usize], fill: &Value) {
    edit_background(view, indexes, fill);
}

pub fn insert_clip(view: &mut SlidesView, clip: &Value) -> Option<String> {
    edit_insert_clip(view, clip)
}

pub fn play_clip(view: &mut SlidesView, id: u32, how: &Value) -> bool {
    edit_play_clip(view, id, how)
}

pub fn set_poster(view: &mut SlidesView, id: u32, media: &str) -> bool {
    edit_poster(view, id, media)
}

pub fn apply_theme(view: &mut SlidesView, name: &str) -> Result<bool, String> {
    edit_apply_theme(view, name)
}

pub fn apply_theme_bytes(view: &mut SlidesView, name: &str, bytes: Arc<[u8]>) -> Result<bool, String> {
    edit_apply_theme_bytes(view, name, bytes)
}

pub fn new_master(view: &mut SlidesView, bytes: &[u8]) -> Result<bool, String> {
    edit_new_master(view, bytes)
}

pub fn add_template(view: &mut SlidesView, after: usize, template: &str) {
    edit_add_template(view, after, template);
}

pub fn edit_designs(view: &mut SlidesView) -> bool {
    edit_open_designs(view)
}

pub fn load_designs(view: &mut SlidesView) {
    edit_load_designs(view);
}

pub fn rename_design(view: &mut SlidesView, index: usize, name: &str) {
    edit_rename_design(view, index, name);
}

pub fn insert_placeholder(view: &mut SlidesView, kind: &str) -> Option<u32> {
    edit_insert_placeholder(view, kind)
}

pub fn add_layout(view: &mut SlidesView, index: usize, copy: bool) -> bool {
    edit_add_layout(view, index, copy)
}

pub fn copy_master(view: &mut SlidesView, index: usize) -> bool {
    edit_copy_master(view, index)
}

pub fn move_master(view: &mut SlidesView, index: usize, to: usize) -> bool {
    edit_move_master(view, index, to)
}

pub fn delete_master(view: &mut SlidesView, index: usize) -> bool {
    edit_delete_master(view, index)
}

pub fn set_theme_color(view: &mut SlidesView, index: usize, slot: &str, hex: &str) -> bool {
    edit_theme_color(view, index, slot, hex)
}

pub fn set_theme_font(view: &mut SlidesView, index: usize, which: &str, name: &str) -> bool {
    edit_theme_font(view, index, which, name)
}

pub fn move_layout(view: &mut SlidesView, index: usize, to: usize) {
    edit_move_layout(view, index, to);
}

pub fn delete_layout(view: &mut SlidesView, index: usize) -> bool {
    edit_delete_layout(view, index)
}

pub fn set_size(view: &mut SlidesView, width: i64, height: i64, fill: bool) -> bool {
    edit_slide_size(view, width, height, fill)
}

pub fn animate(view: &mut SlidesView, index: usize, op: &Value) -> Result<Vec<(usize, usize)>, String> {
    edit_animate(view, index, op)
}

pub fn animations(view: &SlidesView, index: usize) -> String {
    let Some(slide) = view.slide(index) else { return "[]".into() };
    if !timing::has(slide) {
        return "[]".into();
    }
    read_animations(view, index).unwrap_or_else(|| "[]".into())
}

pub fn comment(view: &mut SlidesView, index: usize, op: &Value) -> Result<(), String> {
    edit_comment(view, index, op)
}

pub fn comment_target(view: &SlidesView) -> Option<String> {
    read_comment_target(view)
}

pub fn commented_words(view: &mut SlidesView, host: &mut dyn Measurer) -> String {
    if !view.shown().is_some_and(comments::has_any) {
        return "[]".into();
    }
    read_commented_words(view, host).unwrap_or_else(|| "[]".into())
}

/// Whether `doc` shows anything whose code loads on demand, so the app can load
/// `office_slides_on_demand.wasm` before the first paint.
pub fn needed(doc: &Document, art: &ArtSet) -> bool {
    if art.parts.values().any(art_needs_on_demand) {
        return true;
    }
    super::slides_of(doc).iter().any(|s| slide_needs_on_demand(doc, s))
}

fn art_needs_on_demand(a: &Art) -> bool {
    a.has_wordart || a.has_solid || frames_need_on_demand(None, None, &a.frames)
}

fn slide_needs_on_demand(doc: &Document, s: &Slide) -> bool {
    timing::has(s) || comments::has_any(s) || frames_need_on_demand(doc.package.as_ref(), s.relationship_part(), &s.frames)
}

fn frames_need_on_demand(pkg: Option<&Package>, part: Option<&str>, frames: &[Frame]) -> bool {
    frames.iter().any(|f| frame_needs_on_demand(pkg, part, f))
}

fn frame_needs_on_demand(pkg: Option<&Package>, part: Option<&str>, f: &Frame) -> bool {
    if connect::attached(f) != [None; 2] || clips::is_video(f).is_some() {
        return true;
    }
    if super::commands::frame_math_tag(f).is_some() {
        return true;
    }
    if let Some(sp_pr) = f.origin.get().and_then(|o| o.child(ns::P, "spPr")) {
        if sp_pr.child(ns::A, "scene3d").is_some() || sp_pr.child(ns::A, "sp3d").is_some() || sp_pr.child(ns::A, "custGeom").is_some() {
            return true;
        }
        if let Some(prst) = sp_pr.child(ns::A, "prstGeom") {
            if basic_geometry(prst, 100.0, 100.0).is_none() {
                return true;
            }
        }
    }
    if let Some(preset) = f.shape.preset.as_deref() {
        if !matches!(preset, "rect" | "line" | "straightConnector1" | "ellipse" | "roundRect") {
            return true;
        }
    }
    match &f.content {
        FrameContent::Group { frames } => frames_need_on_demand(pkg, part, frames),
        FrameContent::Shape { text: Some(body), .. } => {
            let warp = body
                .origin
                .get()
                .and_then(|o| o.child(ns::A, "bodyPr"))
                .and_then(|b| b.child(ns::A, "prstTxWarp"))
                .and_then(|w| w.attr("prst"))
                .is_some_and(|n| n != "textNoShape");
            if warp {
                return true;
            }
            body.paragraphs.iter().any(|p| {
                p.content.iter().any(|i| matches!(i, office_core::model::Inline::Raw { xml } if super::math::equation(xml).is_some()))
            })
        }
        FrameContent::Table { table } => table.rows.iter().flat_map(|r| &r.cells).any(|c| {
            c.blocks.iter().any(|b| match b {
                office_core::model::Block::Paragraph(p) => {
                    p.content.iter().any(|i| matches!(i, office_core::model::Inline::Raw { xml } if super::math::equation(xml).is_some()))
                }
                _ => false,
            })
        }),
        FrameContent::Raw { xml, chart_part, .. } => {
            if xml.path(ns::A, &["graphic", "graphicData"]).is_some_and(diagram::is_diagram) {
                return true;
            }
            pkg.is_some_and(|pkg| pptx::chart_source(pkg, part, xml, chart_part.as_deref()).is_some())
        }
        _ => false,
    }
}

#[cfg(test)]
pub use office_engine::on_demand::set_here;

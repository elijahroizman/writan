//! What an agent can do in a presentation, as main's `agents/slides.ts`: read it, see its
//! slides, and write and format text, move, resize, crop and restack shapes and pictures, add and
//! delete them, and add, move, copy and hide slides. Each edit is the editor's own command.
use super::*;
use office_engine::pos::{Path as EPath, Pos, Selection};
use office_slides::view::{Boxed, Element, TextPatch};

fn slide_prop() -> Value {
    json!({ "type": "integer", "description": "From 1." })
}
fn shape_prop() -> Value {
    json!({ "type": "string", "description": "Its id, like \"4\"." })
}
fn shapes_prop() -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "description": "Ids, like [\"4\", \"7\"]." })
}
fn color_prop() -> Value {
    json!({ "type": "string", "description": "Like \"#1F4E79\", or \"none\"." })
}
fn crop_sides() -> Value {
    json!({
        "left": { "type": "number", "description": "The share to crop, 0 to under 1." },
        "top": { "type": "number", "description": "The share to crop." },
        "right": { "type": "number", "description": "The share to crop." },
        "bottom": { "type": "number", "description": "The share to crop." },
    })
}

pub fn tools() -> Vec<Value> {
    vec![
        tool(
            "add_slide",
            "PowerPoint: adds a slide after `after`, or at the end, and returns its number and shapes. With `copy`, copies that slide and its notes to right after it instead.",
            json!({
                "document": doc_prop(),
                "after": { "type": "integer", "description": "0 for the start. Default: the end." },
                "layout": { "type": "string", "description": "As read_document lists them." },
                "title": { "type": "string", "description": "For the title placeholder." },
                "body": { "type": "string", "description": "For the body placeholder." },
                "copy": { "type": "integer", "description": "A slide to copy instead." },
            }),
            &["document"],
        ),
        tool(
            "edit_slide",
            "PowerPoint: changes a slide’s layout, whether the slideshow skips it, its notes, or its position. Give only what changes.",
            json!({
                "document": doc_prop(),
                "slide": slide_prop(),
                "layout": { "type": "string", "description": "As read_document lists them." },
                "hidden": { "type": "boolean", "description": "Skipped in the slideshow." },
                "notes": { "type": "string", "description": "Replaces the speaker notes." },
                "to": { "type": "integer", "description": "Its new number." },
            }),
            &["document", "slide"],
        ),
        tool(
            "delete_slide",
            "PowerPoint: deletes a slide.",
            json!({ "document": doc_prop(), "slide": slide_prop() }),
            &["document", "slide"],
        ),
        tool(
            "add_shape",
            "PowerPoint: adds a text box, shape or table in front of the others, and returns its id. It goes in the middle unless x and y are given.",
            merge(
                json!({
                    "document": doc_prop(),
                    "slide": slide_prop(),
                    "kind": { "type": "string", "enum": ["text box", "rectangle", "rounded rectangle", "oval", "triangle", "diamond", "star", "arrow", "line", "table"] },
                    "text": { "type": "string", "description": "Not for a line or table." },
                    "rows": { "type": "integer", "description": "Table: 1 to 50. Default 2." },
                    "columns": { "type": "integer", "description": "Table: 1 to 20. Default 2." },
                    "fill": color_prop(),
                    "outline": color_prop(),
                }),
                merge(box_props(), text_format()),
            ),
            &["document", "slide", "kind"],
        ),
        tool(
            "set_shape_text",
            "PowerPoint: replaces a shape’s text, keeping its formatting.",
            json!({ "document": doc_prop(), "slide": slide_prop(), "shape": shape_prop(), "text": { "type": "string", "description": "One paragraph per line." } }),
            &["document", "slide", "shape", "text"],
        ),
        tool(
            "set_table_text",
            "PowerPoint: writes cells of table `shape` from `row` and `column` on. The table grows to fit.",
            json!({
                "document": doc_prop(),
                "slide": slide_prop(),
                "shape": shape_prop(),
                "row": { "type": "integer", "description": "Default 1." },
                "column": { "type": "integer", "description": "Default 1." },
                "cells": { "type": "array", "items": { "type": "array", "items": { "type": "string" } }, "description": "Rows of cell text, like [[\"Dish\", \"Price\"]]." },
            }),
            &["document", "slide", "shape", "cells"],
        ),
        tool(
            "edit_shape",
            "PowerPoint: moves, resizes, rotates, flips or restacks a shape, sets its fill and outline, or sets its slideshow link. Give only what changes. Returns where it is and what it overlaps.",
            merge(
                json!({
                    "document": doc_prop(),
                    "slide": slide_prop(),
                    "shape": shape_prop(),
                    "keep_proportions": { "type": "boolean", "description": "With only width or height, scale the other. Default true." },
                    "rotation": { "type": "number", "description": "Degrees clockwise." },
                    "flip_horizontal": { "type": "boolean", "description": "Mirrored left to right." },
                    "flip_vertical": { "type": "boolean", "description": "Upside down." },
                    "layer": { "type": "string", "enum": ["front", "forward", "backward", "back"], "description": "forward and backward move one step." },
                    "fill": color_prop(),
                    "outline": color_prop(),
                    "outline_width": { "type": "number", "description": "In points." },
                    "link": { "type": "string", "description": "A web address, or \"\" for none." },
                }),
                box_props(),
            ),
            &["document", "slide", "shape"],
        ),
        tool(
            "crop_picture",
            "PowerPoint: crops a picture. `fit: \"fill\"` fills its frame without stretching. `fit: \"fit\"` shows it whole and shrinks the frame to match. Or give left, top, right and bottom.",
            merge(
                json!({
                    "document": doc_prop(),
                    "slide": slide_prop(),
                    "shape": shape_prop(),
                    "fit": { "type": "string", "enum": ["fill", "fit"] },
                    "keep": { "type": "string", "enum": ["center", "top", "bottom", "left", "right"], "description": "With fit \"fill\": the part to keep." },
                }),
                crop_sides(),
            ),
            &["document", "slide", "shape"],
        ),
        tool(
            "copy_shapes",
            "PowerPoint: copies shapes to `to_slide`, or onto the same slide, and returns the copies’ ids.",
            json!({ "document": doc_prop(), "slide": slide_prop(), "shapes": shapes_prop(), "to_slide": { "type": "integer", "description": "Default: the same slide." } }),
            &["document", "slide", "shapes"],
        ),
        tool(
            "group_shapes",
            "PowerPoint: groups shapes so they move together, and returns the group’s id.",
            json!({ "document": doc_prop(), "slide": slide_prop(), "shapes": merge(shapes_prop(), json!({ "description": "At least two." })) }),
            &["document", "slide", "shapes"],
        ),
        tool(
            "ungroup_shapes",
            "PowerPoint: splits a group into its shapes and returns their ids.",
            json!({ "document": doc_prop(), "slide": slide_prop(), "group": { "type": "string", "description": "The group’s id." } }),
            &["document", "slide", "group"],
        ),
        tool(
            "delete_shapes",
            "PowerPoint: deletes shapes.",
            json!({ "document": doc_prop(), "slide": slide_prop(), "shapes": shapes_prop() }),
            &["document", "slide", "shapes"],
        ),
    ]
}

// ── Reading

fn r(v: f64) -> i64 {
    v.round() as i64
}
fn pct(v: f64) -> String {
    format!("{}%", (v * 100.).round())
}
fn kind_name(k: &str) -> &str {
    match k {
        "text" => "text",
        "shape" => "shape",
        "connector" => "line",
        "image" => "picture",
        "table" => "table",
        "group" => "group",
        "other" => "object",
        other => other,
    }
}

/// One shape, as read_document and the edits' answers show it.
pub fn shape_line(el: &Element, depth: usize) -> String {
    let mut out = format!(
        "{}- shape \"{}\" {}{} “{}”",
        "  ".repeat(depth),
        el.id,
        kind_name(el.kind),
        el.placeholder
            .as_ref()
            .map(|p| format!(" ({p} placeholder)"))
            .unwrap_or_default(),
        el.name
    );
    let mut where_ = format!(
        "at x {}, y {}, {} × {}",
        r(el.x),
        r(el.y),
        r(el.width),
        r(el.height)
    );
    if el.rotation != 0. {
        where_.push_str(&format!(", turned {}°", r(el.rotation)));
    }
    if el.flip_horizontal || el.flip_vertical {
        let ways: Vec<&str> = [
            (el.flip_horizontal, "horizontally"),
            (el.flip_vertical, "vertically"),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, w)| w)
        .collect();
        where_.push_str(&format!(", flipped {}", ways.join(" and ")));
    }
    let mut looks = vec![where_];
    if let Some(c) = el.crop.filter(|c| c.iter().any(|v| *v > 0.0005)) {
        let sides: Vec<String> = [
            (c[0], "left"),
            (c[1], "top"),
            (c[2], "right"),
            (c[3], "bottom"),
        ]
        .into_iter()
        .filter(|(v, _)| *v != 0.)
        .map(|(v, s)| format!("{} {s}", pct(v)))
        .collect();
        looks.push(format!("cropped {}", sides.join(", ")));
    }
    if let Some(s) = &el.shape_style
        && el.kind != "text"
    {
        if s.fill_mode == "solid"
            && let Some(f) = &s.fill_color
        {
            looks.push(format!("fill {f}"));
        }
        if s.stroke_width > 0.
            && let Some(c) = &s.stroke_color
        {
            looks.push(format!("outline {c} {}pt", s.stroke_width));
        }
    }
    let t = el
        .text_style
        .as_ref()
        .or(el.table.as_ref().and_then(|t| t.text_style.as_ref()));
    if let Some(t) = t
        && (!el.text.is_empty() || el.table.is_some())
    {
        let mut f: Vec<String> = vec![];
        if let Some(ff) = &t.font_family {
            f.push(ff.clone());
        }
        if let Some(s) = t.font_size {
            f.push(format!("{s}pt"));
        }
        for (on, w) in [
            (t.bold, "bold"),
            (t.italic, "italic"),
            (t.underline, "underlined"),
        ] {
            if on {
                f.push(w.into());
            }
        }
        if let Some(c) = &t.color {
            f.push(c.clone());
        }
        if t.align != "left" {
            f.push(t.align.into());
        }
        looks.push(format!("text {}", f.join(" ")));
    }
    if let Some(t) = &el.table {
        looks.push(format!("{} rows × {} columns", t.rows, t.columns));
    }
    if let Some(url) = el.link.as_ref().and_then(|l| l.url.as_ref()) {
        looks.push(format!("links to {url}"));
    }
    out.push_str(&format!(": {}", looks.join("; ")));
    if !el.text.is_empty() {
        out.push_str(&format!(" — “{}”", el.text.replace('\n', " / ")));
    }
    out
}

fn elements(v: &mut SlidesView, host: &mut Host, i: usize) -> Vec<Element> {
    v.elements(host, i)
}

fn slide_lines(v: &mut SlidesView, host: &mut Host, i: usize) -> Vec<String> {
    let s = v.slide_infos().swap_remove(i);
    let mut out = vec![format!(
        "Slide {}{}{}",
        i + 1,
        s.layout_name
            .map(|l| format!(" (layout {l})"))
            .unwrap_or_default(),
        if s.hidden { " (hidden)" } else { "" }
    )];
    fn walk(out: &mut Vec<String>, els: &[Element], depth: usize) {
        for el in els {
            out.push(shape_line(el, depth));
            walk(out, &el.children, depth + 1);
        }
    }
    walk(&mut out, &elements(v, host, i), 1);
    if !s.notes.is_empty() {
        out.push(format!("  notes: {}", s.notes.replace('\n', " / ")));
    }
    out
}

pub fn read(c: &mut Copy, args: &Value, host: &mut Host) -> ToolResult<String> {
    let Some(Engine::Slides(v)) = c.engine.as_mut() else {
        return Err("This isn’t a presentation.".into());
    };
    let one = int_arg(args, "slide");
    if one.is_some() {
        slide_index(v, one)?;
    }
    let (w, h) = v.size();
    let layouts: Vec<String> = v.layout_infos().into_iter().map(|l| l.name).collect();
    let mut out = vec![
        format!(
            "{}, each {} × {} pixels (96 to an inch). Layouts: {}.",
            plural(v.slides().len(), "slide"),
            r(w),
            r(h),
            layouts.join(", ")
        ),
        "Shapes are listed back to front: a later one covers an earlier one where they overlap. view_document shows a slide as a picture.".into(),
    ];
    for i in 0..v.slides().len() {
        if one.is_some_and(|n| n != i as i64 + 1) {
            continue;
        }
        out.push(String::new());
        out.extend(slide_lines(v, host, i));
    }
    Ok(out.join("\n"))
}

pub fn find(c: &mut Copy, find: &str, match_case: bool, host: &mut Host) -> String {
    let Some(Engine::Slides(v)) = c.engine.as_mut() else {
        return String::new();
    };
    let mut total = 0;
    let mut places = vec![];
    let infos = v.slide_infos();
    for (i, info) in infos.iter().enumerate() {
        let mut add = |where_: String, text: &str| {
            if let Some((count, around)) = found(text, find, match_case) {
                total += count;
                places.push(format!(
                    "- {where_}{}: {around}",
                    if count > 1 {
                        format!(" ({count} times)")
                    } else {
                        String::new()
                    }
                ));
            }
        };
        fn walk(els: &[Element], i: usize, add: &mut dyn FnMut(String, &str)) {
            for el in els {
                if !el.text.is_empty() {
                    add(
                        format!("slide {}, shape \"{}\" “{}”", i + 1, el.id, el.name),
                        &el.text,
                    );
                }
                walk(&el.children, i, add);
            }
        }
        let els = elements(v, host, i);
        walk(&els, i, &mut add);
        if !info.notes.is_empty() {
            add(format!("slide {}, notes", i + 1), &info.notes);
        }
    }
    found_answer(find, &places, total)
}

pub fn slide_index(v: &SlidesView, n: Option<i64>) -> ToolResult<usize> {
    let len = v.slides().len();
    match n {
        Some(n) if n >= 1 && n as usize <= len => Ok(n as usize - 1),
        _ => Err(format!(
            "There’s no slide {}; the presentation has {len} (1 to {len}).",
            n.map(|n| n.to_string()).unwrap_or_default()
        )),
    }
}

/// A shape on a slide, anywhere in its groups, and the group it's in.
pub fn find_shape(
    v: &mut SlidesView,
    host: &mut Host,
    i: usize,
    id: &str,
) -> ToolResult<(Element, Option<Element>)> {
    fn walk(
        els: &[Element],
        group: Option<&Element>,
        id: &str,
    ) -> Option<(Element, Option<Element>)> {
        for el in els {
            if el.id == id {
                return Some((el.clone(), group.cloned()));
            }
            if let Some(hit) = walk(&el.children, Some(el), id) {
                return Some(hit);
            }
        }
        None
    }
    walk(&elements(v, host, i), None, id).ok_or_else(|| {
        format!(
            "Slide {} has no shape \"{id}\". read_document lists them.",
            i + 1
        )
    })
}

/// A shape that isn't inside a group.
fn top_shape(
    v: &mut SlidesView,
    host: &mut Host,
    i: usize,
    id: &str,
    doing: &str,
) -> ToolResult<Element> {
    let (el, group) = find_shape(v, host, i, id)?;
    if let Some(g) = group {
        return Err(format!(
            "Shape \"{id}\" is inside group \"{}\". To {doing} it on its own, ungroup the group first (ungroup_shapes), or {doing} the whole group.",
            g.id
        ));
    }
    Ok(el)
}

fn shape_ids(args: &Value) -> ToolResult<Vec<String>> {
    let list: Vec<String> = match args.get("shapes") {
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
            .collect(),
        Some(Value::String(s)) => s
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => vec![],
    };
    if list.is_empty() {
        return Err("Give shapes, a list of ids like [\"4\", \"7\"].".into());
    }
    Ok(list)
}

fn num_id(id: &str) -> u32 {
    id.parse().unwrap_or(u32::MAX)
}

/// What a shape overlaps, and whether it's off the slide.
fn surroundings(v: &mut SlidesView, host: &mut Host, i: usize, el: &Element) -> String {
    let (w, h) = v.size();
    let mut notes = vec![];
    let (right, bottom) = (el.x + el.width, el.y + el.height);
    if el.x < -1. || el.y < -1. || right > w + 1. || bottom > h + 1. {
        let inside = el.x < w && right > 0. && el.y < h && bottom > 0.;
        notes.push(
            if inside {
                "It runs off the edge of the slide."
            } else {
                "It’s off the slide, so it won’t show."
            }
            .to_owned(),
        );
    }
    let mut covers = vec![];
    for other in elements(v, host, i) {
        if other.id == el.id {
            continue;
        }
        let ow = right.min(other.x + other.width) - el.x.max(other.x);
        let oh = bottom.min(other.y + other.height) - el.y.max(other.y);
        if ow > 2. && oh > 2. && other.width * other.height < w * h * 0.8 {
            covers.push(format!("\"{}\" “{}”", other.id, other.name));
        }
    }
    if !covers.is_empty() {
        notes.push(format!("It overlaps {}.", covers.join(", ")));
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!("\n{}", notes.join(" "))
    }
}

/// The answer after a change to a shape: the shape as it is once everyone has the change.
fn after_shape(
    i: usize,
    id: String,
    surround: bool,
) -> impl FnOnce(&mut Copy, &mut Host) -> String {
    move |c, host| {
        let Some(Engine::Slides(v)) = c.engine.as_mut() else {
            return String::new();
        };
        shape_now(v, host, i, &id, surround)
    }
}
fn shape_now(v: &mut SlidesView, host: &mut Host, i: usize, id: &str, surround: bool) -> String {
    if i >= v.slides().len() {
        return String::new();
    }
    let Ok((hit, _)) = find_shape(v, host, i, id) else {
        return format!(
            "\nShape \"{id}\" isn’t on slide {} any more; someone else changed it. Read the slide again.",
            i + 1
        );
    };
    let order: Vec<String> = elements(v, host, i).into_iter().map(|e| e.id).collect();
    let layer = match order.iter().position(|o| o == id) {
        Some(at) if surround => format!("\nIt’s {} of {} from the back.", at + 1, order.len()),
        _ => String::new(),
    };
    format!(
        "\nSlide {}, now:\n{}{}{layer}",
        i + 1,
        shape_line(&hit, 1),
        if surround {
            surroundings(v, host, i, &hit)
        } else {
            String::new()
        }
    )
}
fn after_slide(i: usize) -> impl FnOnce(&mut Copy, &mut Host) -> String {
    move |c, host| match c.engine.as_mut() {
        Some(Engine::Slides(v)) if i < v.slides().len() => {
            format!("\n{}", slide_lines(v, host, i).join("\n"))
        }
        _ => String::new(),
    }
}

// ── Editing

/// Types `text` into a shape on the active slide, replacing what's there.
fn type_into(v: &mut SlidesView, host: &mut Host, id: &str, text: &str) -> ToolResult<()> {
    v.begin_edit(host, num_id(id), None);
    if v.selection()
        .editing
        .as_ref()
        .map(|e| e.frame.to_string())
        .as_deref()
        != Some(id)
    {
        return Err(format!("Shape \"{id}\" doesn’t hold text."));
    }
    v.select_all_text();
    type_lines(v, text);
    Ok(())
}
fn type_lines(v: &mut SlidesView, text: &str) {
    for (i, line) in text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .enumerate()
    {
        if i > 0 {
            v.enter();
        }
        if !line.is_empty() {
            v.insert_text(line);
        } else if i == 0 {
            v.delete_forward(false);
        }
    }
}

fn text_patch(args: &Value) -> ToolResult<TextPatch> {
    let mut p = TextPatch::default();
    if let Some(f) = str_arg(args, "font") {
        p.font_family = Some(f.into());
    }
    if let Some(s) = num_arg(args, "size") {
        if !(1. ..=400.).contains(&s) {
            return Err("Give a font size in points, from 1 to 400.".into());
        }
        p.font_size = Some(s);
    }
    p.bold = bool_arg(args, "bold");
    p.italic = bool_arg(args, "italic");
    p.underline = bool_arg(args, "underline");
    p.strikethrough = bool_arg(args, "strikethrough");
    if let Some(c) = str_arg(args, "color") {
        p.color = Some(format!("#{}", hex_color(c, "The color")?));
    }
    if let Some(a) = str_arg(args, "align") {
        if !["left", "center", "right", "justify"].contains(&a) {
            return Err("align is left, center, right or justify.".into());
        }
        p.align = Some(a.into());
    }
    Ok(p)
}
fn patch_empty(p: &TextPatch) -> bool {
    p.font_family.is_none()
        && p.font_size.is_none()
        && p.bold.is_none()
        && p.italic.is_none()
        && p.underline.is_none()
        && p.strikethrough.is_none()
        && p.color.is_none()
        && p.align.is_none()
}

fn preset(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "rectangle" | "rect" | "square" => "rect",
        "rounded rectangle" | "roundrect" => "roundRect",
        "oval" | "ellipse" | "circle" => "ellipse",
        "triangle" => "triangle",
        "diamond" => "diamond",
        "star" | "star5" => "star5",
        "arrow" | "right arrow" | "rightarrow" => "rightArrow",
        "line" => "line",
        _ => return None,
    })
}

fn check_size(args: &Value) -> ToolResult<()> {
    for k in ["width", "height"] {
        if num_arg(args, k).is_some_and(|v| v < 1.) {
            return Err("Width and height must be at least 1 pixel.".into());
        }
    }
    Ok(())
}

/// A color an agent gave, or "none" (Some(None)); checked before anything changes.
fn color_arg(args: &Value, k: &str, what: &str) -> ToolResult<Option<Option<String>>> {
    match str_arg(args, k) {
        None => Ok(None),
        Some(v) if v.trim().eq_ignore_ascii_case("none") => Ok(Some(None)),
        Some(v) => Ok(Some(Some(hex_color(v, what)?))),
    }
}

/// Where a new or moved shape goes: what's given, the rest from `el`.
fn box_from(args: &Value, el: &Element, keep: bool) -> (f64, f64, f64, f64) {
    let (w0, h0) = (num_arg(args, "width"), num_arg(args, "height"));
    let mut w = w0.unwrap_or(el.width);
    let mut h = h0.unwrap_or(el.height);
    if keep && el.width > 0. && el.height > 0. {
        if let (Some(w0), None) = (w0, h0) {
            h = el.height * w0 / el.width;
        }
        if let (None, Some(h0)) = (w0, h0) {
            w = el.width * h0 / el.height;
        }
    }
    (
        num_arg(args, "x").unwrap_or(el.x),
        num_arg(args, "y").unwrap_or(el.y),
        w,
        h,
    )
}

/// Shows the agent on the shapes it changed, without leaving it typing in one.
fn pick(v: &mut SlidesView, ids: &[String]) {
    if v.selection().editing.is_some() {
        v.end_edit();
    }
    v.select_frames(ids.iter().map(|i| num_id(i)).collect());
}

/// The text of a shape on the active slide, paragraph by paragraph: path and text.
fn texts_of(v: &SlidesView, id: &str) -> Vec<(EPath, String)> {
    let id = num_id(id);
    v.slide_text()
        .into_iter()
        .filter(|(f, _, _)| *f == id)
        .map(|(_, p, t)| (p, t))
        .collect()
}
fn select_in(
    v: &mut SlidesView,
    id: &str,
    a: (&EPath, usize),
    f: (&EPath, usize),
) -> ToolResult<()> {
    let sel = Selection {
        anchor: Pos::new(a.0.clone(), a.1 as u32),
        focus: Pos::new(f.0.clone(), f.1 as u32),
    };
    if !v.select_text(num_id(id), sel) {
        return Err(format!("Shape \"{id}\" doesn’t hold text."));
    }
    Ok(())
}

fn set_box(
    v: &mut SlidesView,
    host: &mut Host,
    id: &str,
    (x, y, w, h): (f64, f64, f64, f64),
    rot: f64,
) {
    v.set_box(
        host,
        num_id(id),
        Boxed {
            x,
            y,
            w,
            h,
            rot,
            ..Default::default()
        },
    );
}

pub fn run(
    c: &mut Copy,
    name: &str,
    args: &Value,
    local: bool,
    host: &mut Host,
) -> ToolResult<Answer> {
    let Some(Engine::Slides(v)) = c.engine.as_mut() else {
        return Err("This isn’t a presentation.".into());
    };
    let v = &mut **v;
    match name {
        "set_shape_text" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            let id = need(str_arg(args, "shape"), "the shape")?.to_owned();
            v.set_active(i);
            top_shape(v, host, i, &id, "write in")?;
            let text = need(str_arg(args, "text"), "the text")?;
            v.begin_group();
            let r = type_into(v, host, &id, text);
            v.end_group();
            r?;
            Ok(Answer::text("Done.").then(after_shape(i, id, false)))
        }
        "format_text" => {
            let word_only: Vec<&str> = ["style", "highlight", "list", "line_spacing"]
                .into_iter()
                .filter(|k| args.get(*k).is_some())
                .collect();
            if !word_only.is_empty() {
                return Err(format!(
                    "{} {} for Word documents. In a presentation, format_text sets font, size, bold, italic, underline, strikethrough, color and align.",
                    word_only.join(", "),
                    if word_only.len() == 1 { "is" } else { "are" }
                ));
            }
            let i = slide_index(v, int_arg(args, "slide"))?;
            let id = need(str_arg(args, "shape"), "the shape")?.to_owned();
            v.set_active(i);
            let el = top_shape(v, host, i, &id, "format")?;
            let patch = text_patch(args)?;
            if patch_empty(&patch) {
                return Err("Give what to change: font, size, bold, italic, underline, strikethrough, color or align.".into());
            }
            let (from, to) = (int_arg(args, "from"), int_arg(args, "to"));
            let find = str_arg(args, "find").filter(|f| !f.is_empty());
            let table = el.kind == "table";
            if from.is_none() && to.is_none() && find.is_none() {
                pick(v, std::slice::from_ref(&id));
                if table {
                    v.table_text_style(&patch)
                } else {
                    v.text_style(&patch)
                }
                return Ok(Answer::text("Formatted.").then(after_shape(i, id, false)));
            }
            let paras = texts_of(v, &id);
            if paras.is_empty() {
                return Err(format!("Shape \"{id}\" doesn’t hold text."));
            }
            let a = from.unwrap_or(1);
            let b = to.unwrap_or(if from.is_some() {
                a
            } else {
                paras.len() as i64
            });
            if a < 1 || b as usize > paras.len() || a > b {
                return Err(format!(
                    "Shape \"{id}\" has {} (1 to {}).",
                    plural(paras.len(), "paragraph"),
                    paras.len()
                ));
            }
            let (a, b) = (a as usize, b as usize);
            let mut count = 0;
            v.begin_group();
            let result = (|| {
                if let Some(find) = find {
                    let q = lower(find);
                    for (path, t) in &paras[a - 1..b] {
                        let starts: Vec<usize> =
                            lower(t).match_indices(&q).map(|(i, _)| i).collect();
                        for s in starts {
                            select_in(v, &id, (path, s), (path, s + q.len()))?;
                            v.text_style(&patch);
                            count += 1;
                        }
                    }
                } else {
                    select_in(
                        v,
                        &id,
                        (&paras[a - 1].0, 0),
                        (&paras[b - 1].0, paras[b - 1].1.len()),
                    )?;
                    v.text_style(&patch);
                    count = 1;
                }
                pick(v, std::slice::from_ref(&id));
                Ok::<_, String>(())
            })();
            v.end_group();
            result?;
            if let Some(find) = find
                && count == 0
            {
                return Err(format!(
                    "“{find}” isn’t in {}.",
                    if a == 1 && b == paras.len() {
                        format!("shape \"{id}\"")
                    } else {
                        format!("those paragraphs of shape \"{id}\"")
                    }
                ));
            }
            let text = if find.is_some() {
                format!("Formatted {}.", plural_as(count, "match", "matches"))
            } else if a == b {
                format!("Formatted paragraph {a}.")
            } else {
                format!("Formatted paragraphs {a}–{b}.")
            };
            Ok(Answer::text(text).then(after_shape(i, id, false)))
        }
        "edit_shape" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            let id = need(str_arg(args, "shape"), "the shape")?.to_owned();
            v.set_active(i);
            let el = top_shape(v, host, i, &id, "change")?;
            // Moving, resizing, turning, flipping and restacking, checked.
            let fh = bool_arg(args, "flip_horizontal");
            let fv = bool_arg(args, "flip_vertical");
            let layer = str_arg(args, "layer");
            let moves = ["x", "y", "width", "height", "rotation"]
                .iter()
                .any(|k| num_arg(args, k).is_some())
                || fh.is_some()
                || fv.is_some()
                || layer.is_some();
            if moves {
                check_size(args)?;
                if let Some(l) = layer
                    && !["front", "forward", "backward", "back"].contains(&l)
                {
                    return Err("layer is front, forward, backward or back.".into());
                }
            }
            let fill = str_arg(args, "fill");
            let outline = str_arg(args, "outline");
            let width = num_arg(args, "outline_width");
            let link = str_arg(args, "link");
            let formats = fill.is_some() || outline.is_some() || width.is_some() || link.is_some();
            if (fill.is_some() || outline.is_some() || width.is_some()) && el.kind == "image" {
                return Err("A picture has no fill or outline here. Its link can be set.".into());
            }
            let fill_hex = color_arg(args, "fill", "The fill")?;
            let line_hex = color_arg(args, "outline", "The outline")?;
            if !moves && !formats {
                return Err("Give what to change: x, y, width, height, rotation, flip_horizontal, flip_vertical, layer, fill, outline, outline_width or link.".into());
            }
            v.begin_group();
            if moves {
                let b = box_from(args, &el, bool_arg(args, "keep_proportions") != Some(false));
                let rot = num_arg(args, "rotation").unwrap_or(el.rotation);
                if b.2 == el.width && b.3 == el.height && rot == el.rotation {
                    if b.0 != el.x || b.1 != el.y {
                        v.move_frames(host, &[num_id(&id)], b.0 - el.x, b.1 - el.y);
                    }
                } else {
                    set_box(v, host, &id, b, rot);
                }
                pick(v, std::slice::from_ref(&id));
                if fh.is_some_and(|f| f != el.flip_horizontal) {
                    v.flip(host, true);
                }
                if fv.is_some_and(|f| f != el.flip_vertical) {
                    v.flip(host, false);
                }
                if let Some(l) = layer {
                    v.restack(l);
                }
            }
            if formats {
                pick(v, std::slice::from_ref(&id));
                if let Some(f) = &fill_hex {
                    v.set_fill(f.as_deref());
                }
                if outline.is_some() || width.is_some() {
                    let none = matches!(line_hex, Some(None));
                    let w = if none {
                        Some(0.)
                    } else {
                        width.or_else(|| {
                            outline.map(|_| {
                                el.shape_style
                                    .as_ref()
                                    .map_or(1., |s| s.stroke_width)
                                    .max(1.)
                            })
                        })
                    };
                    v.set_line(line_hex.clone().flatten().as_deref(), w);
                }
                if let Some(l) = link {
                    let l = l.trim();
                    v.set_link(num_id(&id), (!l.is_empty()).then_some(l));
                }
            }
            v.end_group();
            Ok(Answer::text(if moves { "Moved." } else { "Formatted." })
                .then(after_shape(i, id, true)))
        }
        "crop_picture" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            let id = need(str_arg(args, "shape"), "the shape")?.to_owned();
            v.set_active(i);
            let el = top_shape(v, host, i, &id, "crop")?;
            let Some(media) = el.media.clone().filter(|_| el.kind == "image") else {
                return Err(format!("Shape \"{id}\" isn’t a picture."));
            };
            let fit = str_arg(args, "fit");
            let [l0, t0, r0, b0] = el.crop.unwrap_or([0.; 4]);
            let (x, y, w, h) = (el.x, el.y, el.width, el.height);
            let mut to = (x, y, w, h);
            let crop: [f64; 4];
            if let Some(fit) = fit.filter(|f| *f == "fill" || *f == "fit") {
                let size = v.media(&media).and_then(|b| {
                    image::ImageReader::new(std::io::Cursor::new(b.to_vec()))
                        .with_guessed_format()
                        .ok()?
                        .into_dimensions()
                        .ok()
                });
                let Some((nw, nh)) = size else {
                    return Err("Writan can’t read that picture’s size, so it can’t fit it. Give left, top, right and bottom instead.".into());
                };
                let a = nw as f64 / nh as f64;
                let f = w / h;
                if fit == "fill" {
                    let keep = str_arg(args, "keep").unwrap_or("center");
                    if a > f {
                        let cut = 1. - f / a;
                        let l = match keep {
                            "left" => 0.,
                            "right" => cut,
                            _ => cut / 2.,
                        };
                        crop = [l, 0., cut - l, 0.];
                    } else {
                        let cut = 1. - a / f;
                        let t = match keep {
                            "top" => 0.,
                            "bottom" => cut,
                            _ => cut / 2.,
                        };
                        crop = [0., t, 0., cut - t];
                    }
                } else {
                    crop = [0.; 4];
                    to = if a > f {
                        (x, y + (h - w / a) / 2., w, w / a)
                    } else {
                        (x + (w - h * a) / 2., y, h * a, h)
                    };
                }
            } else {
                if fit.is_some() {
                    return Err("fit is \"fill\" or \"fit\".".into());
                }
                let side = |k: &str, now: f64| -> ToolResult<f64> {
                    match num_arg(args, k) {
                        None => Ok(now),
                        Some(v) if (0. ..1.).contains(&v) => Ok(v),
                        Some(_) => Err(format!(
                            "{k} is a share of the picture, from 0 to under 1, like 0.1."
                        )),
                    }
                };
                crop = [
                    side("left", l0)?,
                    side("top", t0)?,
                    side("right", r0)?,
                    side("bottom", b0)?,
                ];
                if crop[0] + crop[2] > 0.98 || crop[1] + crop[3] > 0.98 {
                    return Err("That would cut away the whole picture.".into());
                }
                let iw = w / (1. - l0 - r0).max(0.01);
                let ih = h / (1. - t0 - b0).max(0.01);
                let (ix, iy) = (x - l0 * iw, y - t0 * ih);
                to = (
                    ix + crop[0] * iw,
                    iy + crop[1] * ih,
                    iw * (1. - crop[0] - crop[2]),
                    ih * (1. - crop[1] - crop[3]),
                );
            }
            v.crop_picture(
                num_id(&id),
                crop,
                Boxed {
                    x: to.0,
                    y: to.1,
                    w: to.2,
                    h: to.3,
                    ..Default::default()
                },
            );
            pick(v, std::slice::from_ref(&id));
            Ok(Answer::text("Cropped.").then(after_shape(i, id, true)))
        }
        "add_shape" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            let kind = need(str_arg(args, "kind"), "the kind")?
                .trim()
                .to_lowercase();
            let text = str_arg(args, "text");
            v.set_active(i);
            let patch = text_patch(args)?;
            check_size(args)?;
            let fill_hex = color_arg(args, "fill", "The fill")?;
            let line_hex = color_arg(args, "outline", "The outline")?;
            let table = kind == "table";
            if table {
                let rows = int_arg(args, "rows").unwrap_or(2);
                let cols = int_arg(args, "columns").unwrap_or(2);
                if !(1..=50).contains(&rows) || !(1..=20).contains(&cols) {
                    return Err("A table has 1 to 50 rows and 1 to 20 columns.".into());
                }
            } else if !matches!(kind.as_str(), "text box" | "textbox" | "text")
                && preset(&kind).is_none()
            {
                return Err(format!(
                    "Writan has no shape “{kind}”. Kinds: text box, rectangle, rect, square, rounded rectangle, roundrect, oval, ellipse, circle, triangle, diamond, star, star5, arrow, right arrow, rightarrow, line, table."
                ));
            }
            v.begin_group();
            let result = (|| {
                let id = if matches!(kind.as_str(), "text box" | "textbox" | "text") {
                    v.insert_text_box()
                } else if table {
                    v.insert_table(
                        int_arg(args, "rows").unwrap_or(2) as u32,
                        int_arg(args, "columns").unwrap_or(2) as u32,
                    )
                } else {
                    v.insert_shape(preset(&kind).unwrap())
                }
                .to_string();
                let (el, _) = find_shape(v, host, i, &id)
                    .map_err(|_| format!("Writan has no shape “{kind}”."))?;
                let b = box_from(args, &el, false);
                if ["x", "y", "width", "height"]
                    .iter()
                    .any(|k| num_arg(args, k).is_some())
                {
                    let (sw, sh) = v.size();
                    let x = num_arg(args, "x").unwrap_or((sw - b.2) / 2.);
                    let y = num_arg(args, "y").unwrap_or((sh - b.3) / 2.);
                    set_box(v, host, &id, (x, y, b.2, b.3), 0.);
                }
                if let Some(t) = text.filter(|_| !table && kind != "line") {
                    type_into(v, host, &id, t)?;
                }
                pick(v, std::slice::from_ref(&id));
                if !patch_empty(&patch) {
                    if table {
                        v.table_text_style(&patch)
                    } else {
                        v.text_style(&patch)
                    }
                }
                if let Some(f) = &fill_hex {
                    v.set_fill(f.as_deref());
                }
                if let Some(l) = &line_hex {
                    v.set_line(l.as_deref(), if l.is_none() { Some(0.) } else { None });
                }
                Ok::<_, String>(id)
            })();
            v.end_group();
            let id = result?;
            Ok(
                Answer::text(format!("Added shape \"{id}\" on slide {}.", i + 1))
                    .then(after_shape(i, id, true)),
            )
        }
        "add_picture" => {
            slide_index(v, int_arg(args, "slide"))?;
            check_size(args)?;
            let (bytes, got_name) = word::picture_bytes(args, local)?;
            let (sw, sh) = v.size();
            let pic = crate::word_picture::prepare(bytes, (sw * 2.) as u32)
                .map_err(|_| "That isn’t a picture Writan can put on a slide.".to_string())?;
            let i = slide_index(v, int_arg(args, "slide"))?;
            v.set_active(i);
            v.begin_group();
            let id = v
                .insert_image(
                    pic.bytes,
                    pic.mime,
                    pic.width as f64,
                    pic.height as f64,
                    str_arg(args, "name").unwrap_or(&got_name),
                )
                .to_string();
            if ["x", "y", "width", "height"]
                .iter()
                .any(|k| num_arg(args, k).is_some())
                && let Ok((el, _)) = find_shape(v, host, i, &id)
            {
                let b = box_from(args, &el, true);
                let x = num_arg(args, "x").unwrap_or((sw - b.2) / 2.);
                let y = num_arg(args, "y").unwrap_or((sh - b.3) / 2.);
                set_box(v, host, &id, (x, y, b.2, b.3), 0.);
            }
            pick(v, std::slice::from_ref(&id));
            v.end_group();
            Ok(
                Answer::text(format!("Added picture \"{id}\" on slide {}.", i + 1))
                    .then(after_shape(i, id, true)),
            )
        }
        "set_table_text" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            let id = need(str_arg(args, "shape"), "the shape")?.to_owned();
            v.set_active(i);
            let el = top_shape(v, host, i, &id, "write in")?;
            let Some(t) = el.table.clone().filter(|_| el.kind == "table") else {
                return Err(format!("Shape \"{id}\" isn’t a table."));
            };
            let rows_in: Vec<Vec<String>> = match args.get("cells").and_then(Value::as_array) {
                Some(rows) if rows.iter().all(Value::is_array) => rows
                    .iter()
                    .map(|r| r.as_array().unwrap().iter().map(|c| c.as_str().map_or_else(|| if c.is_null() { String::new() } else { c.to_string() }, str::to_owned)).collect())
                    .collect(),
                _ => return Err("Give cells as a list of rows, like [[\"Dish\", \"Price\"], [\"Pad thai\", \"$12\"]].".into()),
            };
            let r0 = int_arg(args, "row").unwrap_or(1) - 1;
            let c0 = int_arg(args, "column").unwrap_or(1) - 1;
            if r0 < 0 || c0 < 0 {
                return Err("row and column count from 1.".into());
            }
            let (r0, c0) = (r0 as usize, c0 as usize);
            let rows = r0 + rows_in.len();
            let cols = c0 + rows_in.iter().map(Vec::len).max().unwrap_or(0);
            if rows > 50 || cols > 20 {
                return Err("A table has at most 50 rows and 20 columns.".into());
            }
            v.begin_group();
            let result = (|| {
                pick(v, std::slice::from_ref(&id));
                if rows > t.rows {
                    v.table_op("rows", Some(&rows.to_string()));
                }
                if cols > t.columns {
                    v.table_op("cols", Some(&cols.to_string()));
                }
                for (ri, row) in rows_in.iter().enumerate() {
                    for (ci, text) in row.iter().enumerate() {
                        let (r, c) = ((r0 + ri) as u32, (c0 + ci) as u32);
                        let paras: Vec<(EPath, String)> = texts_of(v, &id)
                            .into_iter()
                            .filter(|(p, _)| {
                                p.0.len() >= 4 && p.0[p.0.len() - 3] == r && p.0[p.0.len() - 2] == c
                            })
                            .collect();
                        let (Some(first), Some(last)) = (paras.first(), paras.last()) else {
                            continue;
                        };
                        select_in(v, &id, (&first.0, 0), (&last.0, last.1.len()))?;
                        if paras.len() > 1 || !first.1.is_empty() {
                            v.delete_forward(false);
                        }
                        type_lines(v, text);
                    }
                }
                pick(v, std::slice::from_ref(&id));
                Ok::<_, String>(())
            })();
            v.end_group();
            result?;
            let n: usize = rows_in.iter().map(Vec::len).sum();
            Ok(Answer::text(format!("Wrote {}.", plural(n, "cell")))
                .then(after_shape(i, id, false)))
        }
        "delete_shapes" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            let ids = shape_ids(args)?;
            v.set_active(i);
            for id in &ids {
                top_shape(v, host, i, id, "delete")?;
            }
            pick(v, &ids);
            v.delete_frames();
            Ok(Answer::text(format!(
                "Deleted {}.",
                plural(ids.len(), "shape")
            )))
        }
        "copy_shapes" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            let ids = shape_ids(args)?;
            let to = match int_arg(args, "to_slide") {
                None => i,
                n => slide_index(v, n)?,
            };
            v.set_active(i);
            for id in &ids {
                top_shape(v, host, i, id, "copy")?;
            }
            v.begin_group();
            pick(v, &ids);
            let made: ToolResult<Vec<String>> = if to == i {
                v.duplicate_frames();
                Ok(v.selection().frames.iter().map(u32::to_string).collect())
            } else {
                let json = v.copy_frames();
                v.set_active(to);
                if v.paste_frames(&json) {
                    Ok(v.selection().frames.iter().map(u32::to_string).collect())
                } else {
                    Err("Those shapes can’t be copied to another slide.".into())
                }
            };
            v.end_group();
            let made = made?;
            let list = made
                .iter()
                .map(|m| format!("\"{m}\""))
                .collect::<Vec<_>>()
                .join(", ");
            Ok(
                Answer::text(format!("Copied to slide {} as {list}.", to + 1)).then(
                    move |c, host| match c.engine.as_mut() {
                        Some(Engine::Slides(v)) => made
                            .iter()
                            .map(|m| shape_now(v, host, to, m, true))
                            .collect(),
                        _ => String::new(),
                    },
                ),
            )
        }
        "group_shapes" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            let ids = shape_ids(args)?;
            v.set_active(i);
            for id in &ids {
                top_shape(v, host, i, id, "group")?;
            }
            if ids.len() < 2 {
                return Err("Give at least two shapes to group.".into());
            }
            pick(v, &ids);
            v.group(host);
            let id = v
                .selection()
                .frames
                .first()
                .map(u32::to_string)
                .unwrap_or_default();
            Ok(Answer::text(format!("Grouped as shape \"{id}\".")).then(after_shape(i, id, false)))
        }
        "ungroup_shapes" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            let id = need(str_arg(args, "group"), "the group")?.to_owned();
            v.set_active(i);
            if top_shape(v, host, i, &id, "ungroup")?.kind != "group" {
                return Err(format!("Shape \"{id}\" isn’t a group."));
            }
            pick(v, std::slice::from_ref(&id));
            v.ungroup();
            let parts: Vec<String> = v.selection().frames.iter().map(u32::to_string).collect();
            let list = parts
                .iter()
                .map(|m| format!("\"{m}\""))
                .collect::<Vec<_>>()
                .join(", ");
            Ok(
                Answer::text(format!("Ungrouped into {list}.")).then(move |c, host| {
                    match c.engine.as_mut() {
                        Some(Engine::Slides(v)) => parts
                            .iter()
                            .map(|m| shape_now(v, host, i, m, false))
                            .collect(),
                        _ => String::new(),
                    }
                }),
            )
        }
        "add_slide" => {
            if let Some(copy) = int_arg(args, "copy") {
                let given: Vec<&str> = ["after", "layout", "title", "body"]
                    .into_iter()
                    .filter(|k| args.get(*k).is_some())
                    .collect();
                if !given.is_empty() {
                    return Err(format!(
                        "With copy, leave out {}: the copy goes after the slide it copies, as it is. Change it afterwards.",
                        given.join(", ")
                    ));
                }
                let i = slide_index(v, Some(copy))?;
                v.duplicate_slides(&[i]);
                return Ok(
                    Answer::text(format!("Copied slide {} as slide {}.", i + 1, i + 2))
                        .then(after_slide(i + 1)),
                );
            }
            let after: i64 = match int_arg(args, "after") {
                None => v.slides().len() as i64 - 1,
                Some(0) => -1,
                n => slide_index(v, n)? as i64,
            };
            let layouts = v.layout_infos();
            let layout = match str_arg(args, "layout") {
                Some(name) => Some(
                    layouts
                        .iter()
                        .find(|l| l.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| {
                            format!(
                                "No layout “{name}”. Layouts: {}.",
                                layouts
                                    .iter()
                                    .map(|l| l.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        })?,
                ),
                None => None,
            };
            v.begin_group();
            let result = (|| {
                v.add_slide(after.max(0) as usize, layout.map(|l| l.path.as_str()));
                if after < 0 {
                    v.move_slide(1, 0);
                }
                let i = (after + 1) as usize;
                v.set_active(i);
                let els = elements(v, host, i);
                let title = els
                    .iter()
                    .find(|e| matches!(e.placeholder.as_deref(), Some("title" | "ctrTitle")))
                    .map(|e| e.id.clone());
                let body = els
                    .iter()
                    .find(|e| matches!(e.placeholder.as_deref(), Some("body" | "subTitle" | "obj")))
                    .map(|e| e.id.clone());
                let (sw, sh) = v.size();
                // A layout without the placeholder (Blank) gets a text box for it instead.
                let boxed = |v: &mut SlidesView,
                             host: &mut Host,
                             text: &str,
                             y: f64,
                             h: f64,
                             size: f64|
                 -> ToolResult<()> {
                    let id = v.insert_text_box().to_string();
                    set_box(v, host, &id, (sw * 0.08, sh * y, sw * 0.84, sh * h), 0.);
                    type_into(v, host, &id, text)?;
                    v.select_all_text();
                    v.text_style(&TextPatch {
                        font_size: Some(size),
                        ..Default::default()
                    });
                    Ok(())
                };
                if let Some(t) = str_arg(args, "title") {
                    match &title {
                        Some(id) => type_into(v, host, id, t)?,
                        None => boxed(v, host, t, 0.08, 0.16, 36.)?,
                    }
                }
                if let Some(b) = str_arg(args, "body") {
                    match &body {
                        Some(id) => type_into(v, host, id, b)?,
                        None => boxed(v, host, b, 0.3, 0.6, 20.)?,
                    }
                }
                v.end_edit();
                Ok::<_, String>(())
            })();
            v.end_group();
            result?;
            let n = (after + 2) as usize;
            Ok(Answer::text(format!("Added slide {n}.")).then(after_slide(n - 1)))
        }
        "delete_slide" => {
            let i = slide_index(v, int_arg(args, "slide"))?;
            if v.slides().len() == 1 {
                return Err("That’s the only slide; a presentation needs one.".into());
            }
            v.delete_slides(&[i]);
            Ok(Answer::text(format!(
                "Deleted slide {}. The slides after it moved up one.",
                i + 1
            ))
            .then(|c, _| match c.engine.as_ref() {
                Some(Engine::Slides(v)) => format!("\n{} now.", plural(v.slides().len(), "slide")),
                _ => String::new(),
            }))
        }
        "edit_slide" => {
            let mut i = slide_index(v, int_arg(args, "slide"))?;
            let layout_name = str_arg(args, "layout");
            let hidden = bool_arg(args, "hidden");
            let notes = str_arg(args, "notes");
            let to = match int_arg(args, "to") {
                None => None,
                n => Some(slide_index(v, n)?),
            };
            if layout_name.is_none() && hidden.is_none() && notes.is_none() && to.is_none() {
                return Err("Give what to change: layout, hidden, notes or to.".into());
            }
            let layouts = v.layout_infos();
            let layout = match layout_name {
                Some(name) => Some(
                    layouts
                        .iter()
                        .find(|l| l.name.eq_ignore_ascii_case(name))
                        .ok_or_else(|| {
                            format!(
                                "No layout “{name}”. Layouts: {}.",
                                layouts
                                    .iter()
                                    .map(|l| l.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        })?,
                ),
                None => None,
            };
            v.begin_group();
            v.set_active(i);
            if let Some(l) = layout {
                v.apply_layout(&l.path);
            }
            if let Some(h) = hidden
                && h != v.slides()[i].hidden
            {
                v.toggle_hidden(&[i]);
            }
            if let Some(n) = notes {
                v.set_notes(i, n);
            }
            if let Some(to) = to
                && to != i
            {
                v.move_slide(i, to);
                i = to;
            }
            v.end_group();
            let moved = if to.is_some() {
                format!(" It’s slide {} now.", i + 1)
            } else {
                String::new()
            };
            Ok(Answer::text(format!("Done.{moved}")).then(after_slide(i)))
        }
        _ => Err(format!("{name} isn’t for presentations.")),
    }
}

pub fn replace(c: &mut Copy, find: &str, by: &str, match_case: bool) -> ToolResult<String> {
    if find.is_empty() {
        return Err("Give the text to find.".into());
    }
    if match_case {
        return Err("In a presentation, replace_text can’t match case. Leave match_case out, or use set_shape_text.".into());
    }
    let Some(Engine::Slides(v)) = c.engine.as_mut() else {
        return Err("This isn’t a presentation.".into());
    };
    let found = v.find(find);
    if found.is_empty() {
        return Ok(format!("“{find}” isn’t in the presentation."));
    }
    let matched = found.len();
    let changed = v.replace(&found, find, by);
    let left = matched.saturating_sub(changed);
    let s = |n: usize| if n == 1 { "" } else { "s" };
    Ok(if left > 0 {
        format!(
            "Replaced in {changed} shape{}. In {left} more, the text’s formatting changes partway through it, so it wasn’t replaced there; use set_shape_text.",
            s(changed)
        )
    } else {
        format!("Replaced in {changed} shape{}.", s(changed))
    })
}

// ── What changed, for wait_for_changes

pub struct SlideSnap {
    id: String,
    revision: u64,
    shapes: Vec<(String, String)>,
    order: Vec<String>,
    notes: String,
}

pub fn snapshot(v: &mut SlidesView, host: &mut Host) -> Vec<SlideSnap> {
    let infos = v.slide_infos();
    infos
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let els = elements(v, host, i);
            let mut shapes = vec![];
            fn walk(out: &mut Vec<(String, String)>, els: &[Element]) {
                for el in els {
                    out.push((
                        el.id.clone(),
                        shape_line(el, 0).trim_start_matches("- ").to_owned(),
                    ));
                    walk(out, &el.children);
                }
            }
            walk(&mut shapes, &els);
            SlideSnap {
                id: s.id,
                revision: s.revision,
                shapes,
                order: els.into_iter().map(|e| e.id).collect(),
                notes: s.notes,
            }
        })
        .collect()
}

/// What's different between two snapshots, slide by slide and shape by shape.
pub fn changes(a: &[SlideSnap], b: &[SlideSnap]) -> String {
    let mut out = vec![];
    let made = |id: &str| id.starts_with("new-");
    for (i, s) in a.iter().enumerate() {
        if !b.iter().any(|x| x.id == s.id) && !made(&s.id) {
            out.push(format!("Slide {} (as it was numbered) was deleted.", i + 1));
        }
    }
    if a.len() != b.len() {
        out.push(format!(
            "There are {} now, {} before.",
            plural(b.len(), "slide"),
            a.len()
        ));
    }
    for (i, s) in b.iter().enumerate() {
        let Some((oi, old)) = a.iter().enumerate().find(|(_, x)| x.id == s.id) else {
            out.push(if made(&s.id) {
                format!("Slide {} is new or changed (it was made in Writan, so it can’t be compared); read it again.", i + 1)
            } else {
                format!("Slide {} is new.", i + 1)
            });
            continue;
        };
        if old.revision == s.revision && old.notes == s.notes {
            continue;
        }
        let mut lines = vec![];
        for (sid, line) in &s.shapes {
            match old.shapes.iter().find(|(x, _)| x == sid) {
                None => lines.push(format!("  - added {line}")),
                Some((_, was)) if was != line => lines.push(format!("  - changed {line}")),
                _ => {}
            }
        }
        for (sid, line) in &old.shapes {
            if !s.shapes.iter().any(|(x, _)| x == sid) {
                lines.push(format!("  - deleted {line}"));
            }
        }
        if old.notes != s.notes {
            let n = clip(&s.notes, 300);
            lines.push(format!(
                "  notes now: {}",
                if n.is_empty() { "(none)".into() } else { n }
            ));
        }
        let kept: Vec<&String> = s.order.iter().filter(|x| old.order.contains(x)).collect();
        let was: Vec<&String> = old.order.iter().filter(|x| s.order.contains(x)).collect();
        if kept != was {
            lines.push(format!(
                "  restacked, back to front now: {}",
                s.order
                    .iter()
                    .map(|x| format!("\"{x}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if oi != i {
            out.push(format!("Slide {} moved to {}.", oi + 1, i + 1));
        }
        if !lines.is_empty() {
            out.push(format!("Slide {}:", i + 1));
            out.extend(lines);
        }
    }
    out.join("\n")
}

/// Where someone is in a presentation, from their presence.
pub fn describe(v: &mut SlidesView, at: &Value, host: &mut Host) -> String {
    let infos = v.slide_infos();
    let Some(i) = infos
        .iter()
        .position(|s| Some(s.id.as_str()) == at["slide"].as_str())
    else {
        return "on a slide this copy hasn’t caught up with".into();
    };
    let ids: Vec<String> = at["frames"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| f.to_string())
        .collect();
    let names: Vec<String> = elements(v, host, i)
        .into_iter()
        .filter(|e| ids.contains(&e.id))
        .map(|e| format!("\"{}\" “{}”", e.id, e.name))
        .collect();
    let typing = if at["e"].is_null() { "" } else { ", typing" };
    if names.is_empty() {
        format!("slide {}", i + 1)
    } else {
        format!("slide {}, shape {}{typing}", i + 1, names.join(", "))
    }
}

//! Changing a sheet's pictures and shapes. Behind the on-demand module's door with the pivot tables (`pivot::ask`).
//!
//! PowerPoint's code does most of it: the shapes go on a slide of their own ([`SlidesView::of_shapes`]), are changed
//! there as a slide's are, and what's different about them comes back as one [`super::CStep::Shapes`]. Where one is
//! comes from the cells it's anchored to.

use std::collections::HashSet;

use office_core::drawing::{alt, AltText};
use office_core::formats::common::{from_media_ref, media_ref, name_by_bytes, name_pictures};
use office_core::formats::diagram::as_slide_shape;
use office_core::formats::xlsx::shapes;
use office_core::model::{ChartAnchor, Frame, MediaData, Moves, Origin, Sheet, SheetPicture};
use office_core::xml::{ns, parse_element, Element, Node};
use office_engine::measure::Measurer;
use office_slides::view::{same_frame, Boxed, Held, Looks, LooksPatch, SlidesView, TextLook, TextOverlay, TextPatch};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::charts::picture_anchor;
use super::shape_steps::How;
use super::{Grid, SheetsView};

const EMU_PX: f64 = 9525.0;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Ask {
    /// What the selected ones look like: a `ShapesView`, or null.
    Look {
        sheet: usize,
        ids: Vec<u32>,
    },
    Set {
        sheet: usize,
        ids: Vec<u32>,
        patch: Box<Patch>,
    },
    /// Moves, sizes and turns them: each one's box before it's turned, in grid pixels, and its degrees.
    Place {
        sheet: usize,
        places: Vec<Place>,
    },
    Flip {
        sheet: usize,
        ids: Vec<u32>,
        horizontal: bool,
    },
    /// `front`, `forward`, `backward` or `back`.
    Restack {
        sheet: usize,
        ids: Vec<u32>,
        how: String,
    },
    Delete {
        sheet: usize,
        ids: Vec<u32>,
    },
    /// Cuts off shares of a picture's sides, for a new box.
    Crop {
        sheet: usize,
        crop: [f64; 4],
        to: Place,
    },
    /// Puts in a picture that's among the workbook's media.
    Picture {
        sheet: usize,
        media: String,
        name: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        #[serde(default)]
        alt: Option<AltText>,
    },
    /// A new shape, `ends` saying which ends of a line have an arrowhead, or a text box.
    New {
        sheet: usize,
        preset: Option<String>,
        ends: Option<[bool; 2]>,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        text: Option<String>,
        #[serde(default)]
        style: Box<TextPatch>,
        #[serde(default)]
        patch: Box<Patch>,
    },
    /// Makes them another shape, or a line another line.
    Preset {
        sheet: usize,
        ids: Vec<u32>,
        preset: String,
    },
    /// What one would be with its handle `handle` dragged to a place on the sheet, or null.
    Adjusting {
        sheet: usize,
        id: u32,
        handle: usize,
        x: f64,
        y: f64,
    },
    Adjust {
        sheet: usize,
        id: u32,
        values: Vec<(String, f64)>,
    },
    Group {
        sheet: usize,
        ids: Vec<u32>,
    },
    Ungroup {
        sheet: usize,
        ids: Vec<u32>,
    },
    /// Changes how all their text looks, or what one says, a line for each paragraph.
    Text {
        sheet: usize,
        ids: Vec<u32>,
        patch: Box<TextPatch>,
        says: Option<String>,
    },
    /// The clipboard has what PowerPoint's does.
    Copy {
        sheet: usize,
        ids: Vec<u32>,
    },
    /// Puts copied ones with the corner of all of them at a place, and gives their numbers.
    Paste {
        sheet: usize,
        shapes: String,
        x: f64,
        y: f64,
    },
    /// Changes the text of one, from a place in it, and gives the place after: a `Writing`, or null when it's gone.
    Write {
        sheet: usize,
        held: Box<Held>,
        act: Act,
    },
    /// Several of these on one sheet, which they don't say, as one change.
    All {
        sheet: usize,
        ops: Vec<Value>,
    },
}

/// What someone does in a shape's text, as a slide's commands say it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "cmd")]
pub enum Act {
    /// Starts at a place on the sheet, or with all of it selected.
    BeginEdit {
        at: Option<(f64, f64)>,
    },
    TextClick {
        x: f64,
        y: f64,
        extend: bool,
        count: u32,
    },
    TextDrag {
        x: f64,
        y: f64,
    },
    InsertText {
        text: String,
    },
    Backspace {
        word: bool,
    },
    DeleteText {
        word: bool,
    },
    Enter,
    LineBreak,
    Tab {
        shift: bool,
    },
    MoveCaret {
        to: String,
        extend: bool,
    },
    SelectAllText,
    TextStyle {
        patch: TextPatch,
    },
    /// Only where the caret is, as after an undo.
    Look,
}

/// Someone's place in a shape's text, and where that shows.
#[derive(Serialize)]
struct Writing {
    held: Held,
    overlay: Option<TextOverlay>,
    /// What's selected.
    copied: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Place {
    id: u32,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// As it is, when that's not said.
    #[serde(default)]
    rot: Option<f64>,
}

/// A change to how the selected ones look, and go with the cells. What isn't there stays.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Patch {
    looks: LooksPatch,
    alt: Option<AltText>,
    moves: Option<Moves>,
}

/// What a shape is, for its controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Is {
    Picture,
    Shape,
    TextBox,
    Line,
    Group,
    /// SmartArt, or something else only Excel can change. It can be moved.
    Other,
}

/// One of the selected ones.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct One {
    #[serde(flatten)]
    at: Place,
    is: Is,
    name: String,
    text: String,
    alt: AltText,
    moves: Moves,
    /// The picture, if it can be cropped here, and how much is cut off each side.
    media: Option<String>,
    crop: [f64; 4],
    /// How its text looks, if it can have any, and the shape it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    text_look: Option<TextLook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
    /// Whether it's mirrored, or has ends for an arrowhead.
    flipped: bool,
    /// The same across and down.
    mirrored: [bool; 2],
    ends: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShapesView {
    shapes: Vec<One>,
    looks: Looks,
    /// The theme's first color, for a new line or fill.
    accent: String,
    /// Where the handles that change the one selected are, in its box before it's mirrored and turned.
    handles: Vec<(f64, f64)>,
    /// The ways they can be restacked.
    restack: Vec<&'static str>,
}

/// What a shape says, or what the ones in a group do, a paragraph each.
fn text_in(shape: &Element) -> Vec<String> {
    fn all(e: &Element, out: &mut String) {
        match e.local.as_str() {
            "t" => out.push_str(&e.text()),
            "br" => out.push(' '),
            _ => e.elements().for_each(|e| all(e, out)),
        }
    }
    if shape.is(ns::A, "p") {
        let mut text = String::new();
        all(shape, &mut text);
        return Some(text).filter(|t| !t.trim().is_empty()).into_iter().collect();
    }
    shape.elements().flat_map(text_in).collect()
}

/// How a shape's markup turns it, in degrees, and whether it's mirrored.
fn turned(shape: &Element) -> (f64, bool) {
    let rot = xfrm(shape).and_then(|x| x.attr("rot")).and_then(|r| r.parse::<i64>().ok()).unwrap_or(0);
    ((rot as f64 / 60_000.0).rem_euclid(360.0), mirrored(shape).contains(&true))
}

fn mirrored(shape: &Element) -> [bool; 2] {
    ["flipH", "flipV"].map(|k| xfrm(shape).and_then(|x| x.attr(k)).is_some_and(|v| matches!(v, "1" | "true")))
}

fn xfrm(shape: &Element) -> Option<&Element> {
    props(shape)?.child(ns::A, "xfrm")
}

fn props(shape: &Element) -> Option<&Element> {
    shape.elements().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr"))
}

/// Whether a shape turned this far takes up the cells of its box on its side.
fn sideways(rot: f64) -> bool {
    (45.0..135.0).contains(&rot.rem_euclid(180.0))
}

/// The box in place of one on its side.
fn on_its_side((x, y, w, h): (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
    (x + (w - h) / 2.0, y + (h - w) / 2.0, h, w)
}

/// Where a shape is, before it's turned.
fn place_of(grid: &Grid, s: &Sheet, p: &SheetPicture, rot: f64) -> Place {
    let at = grid.picture_rect(&picture_anchor(s, p));
    let (x, y, w, h) = if sideways(rot) { on_its_side(at) } else { at };
    Place { id: p.id, x, y, w, h, rot: Some(rot) }
}

/// The box a shape is in as it's drawn, turned.
pub(super) fn reaches(pkg: Option<&office_core::opc::Package>, grid: &Grid, s: &Sheet, p: &SheetPicture) -> (f64, f64, f64, f64) {
    let rot = shapes::markup(pkg, p).map_or(0.0, |shape| turned(&shape).0);
    if rot == 0.0 {
        return grid.picture_rect(&picture_anchor(s, p));
    }
    let at = place_of(grid, s, p, rot);
    let (sin, cos) = rot.to_radians().sin_cos();
    let (w, h) = ((at.w * cos).abs() + (at.h * sin).abs(), (at.w * sin).abs() + (at.h * cos).abs());
    (at.x + (at.w - w) / 2.0, at.y + (at.h - h) / 2.0, w, h)
}

impl Place {
    fn of(id: u32, at: Boxed) -> Place {
        Place { id, x: at.x, y: at.y, w: at.w, h: at.h, rot: Some(at.rot) }
    }

    fn anchor(&self, grid: &Grid) -> ChartAnchor {
        let at = (self.x, self.y, self.w, self.h);
        let (x, y, w, h) = if sideways(self.rot.unwrap_or(0.0)) { on_its_side(at) } else { at };
        grid.anchor_of(x, y, w, h)
    }
}

/// Calls `f` with the number of each shape in some markup, to read or change.
fn each_number(el: &mut Element, f: &mut dyn FnMut(&mut u32)) {
    if el.local == "cNvPr" {
        let was = el.attr("id").and_then(|id| id.parse::<u32>().ok()).unwrap_or(0);
        let mut id = was;
        f(&mut id);
        if id != was {
            el.set_attr("", "id", id.to_string());
        }
    }
    el.elements_mut().for_each(|e| each_number(e, f));
}

/// Has lines' ends name what they're attached to by its new number.
fn reattach(el: &mut Element, numbers: &[(u32, u32)]) {
    if matches!(el.local.as_str(), "stCxn" | "endCxn") {
        let to = el.attr("id").and_then(|id| id.parse::<u32>().ok()).and_then(|id| numbers.iter().find(|n| n.0 == id));
        if let Some((_, to)) = to {
            el.set_attr("", "id", to.to_string());
        }
    }
    el.elements_mut().for_each(|e| reattach(e, numbers));
}

/// Whether a sheet's picture can be changed: not a control, or what's grouped with a chart, which goes where that does.
pub(super) fn changes(s: &Sheet, p: &SheetPicture) -> bool {
    p.id != 0 && super::charts::with_chart(s, p).is_none()
}

/// Writes a shape's own box, as Excel has it beside its anchor.
fn put_box(shape: &mut Element, at: &Place) {
    let Some(props) = shape.elements_mut().find(|e| matches!(e.local.as_str(), "spPr" | "grpSpPr")) else { return };
    if props.child(ns::A, "xfrm").is_none() {
        props.children.insert(0, Node::Element(Element::new(ns::A, "xfrm")));
    }
    let Some(xfrm) = props.child_mut(ns::A, "xfrm") else { return };
    if let Some(rot) = at.rot {
        match (rot.rem_euclid(360.0) * 60_000.0).round() as i64 {
            0 => _ = xfrm.remove_attr("", "rot"),
            rot => xfrm.set_attr("", "rot", rot.to_string()),
        }
    }
    let emu = |px: f64| ((px * EMU_PX).round() as i64).to_string();
    for (local, [(a, x), (b, y)]) in [("ext", [("cx", at.w), ("cy", at.h)]), ("off", [("x", at.x), ("y", at.y)])] {
        if xfrm.child(ns::A, local).is_none() {
            xfrm.children.insert(0, Node::Element(Element::new(ns::A, local)));
        }
        if let Some(e) = xfrm.child_mut(ns::A, local) {
            e.set_attr("", a, emu(x));
            e.set_attr("", b, emu(y));
        }
    }
}

/// The name a picture's part gets, made from its bytes: every copy of the workbook, and the saved file, has the same.
fn sheet_media(content_type: &str, bytes: &[u8]) -> String {
    let ext = office_core::opc::content_types::types::extension_for(content_type).unwrap_or_else(|| "png".into());
    name_by_bytes("xl/media", &[bytes], &ext)
}

fn picture_markup(media: &str, name: &str, at: &Place) -> Option<Element> {
    let mut el = parse_element(&format!(
        r#"<xdr:pic xmlns:xdr="{}" xmlns:a="{}" xmlns:r="{}"><xdr:nvPicPr><xdr:cNvPr id="{}" name=""/><xdr:cNvPicPr><a:picLocks noChangeAspect="1"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip r:embed=""/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>"#,
        ns::XDR,
        ns::A,
        ns::R,
        at.id
    ))
    .ok()?;
    shapes::properties_mut(&mut el)?.set_attr("", "name", name);
    let blip = el.child_mut(ns::XDR, "blipFill")?.child_mut(ns::A, "blip")?;
    blip.set_attr(ns::R, "embed", media_ref(media));
    put_box(&mut el, at);
    Some(el)
}

pub fn answer(v: &mut SheetsView, host: &mut dyn Measurer, ask: Ask) -> Result<Value, String> {
    let gone = || "It isn’t there any more".to_string();
    Ok(match ask {
        Ask::Look { sheet, ids } => serde_json::to_value(v.shapes_view(host, sheet, &ids)).map_err(|e| e.to_string())?,
        Ask::Set { sheet, ids, patch } => {
            v.set_shapes(sheet, &ids, &patch)?;
            Value::Null
        }
        Ask::Place { sheet, places } => {
            let ok = |p: &Place| [p.x, p.y, p.w, p.h, p.rot.unwrap_or(0.0)].iter().all(|n| n.is_finite());
            if !places.iter().all(ok) {
                return Err("That isn’t a place on the sheet".into());
            }
            v.place_shapes_and_lines(host, sheet, &places)?;
            Value::Null
        }
        Ask::Flip { sheet, ids, horizontal } => {
            v.on_a_slide(sheet, &ids, |s| {
                s.flip(host, horizontal);
                true
            })?;
            Value::Null
        }
        Ask::Restack { sheet, ids, how } => {
            v.restack_shapes(sheet, &ids, &how);
            Value::Null
        }
        Ask::Delete { sheet, ids } => {
            let s = v.sheets().get(sheet).ok_or_else(gone)?;
            let ids: Vec<u32> = s.pictures.iter().filter(|p| ids.contains(&p.id) && changes(s, p)).map(|p| p.id).collect();
            v.change_shapes(sheet, |all| all.retain(|p| !ids.contains(&p.id)));
            Value::Null
        }
        Ask::Crop { sheet, crop, to } => {
            if !crop.iter().chain([&to.x, &to.y, &to.w, &to.h]).all(|n| n.is_finite()) {
                return Err("That isn’t a place on the sheet".into());
            }
            let at = Boxed { x: to.x, y: to.y, w: to.w, h: to.h, ..Default::default() };
            v.begin_group();
            let done = v.on_a_slide(sheet, &[to.id], |s| {
                s.crop_picture(to.id, crop, at);
                true
            });
            if done.is_ok() {
                v.place_shapes(sheet, &[to]);
            }
            v.end_group();
            done?;
            Value::Null
        }
        Ask::Picture { sheet, media, name, x, y, w, h, alt } => {
            json!({ "id": v.insert_picture(sheet, &media, &name, (x, y, w, h), alt.as_ref())? })
        }
        Ask::New { sheet, preset, ends, x, y, w, h, text, style, patch } => {
            if ![x, y, w, h].iter().all(|n| n.is_finite()) || w < 0.0 || h < 0.0 {
                return Err("That isn’t a place on the sheet".into());
            }
            let at = Boxed { x: x.max(0.0), y: y.max(0.0), w, h, ..Default::default() };
            v.begin_group();
            let ids = v.on_a_slide(sheet, &[], |s| {
                let id = match &preset {
                    Some(preset) if !office_engine::geometry::preset_names().any(|n| n == preset) => return false,
                    Some(preset) => s.insert_shape(preset, false, ends.unwrap_or_default()),
                    None => s.insert_text_box(),
                };
                s.end_edit();
                s.set_box(host, id, at);
                // As Excel makes one: its text is small and starts in the corner.
                s.text_style(&TextPatch { font_size: Some(11.0), align: Some("left".into()), ..Default::default() });
                if let Some(text) = text.as_ref().filter(|t| !t.is_empty()) {
                    s.begin_edit(host, id, None);
                    s.insert_text(text);
                    s.end_edit();
                }
                s.text_style(&style);
                true
            });
            let mut looks = Ok(());
            if let Ok([id]) = ids.as_deref() {
                v.as_excel_does(sheet, *id, preset.is_none());
                looks = v.set_shapes(sheet, &[*id], &patch);
            }
            v.end_group();
            looks?;
            let id = *ids?.first().ok_or("It couldn’t be put in")?;
            json!({ "id": id })
        }
        Ask::Preset { sheet, ids, preset } => {
            v.on_a_slide(sheet, &ids, |s| {
                s.change_shape(&preset);
                true
            })?;
            Value::Null
        }
        Ask::Adjusting { sheet, id, handle, x, y } => {
            v.grid(sheet);
            let mut slide = v.slide_of(sheet, &[id]);
            slide.select_frames(vec![id]);
            serde_json::to_value(slide.adjusting(host, handle, x, y)).map_err(|e| e.to_string())?
        }
        Ask::Adjust { sheet, id, values } => {
            v.on_a_slide(sheet, &[id], |s| s.adjust(id, &values))?;
            Value::Null
        }
        Ask::Group { sheet, ids } => {
            let ids = v.on_a_slide(sheet, &ids, |s| {
                s.group(host);
                true
            })?;
            json!({ "ids": ids })
        }
        Ask::Ungroup { sheet, ids } => {
            v.begin_group();
            let mut out = Vec::new();
            let mut done = Ok(());
            for id in ids {
                match v.on_a_slide(sheet, &[id], |s| {
                    s.ungroup();
                    true
                }) {
                    Ok(new) => out.extend(new),
                    Err(e) => done = Err(e),
                }
            }
            v.end_group();
            done?;
            json!({ "ids": out })
        }
        Ask::Text { sheet, ids, patch, says } => {
            v.on_a_slide(sheet, &ids, |s| {
                if let (Some(says), [id]) = (&says, &ids[..]) {
                    if !s.begin_edit(host, *id, None) {
                        return false;
                    }
                    s.select_all_text();
                    s.insert_text(says);
                    s.end_edit();
                }
                s.text_style(&patch);
                s.fit_text(host);
                true
            })?;
            Value::Null
        }
        Ask::Copy { sheet, ids } => {
            v.grid(sheet);
            let mut slide = v.slide_of(sheet, &ids);
            slide.select_frames(ids);
            json!(slide.copy_shapes())
        }
        Ask::Paste { sheet, shapes, x, y } => {
            let ids = v.on_a_slide(sheet, &[], |s| {
                if !x.is_finite() || !y.is_finite() || !s.paste_shapes(&shapes) {
                    return false;
                }
                let boxes = s.selected_boxes(host);
                let left = boxes.iter().map(|(_, b)| b.x).fold(f64::MAX, f64::min);
                let top = boxes.iter().map(|(_, b)| b.y).fold(f64::MAX, f64::min);
                let ids: Vec<u32> = boxes.iter().map(|(id, _)| *id).collect();
                s.move_frames(host, &ids, x - left, y - top);
                true
            })?;
            if ids.is_empty() {
                return Err("Only pictures and shapes can go on a sheet".into());
            }
            json!({ "ids": ids })
        }
        Ask::Write { sheet, held, act } => serde_json::to_value(v.write_in(host, sheet, *held, act)?).map_err(|e| e.to_string())?,
        Ask::All { sheet, ops } => {
            v.begin_group();
            let done = ops.into_iter().try_for_each(|mut op| {
                op["sheet"] = json!(sheet);
                answer(v, host, super::pivot::ask::read_tagged(op, "shape").map_err(|e| e.to_string())?).map(drop)
            });
            v.end_group();
            done?;
            Value::Null
        }
    })
}

impl SheetsView {
    /// Whether any sheet has a picture or shape that can be changed.
    pub fn has_shapes(&self) -> bool {
        self.sheets().iter().any(|s| s.pictures.iter().any(|p| p.id != 0))
    }

    fn shapes_view(&mut self, host: &mut dyn Measurer, sheet: usize, ids: &[u32]) -> Option<ShapesView> {
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let s = self.sheets().get(sheet)?;
        let mut out = Vec::new();
        for p in s.pictures.iter().filter(|p| ids.contains(&p.id) && changes(s, p)) {
            let shape = shapes::markup(self.doc.package.as_ref(), p)?;
            let (rot, flipped) = turned(&shape);
            let is = match shape.local.as_str() {
                "pic" => Is::Picture,
                "sp" if shape.path(ns::XDR, &["nvSpPr", "cNvSpPr"]).is_some_and(|c| c.attr("txBox") == Some("1")) => Is::TextBox,
                "sp" => Is::Shape,
                "cxnSp" => Is::Line,
                "grpSp" => Is::Group,
                _ => Is::Other,
            };
            let preset = props(&shape).and_then(|p| p.child(ns::A, "prstGeom")).and_then(|g| g.attr("prst")).unwrap_or_default();
            let embed = shape.child(ns::XDR, "blipFill").and_then(|f| f.child(ns::A, "blip")).and_then(|b| b.attr_ns(ns::R, "embed"));
            let media = embed.and_then(from_media_ref).filter(|_| is == Is::Picture && rot == 0.0 && !flipped);
            out.push(One {
                at: place_of(grid, s, p, rot),
                is,
                name: p.name.clone().unwrap_or_default(),
                text: text_in(&shape).join("\n"),
                alt: shapes::properties(&shape).map(AltText::read).unwrap_or_default(),
                moves: p.moves,
                media: media.map(str::to_string),
                crop: office_core::formats::dml::read_src_rect(&shape).filter(|_| is == Is::Picture).unwrap_or_default(),
                flipped,
                mirrored: mirrored(&shape),
                text_look: None,
                preset: (!preset.is_empty()).then(|| preset.to_string()),
                ends: is == Is::Line
                    || preset == "arc"
                    || ["Bracket", "Brace", "bracketPair", "bracePair"].iter().any(|n| preset.contains(n)),
            });
        }
        if out.is_empty() {
            return None;
        }
        let picked: Vec<u32> = out.iter().map(|o| o.at.id).collect();
        let mut slide = self.slide_of(sheet, &picked);
        slide.select_frames(picked.clone());
        for el in slide.elements(host, 0) {
            let one = out.iter_mut().find(|o| o.at.id.to_string() == el.id);
            if let Some(one) = one.filter(|o| matches!(o.is, Is::Shape | Is::TextBox | Is::Group)) {
                one.text_look = el.text_style;
            }
        }
        let handles = slide.adjust_handles(host);
        let movable: Vec<bool> = s.pictures.iter().filter(|p| changes(s, p)).map(|p| picked.contains(&p.id)).collect();
        let up = movable.windows(2).any(|w| w[0] && !w[1]);
        let down = movable.windows(2).any(|w| !w[0] && w[1]);
        // Over or under the charts is a place too.
        let over = |front: bool| !s.charts.is_empty() && s.pictures.iter().any(|p| picked.contains(&p.id) && p.front != front);
        let restack =
            [("front", up || over(true)), ("forward", up || over(true)), ("backward", down || over(false)), ("back", down || over(false))];
        let accent = self.doc.theme.as_ref().and_then(|t| t.scheme_color("accent1"));
        let accent = format!("#{}", accent.map_or_else(|| "4472C4".into(), |c| c.hex()));
        Some(ShapesView {
            shapes: out,
            looks: slide.selected_looks(),
            accent,
            handles,
            restack: restack.into_iter().filter(|r| r.1).map(|r| r.0).collect(),
        })
    }

    /// A sheet's shapes with these numbers on a slide of their own, each where it is on the sheet.
    fn slide_of(&self, sheet: usize, ids: &[u32]) -> SlidesView {
        let (Some(s), Some(grid)) = (self.sheets().get(sheet), self.grids.get(&sheet)) else {
            return SlidesView::of_shapes(&self.doc, &[]);
        };
        let shapes: Vec<Element> = s
            .pictures
            .iter()
            .filter(|p| ids.contains(&p.id) && changes(s, p))
            .filter_map(|p| {
                let mut shape = shapes::markup(self.doc.package.as_ref(), p)?;
                let at = place_of(grid, s, p, turned(&shape).0);
                put_box(&mut shape, &Place { rot: None, ..at });
                shapes::properties_mut(&mut shape)?.set_attr("", "id", p.id.to_string());
                Some(as_slide_shape(shape, ns::XDR))
            })
            .collect();
        SlidesView::of_shapes(&self.doc, &shapes)
    }

    /// Changes shapes as a slide's. `f` says whether it could. Gives the numbers of those that are new. They go where the
    /// ones that are gone were, or over all the others.
    fn on_a_slide(&mut self, sheet: usize, ids: &[u32], f: impl FnOnce(&mut SlidesView) -> bool) -> Result<Vec<u32>, String> {
        self.grid(sheet);
        let mut slide = self.slide_of(sheet, ids);
        let before = slide.frames().to_vec();
        slide.select_frames(before.iter().map(|f| f.id).collect());
        if !f(&mut slide) {
            return Err("It can’t look like that".into());
        }
        self.take_from(sheet, &before, &slide, None)
    }

    /// Takes what's different on the slide, which had `before`, back to the sheet.
    fn take_from(&mut self, sheet: usize, before: &[Frame], slide: &SlidesView, kind: Option<&'static str>) -> Result<Vec<u32>, String> {
        let Some(s) = self.sheets().get(sheet) else { return Err("That sheet is gone".into()) };
        let gone: Vec<u32> = before.iter().filter(|b| !slide.frames().iter().any(|f| f.id == b.id)).map(|b| b.id).collect();
        let old: Vec<&SheetPicture> = s.pictures.iter().filter(|p| gone.contains(&p.id)).collect();
        let (moves, front) = (old.last().map(|p| p.moves), old.last().map_or(!s.charts.is_empty(), |p| p.front));
        let grid = &self.grids[&sheet];
        // Media someone pasted, which the workbook hasn't yet.
        let media: Vec<_> = slide.doc.media.iter().filter(|m| self.doc.media(&m.id).is_none()).cloned().collect();
        let mut names: std::collections::HashMap<String, String> = Default::default();
        let mut changed: Vec<(u32, Element, Option<ChartAnchor>)> = Vec::new();
        let mut new: Vec<SheetPicture> = Vec::new();
        let first = self.next_shape_id(sheet);
        let mut next = first;
        // The numbers of what was there, in groups too, and those that something else on the sheet has.
        let mut had = HashSet::new();
        let mut used = HashSet::new();
        if slide.frames().iter().any(|f| !before.iter().any(|was| was.id == f.id)) {
            before.iter().filter_map(|f| slide.markup(f)).for_each(|mut el| each_number(&mut el, &mut |id| _ = had.insert(*id)));
            for p in s.pictures.iter().filter(|p| !gone.contains(&p.id)) {
                let Some(mut el) = shapes::markup(self.doc.package.as_ref(), p) else { continue };
                // The file can have another number for it.
                if let Some(props) = shapes::properties_mut(&mut el) {
                    props.set_attr("", "id", p.id.to_string());
                }
                each_number(&mut el, &mut |id| _ = used.insert(*id));
            }
        }
        let mut numbers: Vec<(u32, u32)> = Vec::new();
        for frame in slide.frames() {
            let was = before.iter().find(|was| was.id == frame.id);
            if was.is_some_and(|was| same_frame(was, frame)) {
                continue;
            }
            let Some(mut el) = slide.markup(frame).map(shapes::from_slide) else { continue };
            for m in &media {
                let MediaData::Bytes(bytes) = &m.data else { continue };
                if !names.contains_key(&m.id) {
                    names.insert(m.id.clone(), sheet_media(&m.content_type, bytes));
                }
            }
            name_pictures(&mut el, &mut |id| {
                let own = from_media_ref(id).and_then(|id| names.get(id));
                Some(own.map_or_else(|| id.to_string(), |own| media_ref(own)))
            });
            let at = |f: &Frame| Boxed::of(&f.shape.xfrm.clone().unwrap_or_default());
            let placed = Place::of(frame.id, at(frame));
            if let Some(was) = was {
                // One that grew with its text, or was cropped.
                let moved = at(was) != at(frame);
                changed.push((frame.id, el, moved.then(|| placed.anchor(grid))));
                continue;
            }
            // A chart or table of a slide's isn't one a sheet can have.
            if !shapes::stands_alone(&el, self.doc.package.as_ref()) {
                continue;
            }
            // One that goes in a group or comes out of one keeps its number, unless something else has that.
            each_number(&mut el, &mut |id| {
                if *id == 0 || !had.contains(id) || used.contains(id) {
                    numbers.push((*id, next));
                    *id = next;
                    next += 1;
                }
                used.insert(*id);
            });
            let id = shapes::properties(&el).and_then(|p| p.attr("id")).and_then(|id| id.parse().ok()).unwrap_or(next);
            let picture = el.local == "pic";
            let mut p = SheetPicture {
                id,
                anchor: placed.anchor(grid),
                moves: moves.unwrap_or(if picture { Moves::ButKeepsSize } else { Moves::WithCells }),
                front,
                ..Default::default()
            };
            shapes::describe(&mut p, &el);
            p.xml = Origin::new(el);
            new.push(p);
        }
        for m in media {
            if let (Some(own), MediaData::Bytes(bytes)) = (names.get(&m.id), &m.data) {
                self.keep_media(own, &m.content_type, bytes);
            }
        }
        if next > first {
            self.last_shape = next - 1;
        }
        // Lines stay attached to the copies of what they were attached to.
        for p in new.iter_mut().filter(|_| !numbers.is_empty()) {
            if let Some(mut el) = p.xml.get().cloned() {
                reattach(&mut el, &numbers);
                p.xml = Origin::new(el);
            }
        }
        let ids = new.iter().map(|p| p.id).collect();
        self.change_shapes_as(sheet, How { kind, ..How::default() }, |all| {
            for (id, el, anchor) in changed {
                let Some(p) = all.iter_mut().find(|p| p.id == id) else { continue };
                shapes::describe(p, &el);
                p.xml = Origin::new(el);
                p.anchor = anchor.unwrap_or(p.anchor);
            }
            let at = all.iter().rposition(|p| gone.contains(&p.id)).unwrap_or(all.len());
            let at = at.min(all.len());
            all.splice(at..at, new);
            all.retain(|p| !gone.contains(&p.id));
        });
        Ok(ids)
    }

    /// Has a new shape say what Excel's do, which PowerPoint's don't: its text is cut off at its edges and starts at the
    /// top, and a text box is white with a grey line.
    fn as_excel_does(&mut self, sheet: usize, id: u32, text_box: bool) {
        let Some(p) = self.sheets().get(sheet).and_then(|s| s.pictures.iter().find(|p| p.id == id)) else { return };
        let Some(mut el) = p.xml.get().cloned() else { return };
        if let Some(body) = el.child_mut(ns::XDR, "txBody").and_then(|b| b.child_mut(ns::A, "bodyPr")) {
            body.attrs.retain(|a| !matches!(a.local.as_str(), "wrap" | "rtlCol" | "anchor"));
            body.children.clear();
            let wrap = [("wrap", "square")].into_iter().filter(|_| text_box);
            for (k, v) in
                [("vertOverflow", "clip"), ("horzOverflow", "clip")].into_iter().chain(wrap).chain([("rtlCol", "0"), ("anchor", "t")])
            {
                body.set_attr("", k, v);
            }
        }
        let look = parse_element(&format!(
            r#"<x xmlns:xdr="{}" xmlns:a="{}"><a:solidFill><a:schemeClr val="lt1"/></a:solidFill><a:ln w="9525" cmpd="sng"><a:solidFill><a:schemeClr val="lt1"><a:shade val="50000"/></a:schemeClr></a:solidFill></a:ln><xdr:style><a:lnRef idx="0"><a:scrgbClr r="0" g="0" b="0"/></a:lnRef><a:fillRef idx="0"><a:scrgbClr r="0" g="0" b="0"/></a:fillRef><a:effectRef idx="0"><a:scrgbClr r="0" g="0" b="0"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="dk1"/></a:fontRef></xdr:style></x>"#,
            ns::XDR,
            ns::A
        ));
        if let (true, Ok(look)) = (text_box, look) {
            for part in look.elements() {
                if part.local == "style" {
                    el.place(part.clone(), &[&["nvSpPr"], &["spPr"], &["style"], &["txBody"]]);
                } else if let Some(props) = el.child_mut(ns::XDR, "spPr") {
                    props.place(part.clone(), office_core::drawing::shape::SP_PR);
                }
            }
        }
        let count = self.sheets()[sheet].pictures.iter().filter(|p| p.id != 0).count();
        if let Some(props) = shapes::properties_mut(&mut el) {
            props.set_attr("", "name", format!("{} {count}", if text_box { "TextBox" } else { "Shape" }));
        }
        self.change_shapes(sheet, |all| {
            if let Some(p) = all.iter_mut().find(|p| p.id == id) {
                shapes::describe(p, &el);
                p.xml = Origin::new(el);
            }
        });
    }

    /// Changes the text of a shape from someone's place in it.
    fn write_in(&mut self, host: &mut dyn Measurer, sheet: usize, held: Held, act: Act) -> Result<Option<Writing>, String> {
        self.grid(sheet);
        let mut slide = self.slide_of(sheet, &[held.id]);
        let before = slide.frames().to_vec();
        let typing = match &act {
            Act::InsertText { text } if text.chars().count() == 1 => Some("typing"),
            Act::Backspace { word: false } | Act::DeleteText { word: false } => Some("deleting"),
            _ => None,
        };
        if let Act::BeginEdit { at } = &act {
            if !slide.begin_edit(host, held.id, *at) {
                return Ok(None);
            }
        } else if !slide.resume(&held) && !slide.begin_edit(host, held.id, None) {
            return Ok(None);
        }
        match act {
            Act::BeginEdit { .. } | Act::Look => {}
            Act::TextClick { x, y, extend, count } => slide.text_click(host, x, y, extend, count),
            Act::TextDrag { x, y } => slide.text_drag(host, x, y),
            Act::InsertText { text } => slide.insert_text(&text),
            Act::Backspace { word } => slide.backspace(word),
            Act::DeleteText { word } => slide.delete_forward(word),
            Act::Enter => slide.enter(),
            Act::LineBreak => slide.line_break(),
            Act::MoveCaret { to, extend } => slide.move_caret(host, &to, extend),
            Act::Tab { shift } => slide.tab(shift),
            Act::SelectAllText => slide.select_all_text(),
            Act::TextStyle { patch } => slide.text_style(&patch),
        }
        slide.fit_text(host);
        if typing.is_none() {
            self.history.seal();
        }
        self.take_from(sheet, &before, &slide, typing)?;
        let Some(held) = slide.held() else { return Ok(None) };
        Ok(Some(Writing { held, overlay: slide.text_overlay(host), copied: slide.copy_text() }))
    }

    fn set_shapes(&mut self, sheet: usize, ids: &[u32], patch: &Patch) -> Result<(), String> {
        let looks = &patch.looks;
        self.begin_group();
        let mut done = Ok(());
        if looks.fill.is_some() || looks.line.is_some() || looks.effects.is_some() {
            done = self.on_a_slide(sheet, ids, |s| s.set_looks(looks)).map(drop);
        }
        if patch.alt.is_some() || patch.moves.is_some() {
            let pkg = self.doc.package.clone();
            let grid = self.grid(sheet).clone();
            self.change_shapes(sheet, |all| {
                for p in all.iter_mut().filter(|p| ids.contains(&p.id)) {
                    if let Some(moves) = patch.moves.filter(|m| *m != p.moves) {
                        p.moves = moves;
                        // An anchor to one cell or to none can't say how it goes with them.
                        if p.anchor.to.is_none() {
                            let (x, y, w, h) = grid.picture_rect(&p.anchor);
                            p.anchor = grid.anchor_of(x, y, w, h);
                        }
                    }
                    let Some(alt) = &patch.alt else { continue };
                    let Some(mut shape) = shapes::markup(pkg.as_ref(), p) else { continue };
                    if let Some(props) = shapes::properties_mut(&mut shape) {
                        alt::patch(props, alt.description().as_deref(), alt.decorative);
                    }
                    shapes::describe(p, &shape);
                    p.xml = Origin::new(shape);
                }
            });
        }
        self.end_group();
        done
    }

    /// [`Self::place_shapes`], and the lines attached to them go along, as on a slide.
    fn place_shapes_and_lines(&mut self, host: &mut dyn Measurer, sheet: usize, places: &[Place]) -> Result<(), String> {
        let ids: Vec<u32> = places.iter().map(|p| p.id).collect();
        let lines = self.attached_to(sheet, &ids);
        if lines.is_empty() {
            self.place_shapes(sheet, places);
            return Ok(());
        }
        let all: Vec<u32> = ids.into_iter().chain(lines).collect();
        self.on_a_slide(sheet, &all, |s| {
            s.begin_group();
            for at in places {
                let boxes = s.selected_boxes(host);
                let Some((_, was)) = boxes.into_iter().find(|(id, _)| *id == at.id) else { continue };
                s.set_box(host, at.id, Boxed { x: at.x, y: at.y, w: at.w, h: at.h, rot: at.rot.unwrap_or(was.rot), ..was });
            }
            s.end_group();
            true
        })
        .map(drop)
    }

    /// The lines on a sheet attached to these shapes, and what else those are attached to.
    fn attached_to(&self, sheet: usize, ids: &[u32]) -> Vec<u32> {
        let Some(s) = self.sheets().get(sheet) else { return Vec::new() };
        let mut out = Vec::new();
        for p in s.pictures.iter().filter(|p| !ids.contains(&p.id) && changes(s, p)) {
            let Some(line) = shapes::markup(self.doc.package.as_ref(), p).filter(|el| el.local == "cxnSp") else { continue };
            let own = line.path(ns::XDR, &["nvCxnSpPr", "cNvCxnSpPr"]);
            let ends = own.into_iter().flat_map(Element::elements).filter(|e| matches!(e.local.as_str(), "stCxn" | "endCxn"));
            let ends: Vec<u32> = ends.filter_map(|e| e.attr("id")?.parse().ok()).collect();
            if ends.iter().any(|id| ids.contains(id)) {
                out.push(p.id);
                out.extend(ends.into_iter().filter(|id| !ids.contains(id)));
            }
        }
        out
    }

    fn place_shapes(&mut self, sheet: usize, places: &[Place]) {
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let Some(s) = self.sheets().get(sheet) else { return };
        let mut to = Vec::new();
        for (p, at) in places.iter().filter_map(|at| Some((s.pictures.iter().find(|p| p.id == at.id && changes(s, p))?, at))) {
            let Some(mut shape) = shapes::markup(self.doc.package.as_ref(), p) else { continue };
            let (was_rot, _) = turned(&shape);
            let was = place_of(grid, s, p, was_rot);
            let rot = at.rot.unwrap_or(was_rot).rem_euclid(360.0);
            let near = |a: f64, b: f64| (a - b).abs() < 0.01;
            let same_size = near(was.w, at.w) && near(was.h, at.h) && near(rot, was_rot);
            if same_size && near(was.x, at.x) && near(was.y, at.y) {
                continue;
            }
            // It can't go past the sheet's edges.
            let mut at = Place { rot: Some(rot), w: at.w.max(0.0), h: at.h.max(0.0), ..*at };
            let taken = |at: &Place| if sideways(rot) { on_its_side((at.x, at.y, at.w, at.h)) } else { (at.x, at.y, at.w, at.h) };
            let (x, y, ..) = taken(&at);
            (at.x, at.y) = (at.x - x.min(0.0), at.y - y.min(0.0));
            let (x, y, w, h) = taken(&at);
            let xml = (!same_size).then(|| {
                put_box(&mut shape, &at);
                shape
            });
            to.push((p.id, grid.anchor_of(x, y, w, h), xml));
        }
        self.change_shapes(sheet, |all| {
            for (id, anchor, xml) in to {
                let Some(p) = all.iter_mut().find(|p| p.id == id) else { continue };
                p.anchor = anchor;
                if let Some(xml) = xml {
                    shapes::describe(p, &xml);
                    p.xml = Origin::new(xml);
                }
            }
        });
    }

    /// Restacks shapes among the sheet's others, and over or under its charts.
    fn restack_shapes(&mut self, sheet: usize, ids: &[u32], how: &str) {
        let Some(s) = self.sheets().get(sheet) else { return };
        let charts = !s.charts.is_empty();
        let own: Vec<u32> = s.pictures.iter().filter(|p| changes(s, p)).map(|p| p.id).collect();
        self.change_shapes_as(sheet, How { lifted: ids, ..How::default() }, |all| {
            let picked = |p: &SheetPicture| ids.contains(&p.id) && own.contains(&p.id);
            match how {
                "front" | "back" => {
                    let front = how == "front" && (charts || all.iter().any(|p| p.front && p.id != 0));
                    let (mut up, rest): (Vec<_>, Vec<_>) = std::mem::take(all).into_iter().partition(|p| picked(p));
                    up.iter_mut().for_each(|p| p.front = front);
                    *all = if how == "front" { [rest, up].concat() } else { [up, rest].concat() };
                }
                "forward" => {
                    for i in (0..all.len()).rev().filter(|&i| picked(&all[i])).collect::<Vec<_>>() {
                        match all.get(i + 1) {
                            // Those next to each other cross the charts together.
                            Some(next) if picked(next) => all[i].front |= next.front,
                            Some(next) if own.contains(&next.id) && next.front == all[i].front => all.swap(i, i + 1),
                            next => all[i].front |= charts || next.is_some_and(|n| n.front && own.contains(&n.id)),
                        }
                    }
                }
                _ => {
                    for i in (0..all.len()).filter(|&i| picked(&all[i])).collect::<Vec<_>>() {
                        match i.checked_sub(1).map(|k| &all[k]) {
                            Some(next) if picked(next) => all[i].front &= next.front,
                            Some(next) if next.front == all[i].front => all.swap(i, i - 1),
                            _ => all[i].front = false,
                        }
                    }
                }
            }
        });
    }

    /// A number no other shape on the sheet has, or one that someone sharing the workbook gives.
    fn next_shape_id(&self, sheet: usize) -> u32 {
        const BAND: u32 = 0x1000;
        fn highest(el: &Element, out: &mut Vec<u32>) {
            out.extend(el.attr("id").filter(|_| el.local == "cNvPr").and_then(|id| id.parse::<u32>().ok()));
            el.elements().for_each(|e| highest(e, out));
        }
        let mut used = vec![self.last_shape];
        if let Some(s) = self.sheets().get(sheet) {
            for p in &s.pictures {
                used.push(p.id);
                p.xml.get().into_iter().for_each(|xml| highest(xml, &mut used));
            }
            let pkg = self.doc.package.as_ref();
            let related = pkg.zip(s.part.as_ref()).and_then(|(pkg, part)| pkg.related(part, office_core::opc::rels::kind::DRAWING).ok());
            for (_, part) in related.into_iter().flatten() {
                pkg.and_then(|p| p.xml_shared(&part).ok()).iter().for_each(|d| highest(&d.root, &mut used));
            }
        }
        let start = self.replica.as_ref().map_or(2, |r| {
            let hash = r.client().bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
            0x1_0000 + hash % 0x7fff * BAND
        });
        let end = if start == 2 { 0x1_0000 } else { start + BAND };
        used.iter().filter(|id| (start..end).contains(id)).max().map_or(start, |id| id + 1)
    }

    /// Adds a picture for a sheet, and gives the id that says which it is: the name of its part once it's saved.
    pub fn add_sheet_picture(&mut self, content_type: &str, bytes: &[u8]) -> String {
        super::on_demand::add_sheet_picture(self, content_type, bytes)
    }

    pub(super) fn add_sheet_picture_inner(&mut self, content_type: &str, bytes: &[u8]) -> String {
        let id = sheet_media(content_type, bytes);
        self.keep_media(&id, content_type, &bytes.into());
        id
    }

    fn keep_media(&mut self, id: &str, content_type: &str, bytes: &std::sync::Arc<[u8]>) {
        if self.doc.media(id).is_none() && !self.doc.package.as_ref().is_some_and(|p| p.has(id)) {
            let data = MediaData::Bytes(bytes.clone());
            self.doc.push_media(office_core::model::Media { id: id.to_string(), content_type: content_type.to_string(), data });
        }
    }

    fn insert_picture(
        &mut self,
        sheet: usize,
        media: &str,
        name: &str,
        (x, y, w, h): (f64, f64, f64, f64),
        alt: Option<&AltText>,
    ) -> Result<u32, String> {
        if ![x, y, w, h].iter().all(|n| n.is_finite()) || w <= 0.0 || h <= 0.0 {
            return Err("That isn’t a place on the sheet".into());
        }
        let id = self.next_shape_id(sheet);
        self.last_shape = id;
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let at = Place { id, x: x.max(0.0), y: y.max(0.0), w, h, rot: None };
        let front = self.sheets().get(sheet).is_some_and(|s| !s.charts.is_empty());
        let count = self.sheets()[sheet].pictures.iter().filter(|p| p.id != 0).count();
        let name = if name.is_empty() { format!("Picture {}", count + 1) } else { name.to_string() };
        let mut xml = picture_markup(media, &name, &at).ok_or("The picture couldn’t be put in")?;
        if let (Some(alt), Some(props)) = (alt, shapes::properties_mut(&mut xml)) {
            alt::patch(props, alt.description().as_deref(), alt.decorative);
        }
        // As Excel puts one in: it moves with its cells and keeps its size.
        let mut p = SheetPicture { id, anchor: grid.anchor_of(at.x, at.y, w, h), moves: Moves::ButKeepsSize, front, ..Default::default() };
        shapes::describe(&mut p, &xml);
        p.xml = Origin::new(xml);
        self.change_shapes(sheet, |all| all.push(p));
        Ok(id)
    }
}

#[cfg(test)]
#[path = "shape_edit_tests.rs"]
mod tests;

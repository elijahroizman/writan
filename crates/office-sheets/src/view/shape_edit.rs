//! Changing a sheet's pictures and shapes. Behind the on-demand module's door with the pivot tables (`pivot::ask`).
//!
//! PowerPoint's code does most of it: the shapes go on a slide of their own ([`SlidesView::of_shapes`]), are changed
//! there as a slide's are, and what's different about them comes back as one [`super::CStep::Shapes`]. Where one is
//! comes from the cells it's anchored to.

use office_core::drawing::{alt, AltText};
use office_core::formats::diagram::as_slide_shape;
use office_core::formats::xlsx::shapes;
use office_core::model::{Moves, Origin, Sheet, SheetPicture};
use office_core::xml::{ns, parse_element, Element, Node};
use office_slides::view::{same_frame, Boxed, Looks, LooksPatch, SlidesView};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::charts::picture_anchor;
use super::{Grid, SheetsView};

const EMU_PX: f64 = 9525.0;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "shape")]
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
    /// Several of these on one sheet, which they don't say, as one change.
    All {
        sheet: usize,
        ops: Vec<Value>,
    },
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
    /// Whether it's mirrored, or has ends for an arrowhead.
    flipped: bool,
    ends: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShapesView {
    shapes: Vec<One>,
    looks: Looks,
    /// The theme's first color, for a new line or fill.
    accent: String,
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
    let xfrm = props(shape).and_then(|p| p.child(ns::A, "xfrm"));
    let on = |k: &str| xfrm.and_then(|x| x.attr(k)).is_some_and(|v| matches!(v, "1" | "true"));
    let rot = xfrm.and_then(|x| x.attr("rot")).and_then(|r| r.parse::<i64>().ok()).unwrap_or(0);
    ((rot as f64 / 60_000.0).rem_euclid(360.0), on("flipH") || on("flipV"))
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
    blip.set_attr(ns::R, "embed", office_core::formats::common::media_ref(media));
    put_box(&mut el, at);
    Some(el)
}

pub fn answer(v: &mut SheetsView, ask: Ask) -> Result<Value, String> {
    let gone = || "It isn’t there any more".to_string();
    Ok(match ask {
        Ask::Look { sheet, ids } => serde_json::to_value(v.shapes_view(sheet, &ids)).map_err(|e| e.to_string())?,
        Ask::Set { sheet, ids, patch } => {
            v.set_shapes(sheet, &ids, &patch)?;
            Value::Null
        }
        Ask::Place { sheet, places } => {
            let ok = |p: &Place| [p.x, p.y, p.w, p.h, p.rot.unwrap_or(0.0)].iter().all(|n| n.is_finite());
            if !places.iter().all(ok) {
                return Err("That isn’t a place on the sheet".into());
            }
            v.place_shapes(sheet, &places);
            Value::Null
        }
        Ask::Flip { sheet, ids, horizontal } => {
            let mut no_text = office_engine::measure::FixedMeasurer::default();
            v.on_a_slide(sheet, &ids, |s| {
                s.flip(&mut no_text, horizontal);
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
        Ask::All { sheet, ops } => {
            v.begin_group();
            let done = ops.into_iter().try_for_each(|mut op| {
                op["sheet"] = json!(sheet);
                answer(v, serde_json::from_value(op).map_err(|e| e.to_string())?).map(drop)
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

    fn shapes_view(&mut self, sheet: usize, ids: &[u32]) -> Option<ShapesView> {
        self.grid(sheet);
        let grid = &self.grids[&sheet];
        let s = self.sheets().get(sheet)?;
        let mut out = Vec::new();
        for p in s.pictures.iter().filter(|p| ids.contains(&p.id) && changes(s, p)) {
            let shape = shapes::markup(self.doc.package.as_ref(), p)?;
            let (rot, flipped) = turned(&shape);
            let is = match shape.local.as_str() {
                "pic" => Is::Picture,
                "sp" => Is::Shape,
                "cxnSp" => Is::Line,
                "grpSp" => Is::Group,
                _ => Is::Other,
            };
            let preset = props(&shape).and_then(|p| p.child(ns::A, "prstGeom")).and_then(|g| g.attr("prst")).unwrap_or_default();
            let embed = shape.child(ns::XDR, "blipFill").and_then(|f| f.child(ns::A, "blip")).and_then(|b| b.attr_ns(ns::R, "embed"));
            let media =
                embed.and_then(office_core::formats::common::from_media_ref).filter(|_| is == Is::Picture && rot == 0.0 && !flipped);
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

    /// Changes shapes as a slide's. `f` says whether it could.
    fn on_a_slide(&mut self, sheet: usize, ids: &[u32], f: impl FnOnce(&mut SlidesView) -> bool) -> Result<(), String> {
        self.grid(sheet);
        let mut slide = self.slide_of(sheet, ids);
        let before = slide.frames().to_vec();
        slide.select_frames(before.iter().map(|f| f.id).collect());
        if !f(&mut slide) {
            return Err("It can’t look like that".into());
        }
        let mut changed: Vec<(u32, Element)> = Vec::new();
        for frame in slide.frames() {
            if before.iter().any(|was| was.id == frame.id && same_frame(was, frame)) {
                continue;
            }
            if let Some(el) = slide.markup(frame) {
                changed.push((frame.id, shapes::from_slide(el)));
            }
        }
        self.change_shapes(sheet, |all| {
            for (id, el) in changed {
                let Some(p) = all.iter_mut().find(|p| p.id == id) else { continue };
                shapes::describe(p, &el);
                p.xml = Origin::new(el);
            }
        });
        Ok(())
    }

    fn set_shapes(&mut self, sheet: usize, ids: &[u32], patch: &Patch) -> Result<(), String> {
        let looks = &patch.looks;
        self.begin_group();
        let mut done = Ok(());
        if looks.fill.is_some() || looks.line.is_some() || looks.effects.is_some() {
            done = self.on_a_slide(sheet, ids, |s| s.set_looks(looks));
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
        self.change_shapes_as(sheet, false, ids, |all| {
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
                            Some(next) if picked(next) => {}
                            Some(next) if own.contains(&next.id) && next.front == all[i].front => all.swap(i, i + 1),
                            next => all[i].front |= charts || next.is_some_and(|n| n.front && own.contains(&n.id)),
                        }
                    }
                }
                _ => {
                    for i in (0..all.len()).filter(|&i| picked(&all[i])).collect::<Vec<_>>() {
                        match i.checked_sub(1).map(|k| &all[k]) {
                            Some(next) if picked(next) => {}
                            Some(next) if next.front == all[i].front => all.swap(i, i - 1),
                            _ => all[i].front = false,
                        }
                    }
                }
            }
        });
    }

    /// A number no other shape on the sheet has, or one that someone sharing the workbook gives.
    fn new_shape_id(&mut self, sheet: usize) -> u32 {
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
        self.last_shape = used.iter().filter(|id| (start..end).contains(id)).max().map_or(start, |id| id + 1);
        self.last_shape
    }

    /// Adds a picture for a sheet, and gives the id that says which it is: the name of its part once it's saved.
    pub fn add_sheet_picture(&mut self, content_type: &str, bytes: &[u8]) -> String {
        let ext = office_core::opc::content_types::types::extension_for(content_type).unwrap_or_else(|| "png".into());
        let id = office_core::formats::common::name_by_bytes("xl/media", &[bytes], &ext);
        if self.doc.media(&id).is_none() && !self.doc.package.as_ref().is_some_and(|p| p.has(&id)) {
            let data = office_core::model::MediaData::Bytes(bytes.into());
            self.doc.push_media(office_core::model::Media { id: id.clone(), content_type: content_type.to_string(), data });
        }
        id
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
        let id = self.new_shape_id(sheet);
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

//! Pictures in headers and footers. Excel keeps them in a legacy drawing of their own, a shape for each, named
//! for its place: `LH` for the header's left, `CF` for the footer's middle, `RHFIRST` for the first page's right.
//!
//! Like comments, each is an element in its sheet's markup here, `<headerPictures><picture place="LH" …>`, which
//! no file has there: it goes through undo, to other copies and into the crash log with the rest. Reading puts them
//! in, and writing takes them out and writes the drawing if one changed. What's read back after a save has to be
//! just what was there before it, so a picture's id is made from its bytes, and a new drawing always has the same
//! relationship.

use std::sync::Arc;

use super::drawings::{style_of, VML, VML_OFFICE};
use crate::model::{format_number, Document, Media, MediaData, Sheet};
use crate::opc::rels::kind;
use crate::opc::Package;
use crate::xml::{ns, parse_element, Element, Node, XmlDoc};
use crate::Result;

pub const LIST: &str = "headerPictures";
pub const EACH: &str = "picture";
/// What names the drawing in a sheet's markup.
pub const DRAWING: &str = "legacyDrawingHF";
/// The relationship of a drawing Writan makes.
const RELATIONSHIP: &str = "rIdHeaderPictures";
const VML_TYPE: &str = "application/vnd.openxmlformats-officedocument.vmlDrawing";

/// An empty drawing with the kind of shape a picture is, as Excel writes it.
const EMPTY: &str = r#"<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel"><o:shapelayout v:ext="edit"><o:idmap v:ext="edit" data="1"/></o:shapelayout><v:shapetype id="_x0000_t75" coordsize="21600,21600" o:spt="75" o:preferrelative="t" path="m@4@5l@4@11@9@11@9@5xe" filled="f" stroked="f"><v:stroke joinstyle="miter"/><v:formulas><v:f eqn="if lineDrawn pixelLineWidth 0"/><v:f eqn="sum @0 1 0"/><v:f eqn="sum 0 0 @1"/><v:f eqn="prod @2 1 2"/><v:f eqn="prod @3 21600 pixelWidth"/><v:f eqn="prod @3 21600 pixelHeight"/><v:f eqn="sum @0 0 1"/><v:f eqn="prod @6 1 2"/><v:f eqn="prod @7 21600 pixelWidth"/><v:f eqn="sum @8 21600 0"/><v:f eqn="prod @7 21600 pixelHeight"/><v:f eqn="sum @10 21600 0"/></v:formulas><v:path o:extrusionok="f" gradientshapeok="t" o:connecttype="rect"/><o:lock v:ext="edit" aspectratio="t"/></v:shapetype></xml>"#;
const SHAPE: &str = r##"<v:shape xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" type="#_x0000_t75" style="position:absolute;margin-left:0;margin-top:0;width:0pt;height:0pt;z-index:1"><v:imagedata o:title=""/><o:lock v:ext="edit" rotation="t"/></v:shape>"##;

/// The id of a picture with these bytes, the same in every copy of the workbook.
pub fn id_of(bytes: &[u8]) -> String {
    let hash = |seed: u64| bytes.iter().fold(seed, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3));
    format!("header:{:016x}{:016x}{:x}", hash(0xcbf2_9ce4_8422_2325), hash(0x6c62_272e_07bb_0142), bytes.len())
}

fn x(name: &str) -> Element {
    Element::new(ns::X, name)
}

/// A new picture in a place, its size in points.
pub fn picture(place: &str, media: &str, width: f64, height: f64) -> Element {
    let size = |v: f64| format_number((v * 100.0).round() / 100.0);
    let el = x(EACH).with_attr("", "place", place).with_attr("", "media", media);
    el.with_attr("", "width", size(width)).with_attr("", "height", size(height))
}

/// A length in a shape's style, in points.
fn points(text: &str) -> Option<f64> {
    let at = text.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(text.len());
    let n = text[..at].trim().parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0)?;
    let unit = match &text[at..] {
        "pt" => 1.0,
        "in" => 72.0,
        "cm" => 72.0 / 2.54,
        "mm" => 72.0 / 25.4,
        "pc" => 12.0,
        "px" | "" => 0.75,
        _ => return None,
    };
    Some(n * unit)
}

/// [`SHAPE`] as it's kept, without its own size and picture.
fn usual_shape() -> Option<Element> {
    let mut shape = parse_element(SHAPE).ok()?;
    shape.attrs.retain(|a| !a.is_ns_decl() && a.local != "style");
    Some(shape)
}

/// The pictures of the sheet in `part`, whose markup is `root`, with the part of each one's bytes.
fn find(pkg: &Package, part: &str, root: &Element) -> Option<Vec<(Element, String)>> {
    let id = root.child(ns::X, DRAWING)?.attr_ns(ns::R, "id")?;
    let (_, drawing) = pkg.related(part, kind::VML_DRAWING).ok()?.into_iter().find(|(r, _)| r.id == id)?;
    let doc = pkg.xml(&drawing).ok()?;
    let images = pkg.related(&drawing, kind::IMAGE).ok()?;
    let shapes = doc.root.elements().filter(|e| e.is(VML, "shape")).filter_map(|shape| {
        let rel = shape.child(VML, "imagedata")?.attr_ns(VML_OFFICE, "relid")?;
        let media = &images.iter().find(|(r, _)| r.id == rel)?.1;
        let bytes = pkg.part_arc(media).ok()?;
        let size = |name: &str| style_of(shape, name).and_then(points);
        let mut el = picture(shape.attr("id")?, &id_of(&bytes), size("width")?, size("height")?);
        let mut kept = shape.clone();
        kept.attrs.retain(|a| !a.is_ns_decl() && !matches!(a.local.as_str(), "id" | "spid" | "style"));
        let image = kept.child_mut(VML, "imagedata")?;
        image.remove_attr(VML_OFFICE, "relid");
        kept.children.retain(|n| !matches!(n, Node::Text(t) if t.trim().is_empty()));
        // One Writan made says nothing more, as before it was saved.
        if !usual_shape().is_some_and(|usual| usual.same_content(&kept)) {
            el.set_attr("", "shape", kept.to_xml_string());
        }
        Some((el, media.clone()))
    });
    Some(shapes.collect()).filter(|s: &Vec<_>| !s.is_empty())
}

/// Puts a sheet's pictures in its markup, and gives them for the document.
pub(super) fn read(pkg: &Package, part: &str, root: &mut Element) -> Vec<Media> {
    let Some(found) = find(pkg, part, root) else { return Vec::new() };
    let mut list = x(LIST);
    let mut media = Vec::new();
    for (el, from) in found {
        let id = el.attr("media").unwrap_or_default().to_string();
        if let (Ok(bytes), Some(content_type)) = (pkg.part_arc(&from), pkg.content_type(&from)) {
            media.push(Media { id, content_type: content_type.to_string(), data: MediaData::Bytes(bytes) });
        }
        list.push(el);
    }
    root.push(list);
    media
}

/// Changes the picture in a place, or takes it out, in a sheet's markup.
pub fn set(root: &mut Element, place: &str, new: Option<Element>, order: &[&[&str]]) {
    let mut list = root.child(ns::X, LIST).cloned().unwrap_or_else(|| x(LIST));
    list.children.retain(|n| !matches!(n, Node::Element(e) if e.attr("place").is_some_and(|p| p.eq_ignore_ascii_case(place))));
    list.children.extend(new.map(Node::Element));
    root.remove_children(ns::X, LIST);
    root.push(list);
    settle(root, order);
}

/// Has a sheet's markup name a drawing if it has pictures for one, and only then.
pub fn settle(root: &mut Element, order: &[&[&str]]) {
    let Some(list) = root.child(ns::X, LIST) else { return };
    if list.elements().next().is_none() {
        root.remove_children(ns::X, LIST);
        root.remove_children(ns::X, DRAWING);
    } else if root.child(ns::X, DRAWING).is_none() {
        root.place(x(DRAWING).with_attr(ns::R, "id", RELATIONSHIP), order);
    }
}

/// Takes the pictures out of a sheet's markup, which is about to be written.
pub(super) fn take(root: &mut Element) {
    root.remove_children(ns::X, LIST);
}

/// Writes the drawing of the pictures of a sheet that goes in `part`, if they changed since they were read from
/// there (`own`).
pub(super) fn write(doc: &Document, sheet: &Sheet, part: &str, own: bool, pkg: &mut Package) -> Result<()> {
    let empty = x("worksheet");
    let root = sheet.origin.get().unwrap_or(&empty);
    let live = root.child(ns::X, LIST);
    let was = sheet.read_origin.get().filter(|_| own);
    let mut rels = pkg.rels(part)?;
    let id = root.child(ns::X, DRAWING).or_else(|| was?.child(ns::X, DRAWING)).and_then(|d| d.attr_ns(ns::R, "id"));
    let id = id.unwrap_or(RELATIONSHIP).to_string();
    let there = rels.get(&id).is_some();
    let same = match (was.and_then(|w| w.child(ns::X, LIST)), live) {
        (Some(was), Some(live)) => was.same_content(live),
        // One that isn't its own part yet, or doesn't say what was read, is written unless it has nothing to.
        (None, None) => was.is_some() || !there,
        _ => false,
    };
    if same && (there || live.is_none()) {
        return Ok(());
    }
    let mut images = Vec::new();
    if there {
        let old = rels.get(&id).and_then(|r| pkg.target(part, r));
        rels.remove(&id);
        pkg.put_rels(part, &rels);
        if let Some(old) = old.filter(|_| own) {
            images.extend(pkg.related(&old, kind::IMAGE)?.into_iter().map(|(_, image)| image));
            pkg.remove(&old);
        }
    }
    if let Some(live) = live {
        write_drawing(doc, live, part, &id, pkg)?;
    }
    // Pictures nothing shows any more go with it.
    remove_unused(images, pkg)
}

/// Removes those of `images` that nothing shows any more.
pub(super) fn remove_unused(mut images: Vec<String>, pkg: &mut Package) -> Result<()> {
    let sources: Vec<String> = if images.is_empty() { Vec::new() } else { pkg.part_names().map(str::to_string).collect() };
    for source in &sources {
        let rels = pkg.rels_shared(source)?;
        images.retain(|image| !rels.0.iter().any(|r| !r.external && pkg.target(source, r).as_ref() == Some(image)));
    }
    images.iter().for_each(|image| pkg.remove(image));
    Ok(())
}

/// Writes the drawing of the pictures in `live`, and relates it to the sheet in `part` as `id`.
fn write_drawing(doc: &Document, live: &Element, part: &str, id: &str, pkg: &mut Package) -> Result<()> {
    let bad = |m: &str| crate::Error::Invalid(m.into());
    let drawing = pkg.unused_name("xl/drawings/vmlDrawing{}.vml");
    let mut out = parse_element(EMPTY).map_err(|_| bad("the header drawing"))?;
    pkg.put(&drawing, Vec::new(), VML_TYPE);
    for (n, picture) in live.elements().enumerate() {
        let of = |k: &str| picture.attr(k).unwrap_or_default();
        let Some(media) = doc.media(of("media")) else { continue };
        let bytes: Arc<[u8]> = match &media.data {
            MediaData::Bytes(b) => b.clone(),
            MediaData::InPackage => continue,
        };
        // The same picture can be in several places, and in the file already.
        let there = pkg.part_names().find(|p| p.starts_with("xl/media/") && pkg.part_arc(p).is_ok_and(|b| *b == *bytes));
        let image = there.map(str::to_string).unwrap_or_else(|| {
            let name = pkg.unused_name(&format!("xl/media/image{{}}.{}", extension(&media.content_type)));
            pkg.put(&name, bytes.to_vec(), &media.content_type);
            name
        });
        let rel = pkg.relate(&drawing, kind::IMAGE, &image)?;
        let mut shape = picture
            .attr("shape")
            .and_then(|s| parse_element(s).ok())
            .or_else(|| parse_element(SHAPE).ok())
            .ok_or_else(|| bad("a header picture"))?;
        shape.attrs.retain(|a| !a.is_ns_decl());
        shape.attrs.retain(|a| a.local != "id");
        shape.set_attr("", "id", of("place"));
        shape.set_attr(VML_OFFICE, "spid", format!("_x0000_s{}", 1025 + n));
        shape.set_attr(
            "",
            "style",
            format!("position:absolute;margin-left:0;margin-top:0;width:{}pt;height:{}pt;z-index:{}", of("width"), of("height"), n + 1),
        );
        if let Some(data) = shape.child_mut(VML, "imagedata") {
            data.set_attr(VML_OFFICE, "relid", rel);
        }
        out.push(shape);
    }
    pkg.put_xml(&drawing, &XmlDoc::new(out), VML_TYPE);
    let made = pkg.relate(part, kind::VML_DRAWING, &drawing)?;
    let mut rels = pkg.rels(part)?;
    rels.0.iter_mut().filter(|r| r.id == made).for_each(|r| r.id = id.to_string());
    pkg.put_rels(part, &rels);
    Ok(())
}

fn extension(content_type: &str) -> &str {
    match content_type {
        "image/jpeg" => "jpeg",
        "image/svg+xml" => "svg",
        "image/x-emf" => "emf",
        "image/x-wmf" => "wmf",
        t => t.strip_prefix("image/").filter(|e| e.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("png"),
    }
}

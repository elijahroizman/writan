//! Watermarks: words or a picture behind every page's text. Word keeps one as a drawing in each header, named so that
//! it finds it again, and in the markup of Word 2007 (VML), which every version of it reads.

use office_core::model::{Block, Inline, Paragraph};
use office_core::opc::content_types::types;
use office_core::opc::{names, rels};
use office_core::xml::{ns, Element, Node};
use office_engine::pos::Path;
use office_engine::{edit, text};
use serde::{Deserialize, Serialize};

use super::drawing_edit::{relation_id, sum};
use super::{vml, StoryId, WStep, WordView};
use crate::sections::{self, slot};
use crate::StoryKind;

const OFFICE: &str = "urn:schemas-microsoft-com:office:office";
/// What Word calls its watermarks: words, and pictures.
const NAMES: [&str; 2] = ["PowerPlusWaterMarkObject", "WordPictureWatermark"];
/// How Word washes out a picture.
const WASHOUT: [(&str, &str); 2] = [("gain", "19661f"), ("blacklevel", "22938f")];

/// A watermark, as the app asks for one and is told of the one there is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WatermarkDraft {
    /// The words, unless it's a picture.
    pub text: String,
    pub font: String,
    /// In points. Without one, the words are as big as fits.
    pub size: Option<f64>,
    /// `RRGGBB`.
    pub color: String,
    pub diagonal: bool,
    /// Half see-through.
    pub faded: bool,
    /// The picture's part.
    pub picture: Option<String>,
    /// How big that is, as a percentage of its own size. Without one, it's as wide as the text.
    pub scale: Option<f64>,
    /// Lightened, so the text in front of it can be read.
    pub washout: bool,
}

fn is_watermark(el: &Element) -> bool {
    el.ns.as_deref() == Some(ns::VML) && el.attr("id").is_some_and(|id| NAMES.iter().any(|n| id.starts_with(n)))
}

fn watermark_in(el: &Element) -> Option<&Element> {
    if is_watermark(el) {
        return Some(el);
    }
    // One that a tracked change took out isn't there.
    el.elements().filter(|e| !e.is(ns::W, "del")).find_map(watermark_in)
}

/// Takes the watermarks out of `el`, and says whether anything else is left to see in it.
fn strip(el: &mut Element) -> bool {
    let mut left = false;
    el.children.retain_mut(|n| {
        let Node::Element(e) = n else {
            left = true;
            return true;
        };
        if is_watermark(e) {
            return false;
        }
        let settings = matches!(&*e.local, "rPr" | "sdtPr" | "sdtEndPr" | "shapetype" | "lock");
        if settings || watermark_in(e).is_none() {
            left |= !settings;
            return true;
        }
        let more = strip(e);
        left |= more;
        more
    });
    left
}

/// Takes the watermarks out of what's in `el`, and leaves what `marked` says of each one's run in its place.
fn take(el: &mut Element, marked: &dyn Fn(&Element) -> Option<Element>) {
    let mut out = Vec::with_capacity(el.children.len());
    for n in std::mem::take(&mut el.children) {
        let Node::Element(mut e) = n else {
            out.push(n);
            continue;
        };
        if e.is(ns::W, "del") || watermark_in(&e).is_none() {
            out.push(Node::Element(e));
        } else if e.is(ns::W, "r") || e.is(ns::W, "ins") {
            let marked = marked(&e);
            if strip(&mut e) {
                out.push(Node::Element(e));
            }
            out.extend(marked.map(Node::Element));
        } else {
            take(&mut e, marked);
            out.push(Node::Element(e));
        }
    }
    el.children = out;
}

fn has_watermark(p: &Paragraph) -> bool {
    p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if !xml.is(ns::W, "del") && watermark_in(xml).is_some()))
}

/// Puts `run` at the start of the first paragraph in some markup.
fn put_in_markup(el: &mut Element, run: &Element) -> bool {
    if el.is(ns::W, "p") {
        let at = el.children.iter().position(|n| matches!(n, Node::Element(e) if e.is(ns::W, "pPr"))).map_or(0, |i| i + 1);
        el.children.insert(at, Node::Element(run.clone()));
        return true;
    }
    el.elements_mut().any(|e| put_in_markup(e, run))
}

impl WordView {
    /// The headers sections have.
    fn headers_used(&self) -> Vec<usize> {
        let mut out: Vec<usize> = crate::sections(&self.doc)
            .iter()
            .flat_map(|s| super::paginate::section_stories(&self.doc, s, StoryKind::Header))
            .map(|(_, i)| i)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The document's watermark, if it has one.
    pub(super) fn watermark(&self) -> Option<WatermarkDraft> {
        self.headers_used().into_iter().find_map(|i| {
            let blocks = self.blocks(StoryId::Story(i));
            // (Not by way of `drawings::each_raw_in`: what a closure passed to that calls can't load on demand.)
            let raw = blocks.iter().filter_map(|b| if let Block::Raw { xml, .. } = b { Some(xml) } else { None });
            let paras = super::history::body_paras(blocks);
            let inline =
                paras.iter().flat_map(|(_, p)| &p.content).filter_map(|i| if let Inline::Raw { xml } = i { Some(xml) } else { None });
            raw.chain(inline).filter(|xml| !xml.is(ns::W, "del")).find_map(|xml| self.read_watermark(i, watermark_in(xml)?))
        })
    }

    fn read_watermark(&self, story: usize, shape: &Element) -> Option<WatermarkDraft> {
        let style = vml::Style::of(shape);
        let (w, h) = (style.px("width")? * 0.75, style.px("height")? * 0.75);
        if let Some(data) = shape.child_local("imagedata") {
            let part = super::drawings::story_part(&self.doc, StoryId::Story(story))?;
            let pkg = self.doc.package.as_ref()?;
            let picture = pkg.target(&part, pkg.rels_shared(&part).ok()?.get(data.attr_ns(ns::R, "id")?)?)?;
            let scale = self.picture_size(&picture).map(|(own, _)| (w / own * 100.0).round());
            let fits = self.fitted(&picture).is_some_and(|(fit, _)| (fit - w).abs() < 1.0);
            let washout = data.attr("gain").is_some();
            return Some(WatermarkDraft { picture: Some(picture), scale: scale.filter(|_| !fits), washout, ..Default::default() });
        }
        let path = shape.child_local("textpath")?;
        let text = path.attr("string")?.to_string();
        let font = vml::Style::of(path).get("font-family").map(|f| f.replace("&quot;", "").replace('"', "")).unwrap_or_default();
        let diagonal = style.get("rotation").is_some_and(|r| r.trim_start_matches('-') != "0");
        let (fit, _) = self.letters(&text, diagonal, None);
        let clear = shape.child_local("fill").and_then(|f| f.attr("opacity")).and_then(vml::share).is_some_and(|o| o < 1.0);
        Some(WatermarkDraft {
            // (Made for paper of another size, it's still as big as fits.)
            size: ((fit - w).abs() > fit * 0.08).then(|| h.round()),
            color: shape.attr("fillcolor").and_then(vml::color).unwrap_or_else(|| "c0c0c0".into()).to_uppercase(),
            faded: clear,
            text,
            font,
            diagonal,
            ..Default::default()
        })
    }

    /// The room for text on the first section's pages, in points.
    fn room(&self) -> (f64, f64) {
        let s = crate::sections(&self.doc).remove(0);
        let points = |emu: i64| (emu as f64 / 12_700.0).max(72.0);
        (points(s.text_width().0), points(s.page_height.0 - s.margin_top.0 - s.margin_bottom.0))
    }

    /// How wide and high Word draws words, in points: each letter a third as wide as it's high, and all of them as big
    /// as fits, or `size` high.
    fn letters(&self, text: &str, diagonal: bool, size: Option<f64>) -> (f64, f64) {
        let across = text.lines().map(|l| l.chars().filter(|c| !c.is_whitespace()).count()).max().unwrap_or(1).max(1);
        let shape = across as f64 / 3.0 / text.lines().count().max(1) as f64;
        let (w, h) = self.room();
        let height = size.filter(|s| *s > 0.0).map(|s| s.min(1638.0)).unwrap_or_else(|| {
            if diagonal {
                // Turned by an eighth, it's as wide as its width and height together over the square root of 2.
                w.min(h) * 0.997 * std::f64::consts::SQRT_2 / (shape + 1.0)
            } else {
                (w / shape).min(h)
            }
        });
        (height * shape, height)
    }

    /// A picture's own size, in points.
    fn picture_size(&self, part: &str) -> Option<(f64, f64)> {
        let bytes = self.doc.package.as_ref()?.part(part).ok()?;
        let (w, h) = super::image_size(bytes).filter(|s| s.0 > 0 && s.1 > 0)?;
        Some((f64::from(w) * 0.75, f64::from(h) * 0.75))
    }

    /// The size that's as wide as the text, or as high.
    fn fitted(&self, part: &str) -> Option<(f64, f64)> {
        let ((w, h), (rw, rh)) = (self.picture_size(part)?, self.room());
        let by = (rw / w).min(rh / h);
        Some((w * by, h * by))
    }

    /// Adds a picture for a watermark to be, and says its part.
    pub(super) fn add_watermark_picture(&mut self, bytes: Vec<u8>, kind: &str) -> Option<String> {
        if self.refused_here() {
            return None;
        }
        let ext = types::extension_for(kind)?;
        super::image_size(&bytes)?;
        // The same in every copy that has the picture.
        let part = format!("word/media/watermark{:x}.{ext}", sum(&bytes));
        self.put_part(&part, &bytes, kind);
        self.add_media(kind, bytes);
        Some(part)
    }

    /// Puts `mark` behind the text of every page, in place of the one that's there, or with `None` takes that out.
    pub(super) fn set_watermark(&mut self, mark: Option<&WatermarkDraft>) -> Option<()> {
        if self.refused_here() {
            return None;
        }
        let mark = mark.filter(|m| m.picture.is_some() || !m.text.trim().is_empty());
        let mut steps: Vec<WStep> = Vec::new();
        if let Some(picture) = mark.and_then(|m| m.picture.as_ref()) {
            self.picture_size(picture)?;
        }
        if mark.is_some() {
            // Every kind of page needs a header for it, and sections without their own have the first one's.
            let place = crate::section_places(&self.doc)[0];
            let mut sect = self.settings_at(place);
            for kind in ["default", "first", "even"] {
                // (One a file names but hasn't got is none.)
                if self.header_of(0, StoryKind::Header, kind).is_none() {
                    let story = self.new_story(StoryKind::Header, self.document_look())?;
                    let reference = self.reference(story, kind)?;
                    sections::put(&mut sect, slot(&reference), Some(reference.clone()));
                }
            }
            steps.extend(self.section_step(place, sect));
        }
        for (n, story) in self.headers_used().into_iter().enumerate() {
            let drawn = match mark {
                Some(mark) => Some(self.watermark_run(mark, story, n)?),
                None => None,
            };
            let id = StoryId::Story(story);
            let blocks = self.blocks(id);
            // It goes in the first paragraph, as Word puts it. In a header that's all in a content control or a table,
            // that's in there.
            let own = |b: fn(&Block) -> bool| blocks.iter().position(b).map(|i| Path(vec![i as u32]));
            let first = own(|b| matches!(b, Block::Paragraph(_)))
                .or_else(|| own(|b| matches!(b, Block::Raw { .. })))
                .or_else(|| super::history::body_paras(blocks).into_iter().next().map(|(path, _)| path));
            let part = super::drawings::story_part(&self.doc, id)?;
            let mut changed: Vec<(Path, Vec<Block>)> = Vec::new();
            for (path, p) in super::history::body_paras(blocks) {
                let run = drawn.as_ref().filter(|_| Some(&path) == first.as_ref());
                if run.is_some() || has_watermark(p) {
                    let mut p = p.clone();
                    self.change_watermark(&mut p, run);
                    changed.push((path, vec![Block::Paragraph(p)]));
                }
            }
            let raw = blocks.iter().enumerate().filter_map(|(i, b)| if let Block::Raw { xml, .. } = b { Some((i, xml)) } else { None });
            for (i, xml) in raw.map(|(i, xml)| (i, xml.clone())).collect::<Vec<_>>() {
                let run = drawn.as_ref().filter(|_| first.as_ref().is_some_and(|p| p.0 == [i as u32]));
                if run.is_none() && watermark_in(&xml).is_none() {
                    continue;
                }
                // The control Word puts one from its gallery in is only there for that. Others stay as they are.
                let gallery = xml.path(ns::W, &["sdtPr", "docPartObj", "docPartGallery"]).and_then(|g| g.attr_ns(ns::W, "val"));
                let new = if gallery == Some("Watermarks") {
                    let mut new = office_core::formats::docx::read_blocks_in(&mut self.doc, &part, xml.child(ns::W, "sdtContent")?).ok()?;
                    let mut run = run;
                    for b in &mut new {
                        let Block::Paragraph(p) = b else { continue };
                        self.change_watermark(p, run.take());
                    }
                    new
                } else {
                    let mut all = Element::new(ns::W, "hdr").with_child(xml);
                    take(&mut all, &|_| None);
                    if let Some(run) = run {
                        put_in_markup(&mut all, if run.is(ns::W, "ins") { run.child(ns::W, "r")? } else { run });
                    }
                    office_core::formats::docx::read_blocks_in(&mut self.doc, &part, &all).ok()?
                };
                changed.push((Path(vec![i as u32]), new));
            }
            // From the last, so that the places of the rest stay right.
            changed.sort_by(|a, b| b.0.cmp(&a.0));
            for (path, new) in changed {
                let root = self.blocks_mut(id);
                let s = edit::replace(root, path.container(), path.block(), 1, new);
                steps.extend(self.noted(id, s));
            }
        }
        self.record_steps(steps);
        Some(())
    }

    /// Takes the watermarks out of a header's paragraph, or with tracking on marks them deleted, and puts in the one
    /// `run` draws.
    fn change_watermark(&self, p: &mut Paragraph, run: Option<&Element>) {
        for i in std::mem::take(&mut p.content) {
            let Inline::Raw { xml } = i else {
                p.content.push(i);
                continue;
            };
            let mut all = Element::new("", "p").with_child(xml);
            take(&mut all, &|run| self.marked_deleted(run));
            p.content.extend(all.children.into_iter().filter_map(|n| {
                if let Node::Element(xml) = n {
                    Some(Inline::Raw { xml })
                } else {
                    None
                }
            }));
        }
        if let Some(run) = run {
            text::insert_inline(p, 0, Inline::Raw { xml: run.clone() });
        }
    }

    fn marked_deleted(&self, run: &Element) -> Option<Element> {
        self.tracking().then(|| self.deleted_markup(run)).flatten()
    }

    /// The run that draws it in a header, the `n`th of them.
    fn watermark_run(&mut self, mark: &WatermarkDraft, story: usize, n: usize) -> Option<Element> {
        let v = |local: &str| Element::new(ns::VML, local);
        let points = |v: f64| ((v * 100.0).round() / 100.0).to_string();
        let part = super::drawings::story_part(&self.doc, StoryId::Story(story))?;
        let id = sum(part.as_bytes()) % 900_000_000 + 100_000_000;
        let (w, h) = match &mark.picture {
            Some(picture) => {
                let own = self.picture_size(picture)?;
                mark.scale
                    .filter(|s| *s > 0.0)
                    .map(|s| s.min(1000.0))
                    .map(|s| (own.0 * s / 100.0, own.1 * s / 100.0))
                    .or_else(|| self.fitted(picture))?
            }
            None => self.letters(mark.text.trim(), mark.diagonal, mark.size),
        };
        let turn = if mark.picture.is_none() && mark.diagonal { "rotation:315;" } else { "" };
        let style = format!(
            "position:absolute;margin-left:0;margin-top:0;width:{}pt;height:{}pt;{turn}z-index:-{};mso-position-horizontal:center;mso-position-horizontal-relative:margin;mso-position-vertical:center;mso-position-vertical-relative:margin",
            points(w),
            points(h),
            251_658_240 - 1024 * (n + 1)
        );
        let mut shape = v("shape").with_attr("", "id", format!("{}{id}", NAMES[usize::from(mark.picture.is_some())])).with_attr(
            OFFICE,
            "spid",
            format!("_x0000_s{}", 2049 + n),
        );
        let kind = if let Some(picture) = &mark.picture {
            let mut r = rels::Relationship {
                id: String::new(),
                rel_type: format!("{}/{}", ns::R, rels::kind::IMAGE),
                target: names::relative(&part, picture),
                external: false,
            };
            r.id = relation_id(&r);
            let mut data = v("imagedata").with_attr(ns::R, "id", &r.id).with_attr(OFFICE, "title", "Watermark");
            if mark.washout {
                WASHOUT.iter().for_each(|(k, v)| data.set_attr("", k, *v));
            }
            self.share_relation(&part, &r);
            self.relate(&part, r);
            shape.set_attr("", "type", "#_x0000_t75");
            shape.set_attr("", "style", style);
            shape.set_attr(OFFICE, "allowincell", "f");
            shape.push(data);
            picture_type()
        } else {
            shape.set_attr("", "type", "#_x0000_t136");
            shape.set_attr("", "style", style);
            shape.set_attr(OFFICE, "allowincell", "f");
            shape.set_attr("", "fillcolor", format!("#{}", mark.color.trim_start_matches('#').to_lowercase()));
            shape.set_attr("", "stroked", "f");
            if mark.faded {
                shape.push(v("fill").with_attr("", "opacity", ".5"));
            }
            let font = mark.font.replace(['"', ';'], "");
            let path = v("textpath").with_attr("", "style", format!("font-family:\"{font}\";font-size:1pt"));
            shape.push(path.with_attr("", "string", mark.text.trim()));
            words_type()
        };
        let pict = Element::new(ns::W, "pict").with_child(kind).with_child(shape);
        let look = Element::new(ns::W, "rPr").with_child(Element::new(ns::W, "noProof"));
        let run = Element::new(ns::W, "r").with_child(look).with_child(pict);
        if !self.tracking() {
            return Some(run);
        }
        let mut ids = self.change_ids();
        let run = super::track::change_element("ins", &ids.take()).with_child(run);
        self.ids_used(ids);
        Some(run)
    }
}

/// The kinds of shape Word's watermarks are, as it writes them.
fn words_type() -> Element {
    shape_type(
        r##"<v:shapetype xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" id="_x0000_t136" coordsize="21600,21600" o:spt="136" adj="10800" path="m@7,l@8,m@5,21600l@6,21600e"><v:formulas><v:f eqn="sum #0 0 10800"/><v:f eqn="prod #0 2 1"/><v:f eqn="sum 21600 0 @1"/><v:f eqn="sum 0 0 @2"/><v:f eqn="sum 21600 0 @3"/><v:f eqn="if @0 @3 0"/><v:f eqn="if @0 21600 @1"/><v:f eqn="if @0 0 @2"/><v:f eqn="if @0 @4 21600"/><v:f eqn="mid @5 @6"/><v:f eqn="mid @8 @5"/><v:f eqn="mid @7 @8"/><v:f eqn="mid @6 @7"/><v:f eqn="sum @6 0 @5"/></v:formulas><v:path textpathok="t" o:connecttype="custom" o:connectlocs="@9,0;@10,10800;@11,21600;@12,10800" o:connectangles="270,180,90,0"/><v:textpath on="t" fitshape="t"/><v:handles><v:h position="#0,bottomRight" xrange="6629,14971"/></v:handles><o:lock v:ext="edit" text="t" shapetype="t"/></v:shapetype>"##,
    )
}

fn picture_type() -> Element {
    shape_type(
        r##"<v:shapetype xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" id="_x0000_t75" coordsize="21600,21600" o:spt="75" o:preferrelative="t" path="m@4@5l@4@11@9@11@9@5xe" filled="f" stroked="f"><v:stroke joinstyle="miter"/><v:formulas><v:f eqn="if lineDrawn pixelLineWidth 0"/><v:f eqn="sum @0 1 0"/><v:f eqn="sum 0 0 @1"/><v:f eqn="prod @2 1 2"/><v:f eqn="prod @3 21600 pixelWidth"/><v:f eqn="prod @3 21600 pixelHeight"/><v:f eqn="sum @0 0 1"/><v:f eqn="prod @6 1 2"/><v:f eqn="prod @7 21600 pixelWidth"/><v:f eqn="sum @8 21600 0"/><v:f eqn="prod @7 21600 pixelHeight"/><v:f eqn="sum @10 21600 0"/></v:formulas><v:path o:extrusionok="f" gradientshapeok="t" o:connecttype="rect"/><o:lock v:ext="edit" aspectratio="t"/></v:shapetype>"##,
    )
}

fn shape_type(xml: &str) -> Element {
    office_core::xml::parse_element(xml).map(crate::styles::plain).unwrap_or_else(|_| Element::new(ns::VML, "shapetype"))
}

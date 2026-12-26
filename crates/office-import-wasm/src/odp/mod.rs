//! OpenDocument presentations (`.odp`) as `.pptx`: each master page a slide master with the usual
//! layouts, then the slides, with their notes and comments.
//!
//! - [`text`] writes paragraphs, [`shape`] what's drawn, and [`table`] tables.

mod shape;
mod table;
mod text;

use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

use office_legacy::package::{Package, Relations, NAMESPACES};
use office_legacy::xml::escape;

use crate::odf::draw::{self, Look, Placed};
use crate::odf::list::levels;
use crate::odf::media::Media;
use crate::odf::text::Fonts;
use crate::odf::{color, emu, Element, File, Styles};
use text::{Fields, Full};

/// More masters than any presentation has.
const MOST_MASTERS: usize = 250;
/// The layouts each master gets: PowerPoint's type, its name, and its places.
const LAYOUTS: [(&str, &str, &[&str]); 5] = [
    ("title", "Title Slide", &["ctrTitle", "subTitle"]),
    ("obj", "Title and Content", &["title", "body"]),
    ("twoObj", "Two Content", &["title", "left", "right"]),
    ("titleOnly", "Title Only", &["title"]),
    ("blank", "Blank", &[]),
];
const FOOTERS: [(&str, &str, usize); 3] = [
    ("date-time", "type=\"dt\" sz=\"half\"", 10),
    ("footer", "type=\"ftr\" sz=\"quarter\"", 11),
    ("page-number", "type=\"sldNum\" sz=\"quarter\"", 12),
];

type Result<T> = std::result::Result<T, String>;

pub fn convert(bytes: Vec<u8>) -> Result<Vec<u8>> {
    let mut file = File::open(bytes)?;
    let parts = file.split();
    let body = file.body("office:presentation").ok_or("this isn't a presentation Writan can read")?;
    Deck::new(&file, Media::new(parts, Package::new("ppt/presentation.xml")), body).write()
}

/// A master page, and how text in its places looks by level.
struct Master<'a> {
    element: Option<&'a Element>,
    name: &'a str,
    title: Vec<Full>,
    body: Vec<Full>,
    /// Where its title and its text go.
    boxes: [Placed; 2],
    background: Option<String>,
    dark: bool,
}

struct Deck<'a> {
    file: &'a File,
    media: Media,
    fonts: Fonts,
    /// The styles of slides, and of masters.
    slides: Rc<Styles<'a>>,
    pages: Rc<Styles<'a>>,
    body: &'a Element,
    masters: Vec<Master<'a>>,
    /// Text in shapes, unless they say more.
    other: Full,
    size: (f64, f64),
    /// Slides by their names, counting from 1.
    names: HashMap<&'a str, usize>,
    count: usize,
}

/// A slide, master or layout being written.
struct Part<'a> {
    relations: Relations,
    styles: Rc<Styles<'a>>,
    /// The name of its master, which its places have their styles from.
    master: &'a str,
    fields: Fields,
    last_id: u32,
    ids: HashMap<&'a str, u32>,
    /// What's behind everything is dark.
    dark: bool,
    /// The way from the part to the slides.
    folder: &'static str,
    guid: u32,
    /// How many groups the shape being written is in.
    groups: usize,
    /// The click on a shape inside a link.
    click: String,
}

impl<'a> Part<'a> {
    fn new(styles: &Rc<Styles<'a>>, dark: bool, folder: &'static str) -> Part<'a> {
        Part {
            relations: Relations::default(),
            styles: styles.clone(),
            master: "",
            fields: Fields::default(),
            last_id: 1,
            ids: HashMap::new(),
            dark,
            folder,
            guid: 0,
            groups: 0,
            click: String::new(),
        }
    }

    fn next_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    /// Gives the shapes that connectors name their numbers.
    fn number(&mut self, e: &'a Element) {
        for e in e.elements() {
            if let Some(id) = e.attr("draw:id").or_else(|| e.attr("xml:id")).filter(|_| e.name.starts_with("draw:")) {
                let n = self.next_id();
                self.ids.insert(id, n);
            }
            if e.name == "draw:g" {
                self.number(e);
            }
        }
    }
}

fn tree() -> &'static str {
    "<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/>\
     <a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>"
}

/// Whether automatic text is white on a color, as LibreOffice has it.
fn is_dark([r, g, b]: [u8; 3]) -> bool {
    (r as u32 * 77 + g as u32 * 151 + b as u32 * 28) / 256 <= 156
}

/// A slide's name. The ones LibreOffice makes up are kept as `page1` and shown as Slide 1.
fn slide_name(own: Option<&str>, number: usize) -> String {
    match own {
        Some(name) if !name.is_empty() && name.strip_prefix("page").is_none_or(|n| n.parse::<usize>().is_err()) => name.to_string(),
        _ => format!("Slide {number}"),
    }
}

fn class(e: &Element) -> &str {
    e.attr("presentation:class").unwrap_or("")
}

impl<'a> Deck<'a> {
    fn new(file: &'a File, media: Media, body: &'a Element) -> Deck<'a> {
        let mut out = Deck {
            file,
            media,
            fonts: Fonts::read(file),
            slides: Rc::new(Styles::of_content(file)),
            pages: Rc::new(Styles::of_styles(file)),
            body,
            masters: Vec::new(),
            other: text::plain(),
            size: (25_200_000.0 / 2.54, 0.0),
            names: HashMap::new(),
            count: 0,
        };
        let pages = out.pages.clone();
        out.other = out.other.with_all(pages.family_default("graphic"), &out.fonts);
        for slide in body.all("draw:page") {
            out.count += 1;
            for name in [slide.attr("draw:name"), slide.attr("draw:id"), slide.attr("xml:id")].into_iter().flatten() {
                out.names.entry(name).or_insert(out.count);
            }
        }
        // The masters that slides use, and one if none does.
        let list: Vec<&'a Element> =
            file.styles.child("office:master-styles").map(|m| m.all("style:master-page").collect()).unwrap_or_default();
        let used: std::collections::HashSet<&str> = body.all("draw:page").filter_map(|s| s.attr("draw:master-page-name")).collect();
        let name = |m: &&'a Element| m.attr("style:name").unwrap_or("");
        let mut masters: Vec<&'a Element> = list.iter().copied().filter(|m| used.contains(name(m))).take(MOST_MASTERS).collect();
        if masters.is_empty() {
            masters.extend(list.first());
        }
        out.size = masters.first().and_then(|m| out.page_size(m)).unwrap_or((10_080_000.0, 5_670_000.0));
        for m in masters {
            let master = out.master(Some(m));
            out.masters.push(master);
        }
        if out.masters.is_empty() {
            let master = out.master(None);
            out.masters.push(master);
        }
        out
    }

    fn page_size(&self, page: &Element) -> Option<(f64, f64)> {
        let layout = self.pages.named("style:page-layout", page.attr("style:page-layout-name")?)?;
        let props = layout.child("style:page-layout-properties")?;
        // PowerPoint's own limits: 1 to 56 inches.
        let side = |name| Some(emu(props.attr(name)?)?.clamp(914_400, 51_206_400) as f64);
        Some((side("fo:page-width")?, side("fo:page-height")?))
    }

    fn master(&mut self, e: Option<&'a Element>) -> Master<'a> {
        let styles = self.pages.clone();
        let name = e.and_then(|e| e.attr("style:name")).unwrap_or("");
        let frame = |wanted: &str| e.and_then(|e| e.all("draw:frame").find(|f| class(f) == wanted));
        let (title, outline) = (frame("title"), frame("outline"));
        let fallback = |kind: &str| {
            styles
                .by_family("presentation")
                .find(|s| s.attr("style:name") == Some(&format!("{name}-{kind}")))
                .and_then(|s| s.attr("style:name"))
        };
        let style = |f: Option<&'a Element>, kind: &str| f.and_then(|f| f.attr("presentation:style-name")).or_else(|| fallback(kind));
        let (title_levels, _) = self.levels(&styles, "presentation", style(title, "title"), None);
        let (mut body, list) = self.levels(&styles, "presentation", style(outline, "outline1"), None);
        body.resize(9, body[body.len() - 1].clone());
        if let Some(list) = list {
            let all = levels(list);
            body = body.into_iter().enumerate().map(|(n, f)| f.listed(all[n].as_ref(), true, None, &self.fonts)).collect();
        }
        let (w, h) = self.size;
        let part = |x: f64, y: f64, across: f64, down: f64| Placed { x: w * x, y: h * y, w: w * across, h: h * down, ..Placed::default() };
        let boxes = [title.map_or(part(0.05, 0.04, 0.9, 0.17), Placed::of), outline.map_or(part(0.05, 0.23, 0.9, 0.66), Placed::of)];

        // Its own page's, or in older files the style for its background.
        let mut look = Look::of(&styles, "drawing-page", e.and_then(|e| e.attr("draw:style-name")), "style:drawing-page-properties");
        if look.get("draw:fill").is_none_or(|f| f == "none") {
            look = Look::of(&styles, "presentation", Some(&format!("{name}-background")), "style:graphic-properties");
        }
        let (background, dark) = self.background(&look, &styles);
        Master { element: e, name, title: title_levels, body, boxes, background, dark }
    }

    /// `p:bg`, if there's something, and whether it's dark.
    fn background(&mut self, look: &Look, styles: &Styles) -> (Option<String>, bool) {
        let fill = draw::fill(look, styles, &mut self.media, self.size, "").filter(|f| f != "<a:noFill/>");
        let dark = match look.get("draw:fill") {
            Some("solid") => look.get("draw:fill-color").and_then(color),
            Some("gradient") => {
                let gradient = look.get("draw:fill-gradient-name").and_then(|n| styles.named("draw:gradient", n));
                gradient
                    .and_then(|g| Some((color(g.attr("draw:start-color")?)?, color(g.attr("draw:end-color")?)?)))
                    .map(|(a, b)| std::array::from_fn(|i| ((a[i] as u16 + b[i] as u16) / 2) as u8))
            }
            _ => None,
        };
        (fill.map(|f| format!("<p:bg><p:bgPr>{f}<a:effectLst/></p:bgPr></p:bg>")), dark.is_some_and(is_dark))
    }

    fn write(mut self) -> Result<Vec<u8>> {
        let (title, author) = (self.file.title(), self.file.author());
        self.media.package.properties(title.as_deref(), author.as_deref())?;
        for i in 0..self.masters.len() {
            self.write_master(i)?;
        }
        let mut authors: Vec<(String, String, usize)> = Vec::new();
        let mut notes = 0;
        for (i, slide) in self.body.all("draw:page").enumerate() {
            self.write_slide(i + 1, slide, &mut notes, &mut authors)?;
        }
        self.write_presentation(notes > 0, &authors)?;
        self.media.package.finish()
    }

    fn put(&mut self, name: &str, kind: &str, xml: &str, relations: &Relations) -> Result<()> {
        self.media.package.part(name, &format!("officedocument.{kind}"), xml, relations)
    }

    // ---- masters and layouts ----

    fn write_master(&mut self, at: usize) -> Result<()> {
        let number = at + 1;
        let first = at * LAYOUTS.len() + 1;
        let mut part = Part::new(&self.pages, self.masters[at].dark, "../slides/");
        let mut list = String::new();
        for i in 0..LAYOUTS.len() {
            let id = part.relations.to("slideLayout", &format!("../slideLayouts/slideLayout{}.xml", first + i));
            // Masters and layouts share one run of ids.
            _ = write!(list, "<p:sldLayoutId id=\"{}\" r:id=\"{id}\"/>", 0x8000_0000u32 as usize + number + first - 1 + i);
        }
        part.relations.to("theme", &format!("../theme/theme{number}.xml"));
        let mut shapes = String::new();
        if let Some(e) = self.masters[at].element {
            part.number(e);
            let mut placed = [false; 5];
            for s in e.elements() {
                let places = ["title", "outline", "date-time", "footer", "page-number"];
                let place = places.iter().position(|c| *c == class(s)).filter(|p| !std::mem::replace(&mut placed[*p], true));
                let tag = match place {
                    Some(0) => "type=\"title\"".to_string(),
                    Some(1) => "type=\"body\" idx=\"1\"".to_string(),
                    Some(n) => format!("{} idx=\"{}\"", FOOTERS[n - 2].1, n),
                    None => String::new(),
                };
                let base = match place {
                    Some(0) => self.masters[at].title.clone(),
                    Some(1) => self.masters[at].body.clone(),
                    _ => vec![self.other.clone()],
                };
                let holder = place.map(|_| shape::Holder { tag, base });
                self.shape(&mut part, s, holder.as_ref(), &mut shapes);
            }
        }
        let master = &self.masters[at];
        let white = "<p:bg><p:bgPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>";
        let mut xml = format!(
            "<p:sldMaster {NAMESPACES}><p:cSld>{}{}{shapes}</p:spTree></p:cSld>{}<p:sldLayoutIdLst>{list}</p:sldLayoutIdLst><p:txStyles>",
            master.background.as_deref().unwrap_or(white),
            tree(),
            color_map()
        );
        let others = vec![self.other.clone(); 9];
        for (tag, levels) in [("titleStyle", &master.title), ("bodyStyle", &master.body), ("otherStyle", &others)] {
            _ = write!(xml, "<p:{tag}>");
            write_levels(&mut xml, levels, master.dark);
            _ = write!(xml, "</p:{tag}>");
        }
        xml.push_str("</p:txStyles></p:sldMaster>");
        let xml = part.relations.embed(&xml, "../media/");
        let name = master.element.and_then(|e| e.attr("style:display-name")).unwrap_or(master.name);
        let theme = self.theme(master, if name.is_empty() { "Office Theme" } else { name });
        self.put(&format!("ppt/slideMasters/slideMaster{number}.xml"), "presentationml.slideMaster", &xml, &part.relations)?;
        self.put(&format!("ppt/theme/theme{number}.xml"), "theme", &theme, &Relations::default())?;
        for i in 0..LAYOUTS.len() {
            let mut relations = Relations::default();
            relations.to("slideMaster", &format!("../slideMasters/slideMaster{number}.xml"));
            let xml = self.layout(at, i);
            self.put(&format!("ppt/slideLayouts/slideLayout{}.xml", first + i), "presentationml.slideLayout", &xml, &relations)?;
        }
        Ok(())
    }

    fn layout(&self, at: usize, i: usize) -> String {
        let (kind, name, places) = LAYOUTS[i];
        let master = &self.masters[at];
        let (w, h) = self.size;
        let [title, body] = master.boxes;
        let half = Placed { w: body.w * 0.49, ..body };
        let mut shapes = String::new();
        let mut id = 1;
        for place in places {
            id += 1;
            let (tag, at, prompt) = match *place {
                "ctrTitle" => ("type=\"ctrTitle\"", Some(Placed { x: w * 0.1, y: h * 0.2, w: w * 0.8, h: h * 0.3, ..title }), "title"),
                "subTitle" => {
                    ("type=\"subTitle\" idx=\"1\"", Some(Placed { x: w * 0.1, y: h * 0.55, w: w * 0.8, h: h * 0.25, ..body }), "text")
                }
                "title" => ("type=\"title\"", master.element.is_none().then_some(title), "title"),
                "left" => ("sz=\"half\" idx=\"1\"", Some(half), "text"),
                "right" => ("sz=\"half\" idx=\"2\"", Some(Placed { x: body.x + body.w - half.w, ..half }), "text"),
                _ => ("idx=\"1\"", Some(body), "text"),
            };
            let at = at.map(|a| a.write("a:xfrm")).unwrap_or_default();
            let list = if *place == "subTitle" {
                "<a:lstStyle><a:lvl1pPr marL=\"0\" indent=\"0\" algn=\"ctr\"><a:buNone/></a:lvl1pPr></a:lstStyle>"
            } else {
                "<a:lstStyle/>"
            };
            _ = write!(
                shapes,
                "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Placeholder {}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph {tag}/></p:nvPr></p:nvSpPr>\
                 <p:spPr>{at}</p:spPr><p:txBody><a:bodyPr/>{list}<a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit Master {prompt} style</a:t></a:r></a:p></p:txBody></p:sp>",
                id - 1
            );
        }
        for (wanted, tag, index) in FOOTERS {
            if !master.element.is_some_and(|m| m.elements().any(|f| class(f) == wanted)) {
                continue;
            }
            id += 1;
            let field = if wanted == "page-number" {
                "<a:fld id=\"{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}\" type=\"slidenum\"><a:rPr lang=\"en-US\"/><a:t>‹#›</a:t></a:fld>"
            } else {
                ""
            };
            _ = write!(
                shapes,
                "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Footer {}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph {tag} idx=\"{index}\"/></p:nvPr></p:nvSpPr>\
                 <p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p>{field}<a:endParaRPr lang=\"en-US\"/></a:p></p:txBody></p:sp>",
                id - 1
            );
        }
        format!(
            "<p:sldLayout {NAMESPACES} type=\"{kind}\" preserve=\"1\"><p:cSld name=\"{name}\">{}{shapes}</p:spTree></p:cSld>\
             <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>",
            tree()
        )
    }

    fn theme(&self, master: &Master, name: &str) -> String {
        let own = master.element.and_then(|m| m.child("loext:theme")).and_then(|t| t.child("loext:theme-colors"));
        const COLORS: [(&str, &str, &str); 12] = [
            ("dk1", "dark1", "000000"),
            ("lt1", "light1", "FFFFFF"),
            ("dk2", "dark2", "44546A"),
            ("lt2", "light2", "E7E6E6"),
            ("accent1", "accent1", "18A303"),
            ("accent2", "accent2", "0369A3"),
            ("accent3", "accent3", "A33E03"),
            ("accent4", "accent4", "8E03A3"),
            ("accent5", "accent5", "C99C00"),
            ("accent6", "accent6", "C9211E"),
            ("hlink", "hyperlink", "0000EE"),
            ("folHlink", "followed-hyperlink", "551A8B"),
        ];
        let colors: String = COLORS
            .iter()
            .map(|(tag, theirs, usual)| {
                let color = own
                    .and_then(|o| o.all("loext:color").find(|c| c.attr("loext:name") == Some(theirs)))
                    .and_then(|c| color(c.attr("loext:color")?));
                // Automatic text is this theme's first two, which are black and white.
                let color = color.filter(|_| !matches!(*tag, "dk1" | "lt1"));
                let hex = color.map_or(usual.to_string(), |[r, g, b]| format!("{r:02X}{g:02X}{b:02X}"));
                format!("<a:{tag}><a:srgbClr val=\"{hex}\"/></a:{tag}>")
            })
            .collect();
        let font = |levels: &[Full]| levels[0].chars.font.clone().unwrap_or_else(|| "Arial".into());
        let fonts: String = [("majorFont", font(&master.title)), ("minorFont", font(&master.body))]
            .iter()
            .map(|(n, f)| format!("<a:{n}><a:latin typeface=\"{}\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:{n}>", escape(f)))
            .collect();
        let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>";
        let effect = "<a:effectStyle><a:effectLst/></a:effectStyle>";
        let line = |w: u32| format!("<a:ln w=\"{w}\">{fill}</a:ln>");
        format!(
            "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"{0}\"><a:themeElements><a:clrScheme name=\"{0}\">{colors}</a:clrScheme>\
             <a:fontScheme name=\"{0}\">{fonts}</a:fontScheme><a:fmtScheme name=\"Office\"><a:fillStyleLst>{fill}{fill}{fill}</a:fillStyleLst>\
             <a:lnStyleLst>{1}{2}{3}</a:lnStyleLst><a:effectStyleLst>{effect}{effect}{effect}</a:effectStyleLst><a:bgFillStyleLst>{fill}{fill}{fill}</a:bgFillStyleLst>\
             </a:fmtScheme></a:themeElements></a:theme>",
            escape(name),
            line(9525),
            line(25400),
            line(38100)
        )
    }

    // ---- slides ----

    fn write_slide(
        &mut self,
        number: usize,
        slide: &'a Element,
        notes: &mut usize,
        authors: &mut Vec<(String, String, usize)>,
    ) -> Result<()> {
        let at = slide.attr("draw:master-page-name").and_then(|n| self.masters.iter().position(|m| m.name == n)).unwrap_or(0);
        let styles = self.slides.clone();
        let look = Look::of(&styles, "drawing-page", slide.attr("draw:style-name"), "style:drawing-page-properties");
        let (mut background, mut dark) = self.background(&look, &styles);
        if background.is_none() {
            dark = self.masters[at].dark;
            if look.is("presentation:background-visible", "false") {
                dark = false;
                background =
                    Some("<p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>".into());
            }
        }
        let mut part = Part::new(&styles, dark, "");
        part.fields =
            Fields { number: Some(number), count: self.count, name: slide_name(slide.attr("draw:name"), number), ..self.fields(slide) };
        part.master = self.masters[at].name;
        part.number(slide);

        let has = |wanted: &str| slide.all("draw:frame").filter(|f| class(f) == wanted).count();
        let (titles, outlines, subtitles) = (has("title"), has("outline"), has("subtitle"));
        let layout = match (titles, outlines, subtitles) {
            (_, 0, 1..) => 0,
            (_, 1, _) => 1,
            (_, 2.., _) => 2,
            (1.., ..) => 3,
            _ => 4,
        };
        part.relations.to("slideLayout", &format!("../slideLayouts/slideLayout{}.xml", at * LAYOUTS.len() + layout + 1));

        let mut shapes = String::new();
        let mut used = [0; 2];
        for e in slide.elements() {
            let master = &self.masters[at];
            let holder = match class(e) {
                "title" if used[0] == 0 => {
                    used[0] = 1;
                    let kind = if layout == 0 { "ctrTitle" } else { "title" };
                    Some(shape::Holder { tag: format!("type=\"{kind}\""), base: master.title.clone() })
                }
                "subtitle" if layout == 0 && used[1] == 0 => {
                    used[1] = 1;
                    Some(shape::Holder { tag: "type=\"subTitle\" idx=\"1\"".into(), base: Vec::new() })
                }
                "outline" if used[1] < 2 => {
                    used[1] += 1;
                    let size = if layout == 2 { "sz=\"half\" " } else { "" };
                    Some(shape::Holder { tag: format!("{size}idx=\"{}\"", used[1]), base: master.body.clone() })
                }
                _ => None,
            };
            self.shape(&mut part, e, holder.as_ref(), &mut shapes);
        }
        let objects = !look.is("presentation:background-objects-visible", "false");
        if objects {
            self.write_footers(&mut part, at, &look, &mut shapes);
        }

        let mut xml = format!("<p:sld {NAMESPACES}");
        if look.is("presentation:visibility", "hidden") {
            xml.push_str(" show=\"0\"");
        }
        if !objects {
            xml.push_str(" showMasterSp=\"0\"");
        }
        _ = write!(
            xml,
            "><p:cSld>{}{}{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
            background.unwrap_or_default(),
            tree()
        );
        let xml = part.relations.embed(&xml, "../media/");
        if let Some(page) = slide.child("presentation:notes") {
            self.write_notes(&mut part, page, number, notes)?;
        }
        let comments: Vec<&Element> = slide.all("office:annotation").chain(slide.all("officeooo:annotation")).collect();
        if !comments.is_empty() {
            part.relations.to("comments", &format!("../comments/comment{number}.xml"));
            let xml = comments_xml(&comments, authors);
            self.put(&format!("ppt/comments/comment{number}.xml"), "presentationml.comments", &xml, &Relations::default())?;
        }
        self.put(&format!("ppt/slides/slide{number}.xml"), "presentationml.slide", &xml, &part.relations)
    }

    /// The footer, header and date a page has declared.
    fn fields(&self, page: &Element) -> Fields {
        let declared = |attr: &str, kind: &str| -> Option<&'a Element> {
            let name = page.attr(attr)?;
            self.body.elements().find(|d| d.name == kind && d.attr("presentation:name") == Some(name))
        };
        let date = declared("presentation:use-date-time-name", "presentation:date-time-decl");
        Fields {
            footer: declared("presentation:use-footer-name", "presentation:footer-decl").map(|d| d.text()),
            header: declared("presentation:use-header-name", "presentation:header-decl").map(|d| d.text()),
            date: date.map(|d| (d.text(), d.attr("presentation:source") != Some("current-date"))),
            ..Fields::default()
        }
    }

    /// The footers a slide shows from its master. In a `.pptx` they're shapes on the slide.
    fn write_footers(&mut self, part: &mut Part<'a>, at: usize, look: &Look, out: &mut String) {
        let Some(master) = self.masters[at].element else { return };
        for ((wanted, tag, index), shown) in FOOTERS.into_iter().zip(["date-time", "footer", "page-number"]) {
            if !look.is(&format!("presentation:display-{shown}"), "true") {
                continue;
            }
            let empty = match wanted {
                "footer" => part.fields.footer.as_ref().is_none_or(|f| f.is_empty()),
                "date-time" => part.fields.date.as_ref().is_none_or(|d| d.0.is_empty() && d.1),
                _ => false,
            };
            let Some(frame) = master.elements().find(|f| class(f) == wanted) else { continue };
            // One with words of its own shows those.
            let words = frame.text();
            if words.len() > 0x4000 || empty && words.trim().trim_matches(['<', '>']).len() < 3 {
                continue;
            }
            let styles = std::mem::replace(&mut part.styles, self.pages.clone());
            let holder = shape::Holder { tag: format!("{tag} idx=\"{index}\""), base: vec![self.other.clone()] };
            self.shape(part, frame, Some(&holder), out);
            part.styles = styles;
        }
    }

    fn write_notes(&mut self, slide: &mut Part<'a>, page: &'a Element, number: usize, count: &mut usize) -> Result<()> {
        let blank = |e: &Element| e.text().trim().is_empty();
        if page.elements().all(|e| !matches!(class(e), "notes") || blank(e)) {
            return Ok(());
        }
        *count += 1;
        slide.relations.to("notesSlide", &format!("../notesSlides/notesSlide{count}.xml"));
        let mut part = Part::new(&self.slides, false, "../slides/");
        part.fields = Fields { number: Some(number), count: self.count, ..self.fields(page) };
        part.relations.to("notesMaster", "../notesMasters/notesMaster1.xml");
        part.relations.to("slide", &format!("../slides/slide{number}.xml"));
        let mut shapes = String::new();
        for e in page.elements() {
            if e.name == "draw:page-thumbnail" {
                let id = part.next_id();
                _ = write!(
                    shapes,
                    "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Slide Image\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr>\
                     <p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr><p:spPr>{}</p:spPr></p:sp>",
                    Placed::of(e).write("a:xfrm")
                );
                continue;
            }
            let holder = (class(e) == "notes").then(|| shape::Holder { tag: "type=\"body\" idx=\"1\"".into(), base: Vec::new() });
            if class(e).is_empty() || holder.is_some() {
                self.shape(&mut part, e, holder.as_ref(), &mut shapes);
            }
        }
        let xml = format!(
            "<p:notes {NAMESPACES}><p:cSld>{}{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>",
            tree()
        );
        let xml = part.relations.embed(&xml, "../media/");
        self.put(&format!("ppt/notesSlides/notesSlide{count}.xml"), "presentationml.notesSlide", &xml, &part.relations)
    }

    fn write_presentation(&mut self, notes: bool, authors: &[(String, String, usize)]) -> Result<()> {
        let mut relations = Relations::default();
        let mut xml = format!("<p:presentation {NAMESPACES} saveSubsetFonts=\"1\"><p:sldMasterIdLst>");
        for i in 0..self.masters.len() {
            let id = relations.to("slideMaster", &format!("slideMasters/slideMaster{}.xml", i + 1));
            _ = write!(xml, "<p:sldMasterId id=\"{}\" r:id=\"{id}\"/>", 0x8000_0000u32 as usize + i * (LAYOUTS.len() + 1));
        }
        xml.push_str("</p:sldMasterIdLst>");
        let page = self.masters[0].element.and_then(|m| m.child("presentation:notes"));
        let size = page.and_then(|p| self.page_size(p)).unwrap_or((6_858_000.0, 9_144_000.0));
        if notes {
            let id = relations.to("notesMaster", "notesMasters/notesMaster1.xml");
            _ = write!(xml, "<p:notesMasterIdLst><p:notesMasterId r:id=\"{id}\"/></p:notesMasterIdLst>");
            self.write_notes_master(size)?;
        }
        if self.count > 0 {
            xml.push_str("<p:sldIdLst>");
            for i in 1..=self.count {
                let id = relations.to("slide", &format!("slides/slide{i}.xml"));
                _ = write!(xml, "<p:sldId id=\"{}\" r:id=\"{id}\"/>", 255 + i);
            }
            xml.push_str("</p:sldIdLst>");
        }
        _ = write!(
            xml,
            "<p:sldSz cx=\"{:.0}\" cy=\"{:.0}\"/><p:notesSz cx=\"{:.0}\" cy=\"{:.0}\"/><p:defaultTextStyle>",
            self.size.0, self.size.1, size.0, size.1
        );
        write_levels(&mut xml, &vec![self.other.clone(); 9], false);
        xml.push_str("</p:defaultTextStyle></p:presentation>");
        if !authors.is_empty() {
            relations.to("commentAuthors", "commentAuthors.xml");
            let mut list = format!("<p:cmAuthorLst {NAMESPACES}>");
            for (i, (name, initials, last)) in authors.iter().enumerate() {
                _ = write!(
                    list,
                    "<p:cmAuthor id=\"{i}\" name=\"{}\" initials=\"{}\" lastIdx=\"{last}\" clrIdx=\"{i}\"/>",
                    escape(name),
                    escape(initials)
                );
            }
            list.push_str("</p:cmAuthorLst>");
            self.put("ppt/commentAuthors.xml", "presentationml.commentAuthors", &list, &Relations::default())?;
        }
        relations.to("theme", "theme/theme1.xml");
        self.put("ppt/presentation.xml", "presentationml.presentation.main", &xml, &relations)
    }

    fn write_notes_master(&mut self, (w, h): (f64, f64)) -> Result<()> {
        let theme = self.masters.len() + 1;
        let part = |x: f64, y: f64, across: f64, down: f64| {
            Placed { x: w * x, y: h * y, w: w * across, h: h * down, ..Placed::default() }.write("a:xfrm")
        };
        let mut xml = format!(
            "<p:notesMaster {NAMESPACES}><p:cSld><p:bg><p:bgPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>{}\
             <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"sldImg\" idx=\"2\"/></p:nvPr></p:nvSpPr>\
             <p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"000000\"/></a:solidFill></a:ln></p:spPr></p:sp>\
             <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"body\" sz=\"quarter\" idx=\"1\"/></p:nvPr></p:nvSpPr>\
             <p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit Master text styles</a:t></a:r></a:p></p:txBody></p:sp>\
             </p:spTree></p:cSld>{}<p:notesStyle>",
            tree(),
            part(0.15, 0.08, 0.7, 0.38),
            part(0.1, 0.5, 0.8, 0.43),
            color_map()
        );
        let style = self.pages.by_family("presentation").find(|s| s.attr("style:name").is_some_and(|n| n.ends_with("-notes")));
        let pages = self.pages.clone();
        let (mut levels, _) = self.levels(&pages, "presentation", style.and_then(|s| s.attr("style:name")), None);
        levels.resize(9, levels[levels.len() - 1].clone());
        write_levels(&mut xml, &levels, false);
        xml.push_str("</p:notesStyle></p:notesMaster>");
        let mut relations = Relations::default();
        relations.to("theme", &format!("../theme/theme{theme}.xml"));
        self.put("ppt/notesMasters/notesMaster1.xml", "presentationml.notesMaster", &xml, &relations)?;
        let theme_xml = self.theme(&self.masters[0], "Notes");
        self.put(&format!("ppt/theme/theme{theme}.xml"), "theme", &theme_xml, &Relations::default())
    }
}

fn color_map() -> &'static str {
    "<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" \
     accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>"
}

/// `a:lvl1pPr` and on, with all they say.
fn write_levels(out: &mut String, levels: &[Full], dark: bool) {
    let nothing = Full::default();
    for (i, level) in levels.iter().enumerate() {
        let mut chars = String::new();
        text::write_chars(&mut chars, "defRPr", &level.chars, &nothing.chars, dark, "");
        level.write_para(out, &format!("lvl{}pPr", i + 1), i, &nothing, &chars);
    }
}

fn comments_xml(comments: &[&Element], authors: &mut Vec<(String, String, usize)>) -> String {
    let mut xml = format!("<p:cmLst {NAMESPACES}>");
    for c in comments {
        let text = |name: &str| c.child(name).map(|e| e.text()).unwrap_or_default();
        let name = text("dc:creator");
        let at = authors.iter().position(|a| a.0 == name).unwrap_or_else(|| {
            let own = text("meta:creator-initials");
            let made: String = name.split_whitespace().filter_map(|w| w.chars().next()).take(9).collect();
            authors.push((name, if own.is_empty() { made } else { own }, 0));
            authors.len() - 1
        });
        authors[at].2 += 1;
        let date = text("dc:date");
        let date = date.get(..19).filter(|d| {
            d.bytes().enumerate().all(|(i, b)| b.is_ascii_digit() || matches!((i, b), (4 | 7, b'-') | (10, b'T') | (13 | 16, b':')))
        });
        let date = date.map(|d| format!(" dt=\"{d}.000\"")).unwrap_or_default();
        let place = Placed::of(c);
        // Eighths of a point.
        let far = |v: f64| (v / 12_700.0 * 8.0).clamp(0.0, 1_048_576.0);
        let words: Vec<String> = c.elements().filter(|e| matches!(e.name.as_str(), "text:p" | "text:list")).map(|p| p.text()).collect();
        _ = write!(
            xml,
            "<p:cm authorId=\"{at}\"{date} idx=\"{}\"><p:pos x=\"{:.0}\" y=\"{:.0}\"/><p:text>{}</p:text></p:cm>",
            authors[at].2,
            far(place.x),
            far(place.y),
            words.iter().map(|w| escape(w)).collect::<Vec<_>>().join("\n")
        );
    }
    xml + "</p:cmLst>"
}

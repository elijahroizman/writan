//! Turns the deck into a `.pptx`: its masters with a layout for each arrangement its slides use,
//! then the slides, their notes and comments.
//!
//! A layout is found by what's in it: the old format has none, only a number for the arrangement on
//! each slide and the places of what's there. Colors are the other half of what a slide follows. An
//! old slide can have a color scheme of its own, where a `.pptx` slide takes its master's, so a slide
//! with other colors gets a copy of its master in those.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use super::color::Scheme;
use super::deck::{place, Comment, Deck, Page, MOST_MASTERS};
use super::package::{Package, Relations, NAMESPACES};
use super::paint;
use super::part::{Holder, Part};
use super::picture::Store;
use super::shape::{Rect, Shape};
use super::style::{write_levels, Levels};
use super::text::{role, Footers, Mark, Now};
use super::xml::{emu, escape};

/// Placeholders with a place of their own on one slide. PowerPoint's layouts have eight.
const MOST_SLOTS: usize = 64;

/// A place on a layout for a slide to fill: its index, and what it's for ([`place`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Slot {
    index: u32,
    id: u8,
}

/// A layout: the arrangement's number, the title master it's from, and its places.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Layout {
    kind: u32,
    title: Option<usize>,
    slots: Vec<Slot>,
}

/// A master in one set of colors.
struct Look {
    main: Option<usize>,
    scheme: Scheme,
    layouts: Vec<Layout>,
}

/// What a slide's shapes are placed by: the look, its layout, and the index of each placeholder.
struct Placing {
    look: usize,
    layout: usize,
    /// By the shape's number.
    slots: HashMap<u32, Slot>,
}

type Result<T> = std::result::Result<T, String>;

fn is_title(id: u8) -> bool {
    matches!(id, place::TITLE | place::CENTER_TITLE | place::VERTICAL_TITLE)
}

pub fn write(deck: &mut Deck, pictures: &[u8], now: Now) -> Result<Vec<u8>> {
    let mut package = Package::new("ppt/presentation.xml");
    package.properties(deck.file.title.as_deref(), deck.file.author.as_deref())?;
    let mut store = Store::read(deck.picture_list, pictures);

    let mut looks: Vec<Look> = Vec::new();
    for (i, master) in deck.masters.iter().enumerate().filter(|(_, m)| m.main.is_none()).take(MOST_MASTERS) {
        looks.push(Look { main: Some(i), scheme: deck.scheme(&master.page, Some(i)), layouts: Vec::new() });
    }
    let placings: Vec<Placing> = (0..deck.slides.len()).map(|i| place_slide(deck, &mut looks, i)).collect();
    if looks.is_empty() {
        looks.push(Look { main: None, scheme: super::color::DEFAULT_SCHEME, layouts: Vec::new() });
    }
    for look in &mut looks {
        add_usual_layouts(deck, look);
    }

    // Slides link to each other by the names their parts will have.
    let names: HashMap<u32, usize> = deck.slides.iter().enumerate().map(|(i, s)| (s.id, i + 1)).collect();
    let mut first_layout = Vec::new();
    let mut layouts = 0;
    for (i, look) in looks.iter().enumerate() {
        first_layout.push(layouts + 1);
        write_master(deck, &mut package, &mut store, &names, now, look, i + 1, layouts)?;
        layouts += look.layouts.len();
    }

    let mut authors = Authors::default();
    let mut notes = 0;
    // Each page of notes is one slide's.
    let mut notes_left = std::mem::take(&mut deck.notes);
    for i in 0..deck.slides.len() {
        let texts = std::mem::take(&mut deck.slides[i].texts);
        let (placing, slide) = (&placings[i], &deck.slides[i]);
        let look = &looks[placing.look];
        let layout = &look.layouts[placing.layout];
        let mut part = Part::new(deck, &mut package, &mut store, &names, now, slide.master, look.scheme, "");
        part.relations.to("slideLayout", &format!("../slideLayouts/slideLayout{}.xml", first_layout[placing.look] + placing.layout));
        part.number = Some(deck.first_number as i64 + i as i64);
        part.footers = footers_of(deck, slide.footers.as_ref(), slide.layout);
        part.texts = texts;
        part.name_shapes(&slide.page.drawing);

        let mut shapes = String::new();
        let mut filled = Vec::new();
        for shape in &slide.page.drawing.shapes {
            let holder = match (placing.slots.get(&shape.id), shape.footer()) {
                (Some(slot), _) => {
                    filled.push(slot.index);
                    Some(slot_holder(deck, look, layout, *slot))
                }
                (None, Some(id)) => footer_holder(deck, slide.master, id),
                _ => None,
            };
            part.write_shape(&mut shapes, shape, holder.as_ref());
        }
        write_lost_texts(deck, &mut part, &mut shapes, look, layout, &filled);
        write_footers(deck, &mut part, &mut shapes, slide.master, &slide.page);

        let mut xml = format!("<p:sld {NAMESPACES}");
        if slide.hidden {
            xml.push_str(" show=\"0\"");
        }
        if !slide.page.follows_shapes {
            xml.push_str(" showMasterSp=\"0\"");
        }
        xml.push_str("><p:cSld>");
        if !slide.page.follows_background {
            part.write_background(&mut xml, &slide.page);
        }
        let _ = write!(xml, "{}{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>", tree());
        let mut relations = std::mem::take(&mut part.relations);

        if let Some(page) = slide.notes.and_then(|id| notes_left.remove(&id)).map(|r| Page::read(&r)) {
            notes += 1;
            relations.to("notesSlide", &format!("../notesSlides/notesSlide{notes}.xml"));
            let mut part = Part::new(deck, &mut package, &mut store, &names, now, slide.master, looks[0].scheme, "../slides/");
            part.relations.to("notesMaster", "../notesMasters/notesMaster1.xml");
            part.relations.to("slide", &format!("../slides/slide{}.xml", i + 1));
            part.number = Some(deck.first_number as i64 + i as i64);
            part.footers = deck.notes_footers.clone().unwrap_or_default();
            let xml = notes_xml(deck, &mut part, &page);
            let relations = std::mem::take(&mut part.relations);
            package.part(
                &format!("ppt/notesSlides/notesSlide{notes}.xml"),
                "officedocument.presentationml.notesSlide",
                &xml,
                &relations,
            )?;
        }
        if !slide.comments.is_empty() {
            relations.to("comments", &format!("../comments/comment{}.xml", i + 1));
            let xml = comments_xml(&slide.comments, &mut authors);
            package.part(
                &format!("ppt/comments/comment{}.xml", i + 1),
                "officedocument.presentationml.comments",
                &xml,
                &Relations::default(),
            )?;
        }
        package.part(&format!("ppt/slides/slide{}.xml", i + 1), "officedocument.presentationml.slide", &xml, &relations)?;
    }
    write_presentation(deck, &mut package, &looks, layouts, notes > 0, &authors.list)?;
    package.finish()
}

fn tree() -> &'static str {
    "<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/>\
     <a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>"
}

// ---- which layout a slide has ----

fn place_slide(deck: &Deck, looks: &mut Vec<Look>, i: usize) -> Placing {
    let slide = &deck.slides[i];
    let main = deck.main_master(slide.master);
    let scheme = deck.scheme(&slide.page, slide.master);
    let look = looks.iter().position(|l| l.main == main && l.scheme == scheme).unwrap_or_else(|| {
        if looks.len() < MOST_MASTERS {
            looks.push(Look { main, scheme, layouts: Vec::new() });
            looks.len() - 1
        } else {
            looks.iter().position(|l| l.main == main).unwrap_or(0)
        }
    });

    // The places the slide's own list names, then any its shapes are in besides.
    let mut listed: BTreeMap<u32, u8> = BTreeMap::new();
    let mut title = false;
    let mut add = |listed: &mut BTreeMap<u32, u8>, position: u32, id: u8| -> Option<Slot> {
        if is_title(id) {
            // One to a slide, and the title goes without an index.
            return (!std::mem::replace(&mut title, true)).then(|| {
                listed.insert(0, id);
                Slot { index: 0, id }
            });
        }
        if listed.len() == MOST_SLOTS {
            return None;
        }
        let free = |n: &u32| !(10..13).contains(n) && !listed.contains_key(n);
        let index = Some(position).filter(|n| (1..9).contains(n) && free(n)).or_else(|| (13..).find(|n| free(n)))?;
        listed.insert(index, id);
        Some(Slot { index, id })
    };
    for (position, &id) in slide.slots.iter().enumerate().filter(|(_, id)| (place::TITLE..=place::PICTURE).contains(id)) {
        add(&mut listed, position as u32, id);
    }
    let mut slots = HashMap::new();
    let mut taken = Vec::new();
    for shape in &slide.page.drawing.shapes {
        let Some((id, position)) = shape.placeholder().filter(|(id, _)| (place::TITLE..=place::PICTURE).contains(id)) else { continue };
        let index = if is_title(id) {
            0
        } else if position == 0 {
            13
        } else {
            position
        };
        let slot = match listed.get(&index) {
            Some(&id) if !taken.contains(&index) && is_title(id) == (index == 0) => Some(Slot { index, id }),
            _ => add(&mut listed, position, id),
        };
        if let Some(slot) = slot {
            taken.push(slot.index);
            slots.insert(shape.id, slot);
        }
    }
    let layout = Layout {
        kind: slide.layout,
        title: slide.master.filter(|&m| deck.masters[m].main.is_some()),
        slots: listed.into_iter().map(|(index, id)| Slot { index, id }).collect(),
    };
    let layouts = &mut looks[look].layouts;
    let at = layouts.iter().position(|l| *l == layout).unwrap_or_else(|| {
        layouts.push(layout);
        layouts.len() - 1
    });
    Placing { look, layout: at, slots }
}

/// The layouts someone adding a slide looks for, where the deck's own slides have none like them.
fn add_usual_layouts(deck: &Deck, look: &mut Look) {
    let title = deck.masters.iter().position(|m| m.main.is_some() && m.main == look.main);
    let slot = |index: u32, id: u8| Slot { index, id };
    let usual = [
        (0, title, vec![slot(0, place::CENTER_TITLE), slot(1, place::SUBTITLE)]),
        (1, None, vec![slot(0, place::TITLE), slot(1, place::BODY)]),
        (8, None, vec![slot(0, place::TITLE), slot(1, place::BODY), slot(2, place::BODY)]),
        (7, None, vec![slot(0, place::TITLE)]),
        (0x10, None, Vec::new()),
    ];
    for (kind, title, slots) in usual {
        if !look.layouts.iter().any(|l| l.kind == kind) {
            look.layouts.push(Layout { kind, title, slots });
        }
    }
}

/// The type of text a place's own formatting is.
fn role_of(layout: &Layout, id: u8) -> u16 {
    match id {
        place::CENTER_TITLE => role::CENTER_TITLE,
        place::TITLE | place::VERTICAL_TITLE => role::TITLE,
        place::SUBTITLE => role::CENTER_BODY,
        _ => match layout.kind {
            8..=0xD | 0x12 => role::HALF_BODY,
            0xE => role::QUARTER_BODY,
            _ => role::BODY,
        },
    }
}

/// `p:ph` for a place.
fn slot_tag(layout: &Layout, slot: Slot) -> String {
    let (kind, upright) = match slot.id {
        place::TITLE => ("title", false),
        place::CENTER_TITLE => ("ctrTitle", false),
        place::VERTICAL_TITLE => ("title", true),
        place::SUBTITLE => ("subTitle", false),
        place::VERTICAL_BODY => ("body", true),
        place::VERTICAL_OBJECT => ("", true),
        place::CHART => ("chart", false),
        place::TABLE => ("tbl", false),
        place::CLIP_ART => ("clipArt", false),
        place::DIAGRAM => ("dgm", false),
        place::MEDIA => ("media", false),
        place::PICTURE => ("pic", false),
        _ => ("", false),
    };
    let mut out = String::from("<p:ph");
    if !kind.is_empty() {
        let _ = write!(out, " type=\"{kind}\"");
    }
    if upright {
        out.push_str(" orient=\"vert\"");
    }
    match role_of(layout, slot.id) {
        role::HALF_BODY => out.push_str(" sz=\"half\""),
        role::QUARTER_BODY => out.push_str(" sz=\"quarter\""),
        _ => {}
    }
    if slot.index > 0 {
        let _ = write!(out, " idx=\"{}\"", slot.index);
    }
    out.push_str("/>");
    out
}

fn slot_holder(deck: &Deck, look: &Look, layout: &Layout, slot: Slot) -> Holder {
    Holder {
        tag: slot_tag(layout, slot),
        levels: deck.styles(layout.title.or(look.main))[role_of(layout, slot.id) as usize].clone(),
        inherits: true,
    }
}

// ---- masters and layouts ----

const FOOTERS: [(u8, &str, u32); 3] = [
    (place::DATE, "type=\"dt\" sz=\"half\"", 10),
    (place::FOOTER, "type=\"ftr\" sz=\"quarter\"", 11),
    (place::NUMBER, "type=\"sldNum\" sz=\"quarter\"", 12),
];

/// The shape on a slide's master that says where a footer goes: the title master's, or the main one's.
fn footer_shape<'d, 'a>(deck: &'d Deck<'a>, master: Option<usize>, id: u8) -> Option<&'d Shape<'a>> {
    let master = &deck.masters[master?];
    // Every slide gets a copy of it, so not one with pages of text.
    let small = |s: &&Shape| s.text_box.is_none_or(|t| t.len() < 0x4000);
    master.page.placeholder(id).or_else(|| deck.masters[master.main?].page.placeholder(id)).filter(small)
}

/// How a footer's text looks: its master's shape holds that in its own run of text.
fn footer_levels(deck: &Deck, master: Option<usize>, id: u8) -> Levels {
    let mut levels = deck.styles(master)[role::OTHER as usize].clone();
    let text = footer_shape(deck, master, id).and_then(super::deck::text_of);
    if let Some(super::deck::Source::Own(text)) = text {
        levels = deck.styles(master)[text.role as usize].clone();
        let runs = text.runs();
        if let Some(ruler) = &text.ruler {
            levels[0].0 = ruler[0].over(&levels[0].0);
        }
        if let Some((_, _, para)) = runs.paras.first() {
            levels[0].0 = para.over(&levels[0].0);
        }
        if let Some((_, chars)) = runs.chars.first() {
            levels[0].1 = chars.over(&levels[0].1);
        }
        levels[0].1.extra = None;
    }
    levels
}

fn footer_holder(deck: &Deck, master: Option<usize>, id: u8) -> Option<Holder> {
    let (_, tag, index) = FOOTERS.into_iter().find(|f| f.0 == id)?;
    footer_shape(deck, master, id)?;
    Some(Holder { tag: format!("<p:ph {tag} idx=\"{index}\"/>"), levels: footer_levels(deck, master, id), inherits: true })
}

/// The footers a slide shows: its own settings, or the deck's.
fn footers_of(deck: &Deck, own: Option<&Footers>, layout: u32) -> Footers {
    if own.is_none() && layout == 0 && deck.bare_titles {
        return Footers::default();
    }
    own.or(deck.footers.as_ref()).cloned().unwrap_or_default()
}

/// Adds the footers a slide shows from its master, which in a `.pptx` are shapes on the slide.
fn write_footers<'a>(deck: &Deck<'a>, part: &mut Part<'_, '_, 'a>, out: &mut String, master: Option<usize>, page: &Page) {
    if !page.follows_shapes
        || master.is_some_and(|m| {
            deck.masters[m].main.is_some() && !deck.masters[m].page.follows_shapes && footer_shape(deck, Some(m), place::NUMBER).is_none()
        })
    {
        return;
    }
    for (id, ..) in FOOTERS {
        let (shown, mark) = match id {
            place::DATE => (part.footers.date, Mark::FooterDate),
            place::NUMBER => (part.footers.number, Mark::SlideNumber),
            _ => (part.footers.footer.as_ref().is_some_and(|f| !f.is_empty()), Mark::Footer),
        };
        // From PowerPoint 2007 on, the slide has them itself.
        if !shown || page.drawing.shapes.iter().any(|s| s.footer() == Some(id) || s.placeholder().is_some_and(|p| p.0 == id)) {
            continue;
        }
        let (Some(shape), Some(holder)) = (footer_shape(deck, master, id), footer_holder(deck, master, id)) else { continue };
        part.write_placed(out, shape, &holder, mark);
    }
}

/// What a layout's places are inside: the master's title, its body, and for a slide of just a title
/// and subtitle, those.
fn slot_box(deck: &Deck, look: &Look, layout: &Layout, at: usize) -> Rect {
    let (w, h) = deck.size;
    let part = |l: i32, t: i32, r: i32, b: i32| Rect { left: w / 100 * l, top: h / 100 * t, right: w / 100 * r, bottom: h / 100 * b };
    let anchor = |id: u8| look.main.and_then(|m| deck.masters[m].page.placeholder(id)).and_then(|s| s.anchor);
    let slot = layout.slots[at];
    let title = anchor(place::MASTER_TITLE).unwrap_or(part(5, 4, 95, 20));
    match slot.id {
        place::CENTER_TITLE => return part(7, 31, 93, 52),
        place::SUBTITLE => return part(15, 57, 85, 82),
        id if is_title(id) => return title,
        _ => {}
    }
    let body = anchor(place::MASTER_BODY).unwrap_or(part(5, 23, 95, 89));
    let gap = w / 50;
    let (half_w, half_h) = ((body.width() - gap) / 2, (body.height() - gap) / 2);
    let left = Rect { right: body.left + half_w, ..body };
    let right = Rect { left: body.right - half_w, ..body };
    let top = |r: Rect| Rect { bottom: r.top + half_h, ..r };
    let low = |r: Rect| Rect { top: r.bottom - half_h, ..r };
    let boxes: &[Rect] = &match layout.kind {
        8 | 0x12 => vec![left, right],
        9 => vec![top(body), low(body)],
        0xA => vec![left, top(right), low(right)],
        0xB => vec![top(left), low(left), right],
        0xD => vec![top(left), top(right), low(body)],
        0xE => vec![top(left), top(right), low(left), low(right)],
        0xF => vec![Rect { top: title.top, ..body }],
        _ => vec![body],
    };
    let nth = layout.slots[..at].iter().filter(|s| !is_title(s.id)).count();
    boxes[nth.min(boxes.len() - 1)]
}

#[allow(clippy::too_many_arguments)]
fn write_master<'a>(
    deck: &Deck<'a>,
    package: &mut Package,
    store: &mut Store<'a>,
    names: &HashMap<u32, usize>,
    now: Now,
    look: &Look,
    number: usize,
    layouts: usize,
) -> Result<()> {
    let styles = deck.styles(look.main);
    let mut part = Part::new(deck, package, store, names, now, look.main, look.scheme, "../slides/");
    let mut list = String::new();
    for i in 0..look.layouts.len() {
        let id = part.relations.to("slideLayout", &format!("../slideLayouts/slideLayout{}.xml", layouts + i + 1));
        // Masters and layouts share one run of ids.
        let _ = write!(list, "<p:sldLayoutId id=\"{}\" r:id=\"{id}\"/>", 0x8000_0000u32 as usize + number + layouts + i);
    }
    part.relations.to("theme", &format!("../theme/theme{number}.xml"));

    let mut xml = format!("<p:sldMaster {NAMESPACES}><p:cSld>");
    let page = look.main.map(|m| &deck.masters[m].page);
    let mut shapes = String::new();
    if let Some(page) = page {
        part.name_shapes(&page.drawing);
        part.write_background(&mut xml, page);
        for shape in &page.drawing.shapes {
            let holder = |tag: &str, levels: Levels| Some(Holder { tag: format!("<p:ph {tag}/>"), levels, inherits: false });
            let holder = match shape.placeholder().map(|p| p.0) {
                Some(place::MASTER_TITLE) => holder("type=\"title\"", styles[role::TITLE as usize].clone()),
                Some(place::MASTER_BODY) => holder("type=\"body\" idx=\"1\"", styles[role::BODY as usize].clone()),
                Some(id @ (place::DATE | place::NUMBER | place::FOOTER)) => {
                    let (_, tag, index) = FOOTERS.into_iter().find(|f| f.0 == id).unwrap_or(FOOTERS[0]);
                    part.lead = Some(footer_levels(deck, look.main, id));
                    holder(&format!("{tag} idx=\"{}\"", index - 8), styles[role::OTHER as usize].clone())
                }
                _ => None,
            };
            part.write_shape(&mut shapes, shape, holder.as_ref());
            part.lead = None;
        }
    } else {
        xml.push_str("<p:bg><p:bgPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>");
    }
    let _ = write!(
        xml,
        "{}{shapes}</p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" \
         accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
         <p:sldLayoutIdLst>{list}</p:sldLayoutIdLst><p:txStyles>",
        tree()
    );
    for (tag, role) in [("titleStyle", role::TITLE), ("bodyStyle", role::BODY), ("otherStyle", role::OTHER)] {
        let _ = write!(xml, "<p:{tag}>");
        part.write_levels(&mut xml, &styles[role as usize], &Levels::default(), if role == role::TITLE { 1 } else { 9 });
        let _ = write!(xml, "</p:{tag}>");
    }
    xml.push_str("</p:txStyles></p:sldMaster>");
    let relations = std::mem::take(&mut part.relations);
    package.part(&format!("ppt/slideMasters/slideMaster{number}.xml"), "officedocument.presentationml.slideMaster", &xml, &relations)?;
    let name = page.and_then(|p| p.name.as_deref()).unwrap_or("Office Theme");
    let font = |role: u16| deck.fonts.name(styles[role as usize][0].1.font).unwrap_or("Arial");
    let theme = theme_xml(name, &look.scheme, font(role::TITLE), font(role::BODY));
    package.part(&format!("ppt/theme/theme{number}.xml"), "officedocument.theme", &theme, &Relations::default())?;

    for (i, layout) in look.layouts.iter().enumerate() {
        let mut part = Part::new(deck, package, store, names, now, layout.title.or(look.main), look.scheme, "../slides/");
        part.relations.to("slideMaster", &format!("../slideMasters/slideMaster{number}.xml"));
        let xml = layout_xml(deck, &mut part, look, layout);
        let relations = std::mem::take(&mut part.relations);
        package.part(
            &format!("ppt/slideLayouts/slideLayout{}.xml", layouts + i + 1),
            "officedocument.presentationml.slideLayout",
            &xml,
            &relations,
        )?;
    }
    Ok(())
}

fn layout_xml<'a>(deck: &Deck<'a>, part: &mut Part<'_, '_, 'a>, look: &Look, layout: &Layout) -> String {
    let (kind, name) = match layout.kind {
        0 | 2 => ("title", "Title Slide"),
        1 => ("obj", "Title and Content"),
        7 => ("titleOnly", "Title Only"),
        8 => ("twoObj", "Two Content"),
        9 => ("objOverTx", "Title and Two Rows"),
        0xA => ("objAndTwoObj", "Title, Content and Two Contents"),
        0xB => ("twoObjAndObj", "Title, Two Contents and Content"),
        0xD => ("twoObjOverTx", "Title and Two Contents over Text"),
        0xE => ("fourObj", "Title and Four Contents"),
        0xF => ("objOnly", "Content"),
        0x11 => ("vertTitleAndTx", "Vertical Title and Text"),
        0x12 => ("cust", "Vertical Title and Two Contents"),
        _ if layout.slots.is_empty() => ("blank", "Blank"),
        _ => ("cust", "Custom Layout"),
    };
    let title = layout.title.map(|m| &deck.masters[m].page);
    let mut xml = format!("<p:sldLayout {NAMESPACES} type=\"{kind}\" preserve=\"1\"");
    if title.is_some_and(|t| !t.follows_shapes) {
        xml.push_str(" showMasterSp=\"0\"");
    }
    let _ = write!(xml, "><p:cSld name=\"{name}\">");
    let styles = deck.styles(look.main);
    let mut shapes = String::new();
    let mut done = Vec::new();
    if let Some(title) = title {
        if !title.follows_background {
            part.write_background(&mut xml, title);
        }
        part.name_shapes(&title.drawing);
        for shape in &title.drawing.shapes {
            let slot = |wanted: fn(u8) -> bool| layout.slots.iter().find(|s| wanted(s.id)).copied();
            let id = shape.placeholder().map(|p| p.0);
            let slot = match id {
                Some(place::MASTER_CENTER_TITLE | place::MASTER_TITLE) => slot(is_title),
                Some(place::MASTER_SUBTITLE | place::MASTER_BODY) => slot(|id| matches!(id, place::SUBTITLE | place::BODY)),
                _ => None,
            };
            let holder = match (slot, id) {
                (Some(slot), _) => {
                    done.push(slot);
                    let base = if is_title(slot.id) { role::TITLE } else { role::BODY };
                    part.lead = Some(styles[role_of(layout, slot.id) as usize].clone());
                    Some(Holder { tag: slot_tag(layout, slot), levels: styles[base as usize].clone(), inherits: false })
                }
                (None, Some(id @ (place::DATE | place::NUMBER | place::FOOTER))) => {
                    let (_, tag, index) = FOOTERS.into_iter().find(|f| f.0 == id).unwrap_or(FOOTERS[0]);
                    part.lead = Some(footer_levels(deck, layout.title, id));
                    Some(Holder {
                        tag: format!("<p:ph {tag} idx=\"{index}\"/>"),
                        levels: footer_levels(deck, look.main, id),
                        inherits: false,
                    })
                }
                // A place this layout hasn't got.
                (None, Some(_)) => continue,
                _ => None,
            };
            part.write_shape(&mut shapes, shape, holder.as_ref());
            part.lead = None;
        }
    }
    for (at, slot) in layout.slots.iter().enumerate().filter(|(_, s)| !done.contains(s)) {
        let base = &styles[if is_title(slot.id) { role::TITLE } else { role::BODY } as usize];
        let own = &styles[role_of(layout, slot.id) as usize];
        // The master's title and body place their own, unless this one is somewhere else.
        let placed = look.main.is_some() && (slot.id == place::TITLE || layout.kind == 1 && !is_title(slot.id));
        let r = slot_box(deck, look, layout, at);
        let xfrm = if placed { String::new() } else { paint::placed("a:xfrm", r, None) };
        let id = part.next_id();
        let (name, prompt) = if is_title(slot.id) {
            ("Title", "Click to edit Master title style")
        } else {
            ("Content Placeholder", "Click to edit Master text styles")
        };
        let vertical =
            if matches!(slot.id, place::VERTICAL_TITLE | place::VERTICAL_BODY | place::VERTICAL_OBJECT) { " vert=\"eaVert\"" } else { "" };
        let _ = write!(
            shapes,
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name} {}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr>{}</p:nvPr></p:nvSpPr>\
             <p:spPr>{xfrm}</p:spPr><p:txBody><a:bodyPr{vertical}/><a:lstStyle>",
            id - 1,
            slot_tag(layout, *slot)
        );
        part.write_levels(&mut shapes, own, base, 9);
        let _ = write!(shapes, "</a:lstStyle><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>{prompt}</a:t></a:r></a:p></p:txBody></p:sp>");
    }
    // The footers of a slide are placed by its layout's, and those by the master's.
    for (id, tag, index) in FOOTERS {
        let on_title = title.is_some_and(|t| t.placeholder(id).is_some());
        if on_title || footer_shape(deck, look.main, id).is_none() {
            continue;
        }
        let n = part.next_id();
        let field = if id == place::NUMBER {
            "<a:fld id=\"{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}\" type=\"slidenum\"><a:rPr lang=\"en-US\"/><a:t>‹#›</a:t></a:fld>"
        } else {
            ""
        };
        let _ = write!(
            shapes,
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{n}\" name=\"Footer {}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph {tag} idx=\"{index}\"/></p:nvPr></p:nvSpPr>\
             <p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p>{field}<a:endParaRPr lang=\"en-US\"/></a:p></p:txBody></p:sp>",
            n - 1
        );
    }
    let _ = write!(xml, "{}{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>", tree());
    xml
}

/// A theme with a deck's colors. The old format has eight, and the ones it lacks are made from them.
fn theme_xml(name: &str, scheme: &Scheme, title: &str, body: &str) -> String {
    let hex = |[r, g, b]: [u8; 3]| format!("{r:02X}{g:02X}{b:02X}");
    let lighter = |c: [u8; 3], by: f64| super::color::Color::Rgb(c).mix(super::color::Color::Rgb([255; 3]), by, scheme).rgb(scheme);
    let darker = |c: [u8; 3], by: f64| super::color::Color::Rgb(c).mix(super::color::Color::Rgb([0; 3]), by, scheme).rgb(scheme);
    let colors = [
        ("dk1", scheme[1]),
        ("lt1", scheme[0]),
        ("dk2", scheme[3]),
        ("lt2", scheme[2]),
        ("accent1", scheme[4]),
        ("accent2", scheme[5]),
        ("accent3", scheme[6]),
        ("accent4", scheme[7]),
        ("accent5", lighter(scheme[4], 0.4)),
        ("accent6", darker(scheme[5], 0.25)),
        ("hlink", scheme[6]),
        ("folHlink", scheme[7]),
    ];
    let colors: String = colors.iter().map(|(n, c)| format!("<a:{n}><a:srgbClr val=\"{}\"/></a:{n}>", hex(*c))).collect();
    let fonts: String = [("majorFont", title), ("minorFont", body)]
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

/// Adds the texts no shape on the slide shows. PowerPoint doesn't show them either, but they're in
/// the deck's outline, and a damaged file can have lost only the shape.
fn write_lost_texts(deck: &Deck, part: &mut Part, out: &mut String, look: &Look, layout: &Layout, filled: &[u32]) {
    let mut filled = filled.to_vec();
    for (i, text) in std::mem::take(&mut part.texts).into_iter().enumerate() {
        let Some(text) = text.filter(|t| !t.is_blank()) else { continue };
        let title = matches!(text.role, role::TITLE | role::CENTER_TITLE);
        let free = |s: &&Slot| !filled.contains(&s.index) && is_title(s.id) == title;
        let slot = layout.slots.iter().filter(free).find(|s| s.index as usize == i).or_else(|| layout.slots.iter().find(free)).copied();
        filled.extend(slot.map(|s| s.index));
        let holder = slot.map(|s| slot_holder(deck, look, layout, s));
        let (w, h) = deck.size;
        part.write_text_shape(out, &text, holder.as_ref(), Rect { left: w / 20, top: h / 4, right: w - w / 20, bottom: h - h / 10 });
    }
}

fn notes_xml<'a>(deck: &Deck<'a>, part: &mut Part<'_, '_, 'a>, page: &Page<'a>) -> String {
    part.name_shapes(&page.drawing);
    let mut shapes = String::new();
    for shape in &page.drawing.shapes {
        let holder = match shape.placeholder().map(|p| p.0) {
            Some(place::NOTES_IMAGE | place::MASTER_NOTES_IMAGE) => {
                let (id, xfrm) = (part.next_id(), shape.anchor.map(|a| paint::placed("a:xfrm", a, None)).unwrap_or_default());
                let _ = write!(
                    shapes,
                    "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Slide Image\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr>\
                     <p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr><p:spPr>{xfrm}</p:spPr></p:sp>"
                );
                continue;
            }
            Some(place::NOTES_BODY | place::MASTER_NOTES_BODY) => Some(Holder {
                tag: "<p:ph type=\"body\" idx=\"1\"/>".into(),
                levels: deck.styles(notes_master(deck))[role::NOTES as usize].clone(),
                inherits: true,
            }),
            _ => None,
        };
        part.write_shape(&mut shapes, shape, holder.as_ref());
    }
    format!(
        "<p:notes {NAMESPACES}><p:cSld>{}{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>",
        tree()
    )
}

/// The master whose notes style the notes pages start from.
fn notes_master(deck: &Deck) -> Option<usize> {
    deck.masters.iter().position(|m| m.main.is_none())
}

/// Everyone with a comment in the deck: their name, their initials and how many they have.
#[derive(Default)]
struct Authors {
    list: Vec<(String, String, usize)>,
    places: HashMap<String, usize>,
}

fn comments_xml(comments: &[Comment], authors: &mut Authors) -> String {
    let mut xml = format!("<p:cmLst {NAMESPACES}>");
    for c in comments {
        let author = *authors.places.entry(c.author.clone()).or_insert_with(|| {
            authors.list.push((c.author.clone(), c.initials.clone(), 0));
            authors.list.len() - 1
        });
        authors.list[author].2 += 1;
        let [year, month, _, day, hour, minute, second] = c.time;
        // Places are in the old units, eight to a point.
        let _ = write!(
            xml,
            "<p:cm authorId=\"{author}\" dt=\"{year:04}-{:02}-{:02}T{:02}:{:02}:{:02}.000\" idx=\"{}\"><p:pos x=\"{}\" y=\"{}\"/><p:text>{}</p:text></p:cm>",
            month.clamp(1, 12),
            day.clamp(1, 31),
            hour.min(23),
            minute.min(59),
            second.min(59),
            authors.list[author].2,
            c.at.0.min(1 << 20),
            c.at.1.min(1 << 20),
            escape(&c.text)
        );
    }
    xml.push_str("</p:cmLst>");
    xml
}

fn write_presentation(
    deck: &Deck,
    package: &mut Package,
    looks: &[Look],
    layouts: usize,
    notes: bool,
    authors: &[(String, String, usize)],
) -> Result<()> {
    let mut relations = Relations::default();
    let mut xml = format!("<p:presentation {NAMESPACES}");
    if deck.first_number != 1 {
        let _ = write!(xml, " firstSlideNum=\"{}\"", deck.first_number);
    }
    if deck.right_to_left {
        xml.push_str(" rtl=\"1\"");
    }
    xml.push_str(" saveSubsetFonts=\"1\"><p:sldMasterIdLst>");
    let mut before = 0;
    for (i, look) in looks.iter().enumerate() {
        let id = relations.to("slideMaster", &format!("slideMasters/slideMaster{}.xml", i + 1));
        let _ = write!(xml, "<p:sldMasterId id=\"{}\" r:id=\"{id}\"/>", 0x8000_0000u32 as usize + i + before);
        before += look.layouts.len();
    }
    debug_assert_eq!(before, layouts);
    xml.push_str("</p:sldMasterIdLst>");
    if notes {
        let id = relations.to("notesMaster", "notesMasters/notesMaster1.xml");
        let _ = write!(xml, "<p:notesMasterIdLst><p:notesMasterId r:id=\"{id}\"/></p:notesMasterIdLst>");
        write_notes_master(deck, package, &looks[0], looks.len() + 1)?;
    }
    xml.push_str("<p:sldIdLst>");
    for i in 1..=deck.slides.len() {
        let id = relations.to("slide", &format!("slides/slide{i}.xml"));
        let _ = write!(xml, "<p:sldId id=\"{}\" r:id=\"{id}\"/>", 255 + i);
    }
    let _ = write!(
        xml,
        "</p:sldIdLst><p:sldSz cx=\"{}\" cy=\"{}\"/><p:notesSz cx=\"{}\" cy=\"{}\"/><p:defaultTextStyle>",
        emu(deck.size.0),
        emu(deck.size.1),
        emu(deck.notes_size.0),
        emu(deck.notes_size.1)
    );
    write_levels(&mut xml, &deck.fonts, &deck.plain[role::OTHER as usize], &Levels::default(), 9, &mut |_| None);
    xml.push_str("</p:defaultTextStyle></p:presentation>");
    if !authors.is_empty() {
        relations.to("commentAuthors", "commentAuthors.xml");
        let mut list = format!("<p:cmAuthorLst {NAMESPACES}>");
        for (i, (name, initials, last)) in authors.iter().enumerate() {
            let _ = write!(
                list,
                "<p:cmAuthor id=\"{i}\" name=\"{}\" initials=\"{}\" lastIdx=\"{last}\" clrIdx=\"{i}\"/>",
                escape(name),
                escape(initials)
            );
        }
        list.push_str("</p:cmAuthorLst>");
        package.part("ppt/commentAuthors.xml", "officedocument.presentationml.commentAuthors", &list, &Relations::default())?;
    }
    relations.to("theme", "theme/theme1.xml");
    package.part("ppt/presentation.xml", "officedocument.presentationml.presentation.main", &xml, &relations)
}

fn write_notes_master(deck: &Deck, package: &mut Package, look: &Look, theme: usize) -> Result<()> {
    let (w, h) = deck.notes_size;
    let image = Rect { left: w / 6, top: h / 13, right: w - w / 6, bottom: h * 6 / 13 };
    let body = Rect { left: w / 7, top: h / 2, right: w - w / 7, bottom: h - h / 14 };
    let mut xml = format!(
        "<p:notesMaster {NAMESPACES}><p:cSld><p:bg><p:bgPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>{}\
         <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"sldImg\" idx=\"2\"/></p:nvPr></p:nvSpPr>\
         <p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"000000\"/></a:solidFill></a:ln></p:spPr></p:sp>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"body\" sz=\"quarter\" idx=\"1\"/></p:nvPr></p:nvSpPr>\
         <p:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit Master text styles</a:t></a:r></a:p></p:txBody></p:sp>\
         </p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" \
         accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:notesStyle>",
        tree(),
        paint::placed("a:xfrm", image, None),
        paint::placed("a:xfrm", body, None)
    );
    let styles = &deck.styles(notes_master(deck))[role::NOTES as usize];
    write_levels(&mut xml, &deck.fonts, styles, &Levels::default(), 9, &mut |_| None);
    xml.push_str("</p:notesStyle></p:notesMaster>");
    let mut relations = Relations::default();
    relations.to("theme", &format!("../theme/theme{theme}.xml"));
    package.part("ppt/notesMasters/notesMaster1.xml", "officedocument.presentationml.notesMaster", &xml, &relations)?;
    let font = deck.fonts.name(styles[0].1.font).unwrap_or("Arial");
    package.part(
        &format!("ppt/theme/theme{theme}.xml"),
        "officedocument.theme",
        &theme_xml("Notes", &look.scheme, font, font),
        &Relations::default(),
    )
}

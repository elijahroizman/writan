use super::controls;
use super::props::{patch_para_props, patch_run_props, read_run_props, read_shading, val, write_shading, PPR};
use super::read::run_matches_origin;
use super::slots;
use crate::drawing::{alt, AltText, Theme};
use crate::formats::common::{main_type, names_parts, origin_as, put_if_changed, Out, PartCtx};
use crate::formats::dml::show_picture;
use crate::model::{Block, Body, BreakKind, Change, Document, Image, Inline, Kind, Link, Paragraph, Run, Table, Tracked};
use crate::opc::content_types::types;
use crate::opc::{rels::kind, Package};
use crate::units::Emu;
use crate::xml::{ns, Element, Node, XmlDoc};
use crate::{Error, Result};

const PICTURE_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";

/// What writing one part needs.
struct Ctx<'a, 'b> {
    out: &'a mut Out<'b>,
    rels: PartCtx,
    theme: Theme,
    /// The next `wp:docPr` id for a new picture; they must be unique in the document.
    next_pic: u32,
    used_pics: Option<std::collections::HashSet<u32>>,
}

pub fn write(doc: &Document) -> Result<Package> {
    let Body::Flow { blocks } = &doc.body else {
        return Err(Error::Invalid("only a flowing document can be saved as .docx".into()));
    };
    let same = doc.kind == Kind::Word && doc.package.is_some();
    let theme = doc.theme.clone().unwrap_or_else(Theme::office);
    let pkg = if same { doc.package.clone().unwrap() } else { scaffold(&theme)? };
    let mut out = Out::new(doc, pkg, same, "word/media");
    let main = out.pkg.main_part()?;
    // Another package's document can't bring its headers and footers (the parts its r:ids
    // name) along; anything else about it can come, such as a page setup made in code.
    let root = origin_as(&doc.origin, ns::W, "document").filter(|o| same || !names_parts(o));
    let mut root = match root {
        Some(root) => root,
        None => {
            // The scaffold's document, or the source without its blocks.
            let mut r = out.pkg.xml(&main)?.root;
            if let Some(body) = r.child_mut(ns::W, "body") {
                body.children.retain(|n| matches!(n, Node::Element(e) if e.is(ns::W, "sectPr")));
            }
            r
        }
    };
    let mut ctx = Ctx { rels: PartCtx::load(&out.pkg, &main)?, out: &mut out, theme, next_pic: 1, used_pics: None };

    let mut els = Vec::new();
    write_list(blocks, &mut ctx, &mut els)?;
    let body = root.child_or_insert(ns::W, "body");
    let at = body.children.iter().position(|n| matches!(n, Node::Element(e) if e.is(ns::W, "sectPr"))).unwrap_or(body.children.len());
    body.children.splice(at..at, els.into_iter().map(Node::Element));
    declare_para_ids(&mut root);

    let Ctx { rels, out, .. } = ctx;
    rels.finish(&mut out.pkg);
    let main_type = main_type(&out.pkg, &main, types::DOCX_MAIN);
    put_if_changed(&mut out.pkg, &main, XmlDoc::new(root), &main_type)?;
    doc.properties.write(&mut out.pkg)?;
    Ok(std::mem::take(&mut out.pkg))
}

/// Declares paragraph ids (`w14:paraId`) once, on a part's root, as Word does, and marks them
/// ignorable for readers that don't know them, if a paragraph in the part has one.
pub fn declare_para_ids(root: &mut Element) {
    if root.elements().any(|el| uses_w14(el) || el.elements().any(uses_w14)) {
        declare_ignorable(root, "w14", ns::W14);
    }
}

/// Whether a paragraph in `el` (a paragraph or a table) has a `w14:` attribute.
fn uses_w14(el: &Element) -> bool {
    if let Some(content) = el.child(ns::W, "sdtContent") {
        return el.child(ns::W, "sdtPr").is_some_and(|pr| pr.elements().any(|e| e.in_ns(ns::W14))) || content.elements().any(uses_w14);
    }
    if el.is(ns::W, "p") {
        let own = el.attrs.iter().any(|a| !a.is_ns_decl() && a.ns.as_deref().is_some_and(|n| n == ns::W14));
        return own || el.children_named(ns::W, "sdt").any(uses_w14);
    }
    if el.is(ns::W, "tc") {
        return el.elements().any(uses_w14);
    }
    el.is(ns::W, "tbl") && slots::find(el, "tr").into_iter().flat_map(Element::elements).any(uses_w14)
}

/// Declares `prefix` for `uri` on a part's root if nothing there does, and lists it in
/// `mc:Ignorable`.
fn declare_ignorable(root: &mut Element, prefix: &str, uri: &str) {
    let declared = root.attrs.iter().any(|a| a.is_ns_decl() && a.value == uri);
    if !declared {
        // A prefix the file already uses for something else keeps its meaning: this one gets
        // another, which every element then uses.
        let taken = |p: &str| root.attrs.iter().any(|a| a.is_ns_decl() && a.prefix.is_some() && &*a.local == p);
        let free = (0..).map(|n| if n == 0 { prefix.to_string() } else { format!("{prefix}x{n}") }).find(|p| !taken(p)).unwrap();
        root.declare(Some(&free), uri);
    }
    let Some(p) = root.attrs.iter().find(|a| a.is_ns_decl() && a.value == uri && a.prefix.is_some()).map(|a| a.local.to_string()) else {
        return;
    };
    if !root.attrs.iter().any(|a| a.is_ns_decl() && a.value == ns::MC) {
        root.declare(Some("mc"), ns::MC);
    }
    let now = root.attr_ns(ns::MC, "Ignorable").unwrap_or("").to_string();
    if !now.split_whitespace().any(|x| x == p) {
        let list = if now.trim().is_empty() { p } else { format!("{} {p}", now.trim()) };
        root.set_attr(ns::MC, "Ignorable", list);
    }
}

/// `blocks` as Word markup for another part of the package than the document (a header, a
/// footnote, a comment), with their pictures and links related from that part. For the Word
/// layer, which puts the elements in the part itself.
pub fn write_blocks(doc: &Document, pkg: &mut Package, part: &str, blocks: &[Block]) -> Result<Vec<Element>> {
    let same = doc.kind == Kind::Word && doc.package.is_some();
    let mut out = Out::new(doc, std::mem::take(pkg), same, "word/media");
    let theme = doc.theme.clone().unwrap_or_else(Theme::office);
    let mut ctx = Ctx { rels: PartCtx::load(&out.pkg, part)?, out: &mut out, theme, next_pic: 1, used_pics: None };
    let mut els = Vec::new();
    write_list(blocks, &mut ctx, &mut els)?;
    let Ctx { rels, out, .. } = ctx;
    rels.finish(&mut out.pkg);
    *pkg = std::mem::take(&mut out.pkg);
    Ok(els)
}

fn collect_doc_pr(el: &Element, used: &mut std::collections::HashSet<u32>) {
    if el.is(ns::WP, "docPr") {
        if let Some(id) = el.attr("id").and_then(|i| i.parse().ok()) {
            used.insert(id);
        }
    }
    for child in el.elements() {
        collect_doc_pr(child, used);
    }
}

impl Ctx<'_, '_> {
    /// Scan only when a picture needs a new id. Saving existing pictures needs no allocation.
    fn picture_id(&mut self) -> Result<u32> {
        if self.used_pics.is_none() {
            let mut used = std::collections::HashSet::new();
            for part in self.out.pkg.part_names().filter(|p| p.starts_with("word/") && p.ends_with(".xml")) {
                if let Ok(xml) = self.out.pkg.xml(part) {
                    collect_doc_pr(&xml.root, &mut used);
                }
            }
            self.used_pics = Some(used);
        }
        let used = self.used_pics.as_mut().unwrap();
        while used.contains(&self.next_pic) {
            self.next_pic = self.next_pic.checked_add(1).ok_or_else(|| Error::Invalid("no picture ids remain".into()))?;
        }
        let id = self.next_pic;
        used.insert(id);
        Ok(id)
    }
}

/// Raw markup from PowerPoint or Excel means nothing in Word.
fn foreign(xml: &Element) -> bool {
    xml.in_ns(ns::A) || xml.in_ns(ns::P) || xml.in_ns(ns::X)
}

/// Writes blocks one after another, with the controls they're in around them.
fn write_list(blocks: &[Block], ctx: &mut Ctx, out: &mut Vec<Element>) -> Result<()> {
    fn close(open: &mut Vec<(&Element, Vec<Element>)>, to: usize, out: &mut Vec<Element>) {
        while open.len() > to {
            let (shell, content) = open.pop().unwrap();
            let done = controls::close(shell, content, false);
            open.last_mut().map_or(&mut *out, |o| &mut o.1).extend(done);
        }
    }
    let mut open: Vec<(&Element, Vec<Element>)> = Vec::new();
    for b in blocks {
        let held: Vec<&Element> = controls::held(b).collect();
        let same = open.iter().zip(&held).take_while(|((o, _), h)| controls::key(o) == controls::key(h)).count();
        close(&mut open, same, out);
        open.extend(held[same..].iter().map(|h| (*h, Vec::new())));
        write_block(b, ctx, open.last_mut().map_or(&mut *out, |o| &mut o.1))?;
    }
    close(&mut open, 0, out);
    Ok(())
}

/// Whether the last thing in some markup is a paragraph, in a control or not.
fn ends_in_paragraph(e: &Element) -> bool {
    e.is(ns::W, "p") || e.child(ns::W, "sdtContent").and_then(|c| c.elements().last()).is_some_and(ends_in_paragraph)
}

fn write_block(b: &Block, ctx: &mut Ctx, out: &mut Vec<Element>) -> Result<()> {
    match b {
        Block::Paragraph(p) => out.push(write_paragraph(p, ctx)?),
        Block::Table(t) => out.push(write_table(t, ctx)?),
        Block::Raw { xml, .. } if !foreign(xml) => {
            let mut xml = xml.clone();
            controls::bare(&mut xml);
            out.push(xml);
        }
        Block::Raw { .. } => {}
    }
    Ok(())
}

fn write_paragraph(p: &Paragraph, ctx: &mut Ctx) -> Result<Element> {
    let mut el = origin_as(&p.origin, ns::W, "p").unwrap_or_else(|| Element::new(ns::W, "p"));
    let had = el.child(ns::W, "pPr").cloned();
    el.children.clear();
    let mut ppr = had.clone().unwrap_or_else(|| Element::new(ns::W, "pPr"));
    patch_para_props(&p.props, &mut ppr);
    let mark_now = ppr.child(ns::W, "rPr").map(read_run_props);
    if mark_now.as_ref() != p.mark.as_deref() {
        match &p.mark {
            Some(m) => {
                let mut rpr = ppr.child(ns::W, "rPr").cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
                patch_run_props(m, &mut rpr, &ctx.theme);
                ppr.place(rpr, PPR);
            }
            None => ppr.clear(ns::W, &["rPr"]),
        }
    }
    if had.is_some() || ppr.elements().next().is_some() || !ppr.attrs.is_empty() {
        el.push(ppr);
    }

    // Runs that share a link go in one w:hyperlink.
    let mut link: Option<(Box<Link>, Element)> = None;
    let mut link_origin: Option<&Element> = None;
    let doc = ctx.out.doc;
    // The controls open, each with what the paragraph had before it. `el` is what's in the innermost.
    let mut open: Vec<(&Element, Element)> = Vec::new();
    fn close_control(open: &mut Vec<(&Element, Element)>, el: &mut Element) {
        let Some((shell, before)) = open.pop() else { return };
        let content = std::mem::replace(el, before);
        let content = content.children.into_iter().filter_map(|n| if let Node::Element(e) = n { Some(e) } else { None }).collect();
        el.children.extend(controls::close(shell, content, true).into_iter().map(Node::Element));
    }
    for inline in &p.content {
        let run_link = match inline {
            Inline::Text(r) => r.link.clone(),
            _ => None,
        };
        let wrapper = match inline {
            Inline::Text(r) => super::read::hyperlink_origin(doc, r),
            _ => None,
        };
        if link.as_ref().map(|(l, _)| l) != run_link.as_ref() || wrapper.map(std::ptr::from_ref) != link_origin.map(std::ptr::from_ref) {
            if let Some((_, h)) = link.take() {
                el.push(h);
            }
            link_origin = wrapper;
            if let Some(l) = run_link {
                let h = hyperlink(&l, wrapper, &mut ctx.rels);
                link = Some((l, h));
            }
        }
        if let Some(shell) = controls::starts(inline) {
            open.push((shell, std::mem::replace(&mut el, Element::new(ns::W, "sdtContent"))));
            continue;
        }
        if let Some(key) = controls::ends(inline) {
            // (An end whose start is in no control here says nothing.)
            if let Some(at) = open.iter().rposition(|(s, _)| controls::key(s) == Some(key)) {
                (at..open.len()).for_each(|_| close_control(&mut open, &mut el));
            }
            continue;
        }
        let target = match &mut link {
            Some((_, h)) => h,
            None => &mut el,
        };
        match inline {
            Inline::Text(run) if !run.tracked.is_empty() => {
                let mut scratch = Element::new(ns::W, "r");
                write_run(run, ctx, &mut scratch);
                for r in scratch.elements().cloned().collect::<Vec<_>>() {
                    push_tracked(target, r, &run.tracked);
                }
            }
            Inline::Text(run) => write_run(run, ctx, target),
            Inline::Break { kind, origin } => {
                target.push(object_run(origin.get(), |r| Ok(write_break(*kind, r)))?);
            }
            Inline::Image(image) => {
                target.push(object_run(image.origin.get(), |r| write_image(image, r, ctx))?);
            }
            Inline::Raw { xml } if !foreign(xml) => {
                target.push(xml.clone());
            }
            Inline::Raw { .. } => {}
        }
    }
    if let Some((_, h)) = link {
        el.push(h);
    }
    while !open.is_empty() {
        close_control(&mut open, &mut el);
    }
    Ok(el)
}

/// A run in its tracked change's `w:ins` or `w:del` (a deletion inside an insertion when it has
/// both), joining the one the run before it is in when it's the same change.
fn push_tracked(parent: &mut Element, mut r: Element, tracked: &Tracked) {
    if tracked.deleted.is_some() {
        for c in r.elements_mut() {
            if c.is(ns::W, "t") {
                c.local = "delText".into();
            } else if c.is(ns::W, "instrText") {
                c.local = "delInstrText".into();
            }
        }
    }
    let levels: Vec<(&str, &Change)> = [("ins", tracked.inserted.as_deref()), ("del", tracked.deleted.as_deref())]
        .into_iter()
        .filter_map(|(n, c)| Some((n, c?)))
        .collect();
    push_into(parent, r, &levels);
}

fn push_into(parent: &mut Element, r: Element, levels: &[(&str, &Change)]) {
    let Some(((local, change), rest)) = levels.split_first() else {
        parent.push(r);
        return;
    };
    let same = |e: &Element| {
        e.is(ns::W, local)
            && e.attr_ns(ns::W, "id") == Some(change.id.as_str())
            && e.attr_ns(ns::W, "author") == Some(change.author.as_str())
            && e.attr_ns(ns::W, "date") == change.date.as_deref()
    };
    if let Some(Node::Element(last)) = parent.children.last_mut() {
        if same(last) {
            push_into(last, r, rest);
            return;
        }
    }
    let mut wrapper = Element::new(ns::W, local).with_attr(ns::W, "id", &change.id).with_attr(ns::W, "author", &change.author);
    if let Some(date) = &change.date {
        wrapper.set_attr(ns::W, "date", date);
    }
    push_into(&mut wrapper, r, rest);
    parent.push(wrapper);
}

fn hyperlink(l: &Link, origin: Option<&Element>, rels: &mut PartCtx) -> Element {
    let mut h = origin.cloned().unwrap_or_else(|| Element::new(ns::W, "hyperlink"));
    h.children.clear();
    let current_url = h.attr_ns(ns::R, "id").and_then(|id| rels.url(id));
    if current_url != l.url.as_deref() {
        h.remove_attr(ns::R, "id");
        if let Some(url) = &l.url {
            h.set_attr(ns::R, "id", rels.link(url));
        }
    }
    for (name, value) in [("anchor", &l.anchor), ("tooltip", &l.tooltip)] {
        if h.attr_ns(ns::W, name) != value.as_deref() {
            h.remove_attr(ns::W, name);
            if let Some(value) = value {
                h.set_attr(ns::W, name, value);
            }
        }
    }
    if origin.is_none() {
        h.set_attr(ns::W, "history", "1");
    }
    h
}

/// A page or column break's run. An untouched run of just the break goes back as it was;
/// a break split out of a longer run keeps that run's attributes and formatting.
fn write_break(kind: BreakKind, origin: Option<&Element>) -> Element {
    let t = if kind == BreakKind::Page { "page" } else { "column" };
    let br = Element::new(ns::W, "br").with_attr(ns::W, "type", t);
    let Some(o) = origin else { return Element::new(ns::W, "r").with_child(br) };
    let mut content = o.elements().filter(|e| !e.is(ns::W, "rPr") && !e.is(ns::W, "lastRenderedPageBreak"));
    let only_break = content.next().is_some_and(|e| e.is(ns::W, "br") && e.attr_ns(ns::W, "type") == Some(t)) && content.next().is_none();
    if only_break {
        return o.clone();
    }
    let mut r = Element::new(o.ns.as_deref().unwrap_or(ns::W), "r");
    r.attrs = o.attrs.clone();
    if let Some(rpr) = o.child(ns::W, "rPr") {
        r.push(rpr.clone());
    }
    r.with_child(br)
}

fn write_run(run: &Run, ctx: &mut Ctx, parent: &mut Element) {
    let origin = run.origin.get().filter(|o| o.is(ns::W, "r"));
    // A run nobody touched goes back exactly as it was.
    if let Some(o) = origin {
        if run_matches_origin(o, run) {
            parent.push(o.clone());
            return;
        }
    }
    let mut r = Element::new(origin.and_then(|o| o.ns.as_deref()).unwrap_or(ns::W), "r");
    if let Some(o) = origin {
        r.attrs = o.attrs.clone();
    }
    let had = origin.and_then(|o| o.child(ns::W, "rPr")).cloned();
    let mut rpr = had.clone().unwrap_or_else(|| Element::new(ns::W, "rPr"));
    patch_run_props(&run.props, &mut rpr, &ctx.theme);
    if had.is_some() || rpr.elements().next().is_some() {
        r.push(rpr);
    }
    let mut text = String::new();
    let flush = |text: &mut String, r: &mut Element| {
        if text.is_empty() {
            return;
        }
        let mut t = Element::new(ns::W, "t");
        if text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace) || text.contains("  ") {
            t.set_attr(ns::XML, "space", "preserve");
        }
        r.push(t.with_text(std::mem::take(text)));
    };
    for c in run.text.chars() {
        let special = match c {
            '\t' => "tab",
            '\n' => "br",
            '\u{2011}' => "noBreakHyphen",
            '\u{AD}' => "softHyphen",
            c => {
                text.push(c);
                continue;
            }
        };
        flush(&mut text, &mut r);
        r.push(Element::new(ns::W, special));
    }
    flush(&mut text, &mut r);
    parent.push(r);
}

/// The run of a picture or break in a tracked change's markup, or `el` when it's in none. `None` when a change has
/// anything else in it.
pub fn object_in(el: &Element) -> Option<&Element> {
    let mut at = el;
    while at.in_ns(ns::W) && matches!(at.local.strip_prefix(super::SET_ASIDE).unwrap_or(&at.local), "ins" | "del") {
        let mut inside = at.elements();
        at = inside.next()?;
        if inside.next().is_some() {
            return None;
        }
    }
    at.is(ns::W, "r").then_some(at)
}

/// [`object_in`] to change, or `el` when there's no run in it.
pub fn object_in_mut(el: &mut Element) -> &mut Element {
    let inside = el.in_ns(ns::W) && matches!(&*el.local, "ins" | "del") && el.elements().next().is_some();
    if inside {
        return object_in_mut(el.elements_mut().next().unwrap());
    }
    el
}

/// A picture or break that was inserted or deleted keeps the changes around its run. Write the
/// current object even when it has never had a run or a media relationship.
fn object_run(origin: Option<&Element>, write: impl FnOnce(Option<&Element>) -> Result<Element>) -> Result<Element> {
    let Some(change) = origin.filter(|o| o.is(ns::W, "ins") || o.is(ns::W, "del")) else {
        return write(origin.filter(|o| o.is(ns::W, "r")));
    };
    let mut wrapper = change.clone();
    wrapper.children.clear();
    // Deleted by someone after someone else put it in: a change in a change.
    if let Some(del) = change.child(ns::W, "del").filter(|_| change.local == "ins") {
        let mut inner = del.clone();
        inner.children.clear();
        return Ok(wrapper.with_child(inner.with_child(write(del.child(ns::W, "r"))?)));
    }
    Ok(wrapper.with_child(write(change.child(ns::W, "r"))?))
}

fn write_image(image: &Image, origin: Option<&Element>, ctx: &mut Ctx) -> Result<Element> {
    let rid = ctx.rels.image(ctx.out, &image.media)?;
    let size = |el: &mut Element| {
        el.set_attr("", "cx", image.width.0.to_string());
        el.set_attr("", "cy", image.height.0.to_string());
    };
    if let Some(mut r) = origin.cloned() {
        if let Some(inline) = r.child_mut(ns::W, "drawing").and_then(|d| d.child_mut(ns::WP, "inline")) {
            size(inline.child_or_insert(ns::WP, "extent"));
            let was = inline.child(ns::WP, "docPr").map(AltText::read).unwrap_or_default();
            if was != AltText::new(image.description.as_deref(), image.decorative) {
                alt::patch_drawing(inline, image.description.as_deref(), image.decorative);
            }
            if let Some(ext) = descend(
                inline,
                &[(ns::A, "graphic"), (ns::A, "graphicData"), (ns::PIC, "pic"), (ns::PIC, "spPr"), (ns::A, "xfrm"), (ns::A, "ext")],
            ) {
                size(ext);
            }
            if let Some(blip) =
                descend(inline, &[(ns::A, "graphic"), (ns::A, "graphicData"), (ns::PIC, "pic"), (ns::PIC, "blipFill"), (ns::A, "blip")])
            {
                // A file can have two relationships to the same picture.
                if blip.attr_ns(ns::R, "embed").is_some_and(|was| ctx.rels.same_part(was, &rid)) {
                    blip.set_attr(ns::R, "embed", rid);
                } else {
                    show_picture(blip, &rid);
                }
            }
            return Ok(r);
        }
    }
    let id = ctx.picture_id()?;
    let name = if image.name.is_empty() { format!("Picture {id}") } else { image.name.clone() };
    let mut doc_pr = Element::new(ns::WP, "docPr").with_attr("", "id", id.to_string()).with_attr("", "name", &name);
    alt::patch(&mut doc_pr, image.description.as_deref(), image.decorative);
    let mut extent = Element::new(ns::WP, "extent");
    size(&mut extent);
    let mut ext = Element::new(ns::A, "ext");
    size(&mut ext);
    let pic = Element::new(ns::PIC, "pic")
        .with_child(
            Element::new(ns::PIC, "nvPicPr")
                .with_child(Element::new(ns::PIC, "cNvPr").with_attr("", "id", "0").with_attr("", "name", &name))
                .with_child(Element::new(ns::PIC, "cNvPicPr")),
        )
        .with_child({
            let mut fill = Element::new(ns::PIC, "blipFill").with_child(Element::new(ns::A, "blip").with_attr(ns::R, "embed", rid));
            // A crop made before the picture had XML of its own (see `crop_image` in office-word).
            if let Some(rect) = image.origin.get().and_then(|o| o.descendant(ns::A, "srcRect")) {
                fill.push(rect.clone());
            }
            fill.with_child(Element::new(ns::A, "stretch").with_child(Element::new(ns::A, "fillRect")))
        })
        .with_child({
            let mut props = Element::new(ns::PIC, "spPr")
                .with_child(
                    Element::new(ns::A, "xfrm")
                        .with_child(Element::new(ns::A, "off").with_attr("", "x", "0").with_attr("", "y", "0"))
                        .with_child(ext),
                )
                .with_child(Element::new(ns::A, "prstGeom").with_attr("", "prst", "rect").with_child(Element::new(ns::A, "avLst")));
            // So does a line or an effect painted on it.
            for e in image.origin.get().and_then(|o| o.descendant(ns::PIC, "spPr")).into_iter().flat_map(Element::elements) {
                props.place(e.clone(), crate::drawing::shape::SP_PR);
            }
            props
        });
    let inline = ["distT", "distB", "distL", "distR"]
        .iter()
        .fold(Element::new(ns::WP, "inline"), |el, k| el.with_attr("", k, "0"))
        .with_child(extent)
        .with_child(doc_pr)
        .with_child(Element::new(ns::WP, "cNvGraphicFramePr").with_child(Element::new(ns::A, "graphicFrameLocks").with_attr(
            "",
            "noChangeAspect",
            "1",
        )))
        .with_child(
            Element::new(ns::A, "graphic").with_child(Element::new(ns::A, "graphicData").with_attr("", "uri", PICTURE_URI).with_child(pic)),
        );
    Ok(Element::new(ns::W, "r").with_child(Element::new(ns::W, "drawing").with_child(inline)))
}

fn descend<'e>(el: &'e mut Element, path: &[(&str, &str)]) -> Option<&'e mut Element> {
    path.iter().try_fold(el, |e, (n, l)| e.child_mut(n, l))
}

/// The children of `w:tcPr`, in schema order.
const TC_PR: &[&[&str]] = &[
    &["cnfStyle"],
    &["tcW"],
    &["gridSpan"],
    &["hMerge"],
    &["vMerge"],
    &["tcBorders"],
    &["shd"],
    &["noWrap"],
    &["tcMar"],
    &["textDirection"],
    &["tcFitText"],
    &["vAlign"],
    &["hideMark"],
    &["headers"],
    &["cellIns"],
    &["cellDel"],
    &["cellMerge"],
    &["tcPrChange"],
];

/// What a row's properties say of changes to it, which goes after the rest.
const TR_PR: &[&[&str]] = &[&["gridBefore"], &["gridAfter"], &["trHeight"], &["tblHeader"], &["ins"], &["del"], &["trPrChange"]];

/// The markup of a table that wasn't in a Word file: as wide as it needs, with a line around each cell.
pub fn plain_table() -> Element {
    let border = |side: &str| {
        Element::new(ns::W, side).with_attr(ns::W, "val", "single").with_attr(ns::W, "sz", "4").with_attr(ns::W, "space", "0").with_attr(
            ns::W,
            "color",
            "auto",
        )
    };
    let borders = ["top", "left", "bottom", "right", "insideH", "insideV"]
        .iter()
        .fold(Element::new(ns::W, "tblBorders"), |el, s| el.with_child(border(s)));
    Element::new(ns::W, "tbl").with_child(
        Element::new(ns::W, "tblPr")
            .with_child(Element::new(ns::W, "tblW").with_attr(ns::W, "w", "0").with_attr(ns::W, "type", "auto"))
            .with_child(borders),
    )
}

fn write_table(table: &Table, ctx: &mut Ctx) -> Result<Element> {
    let mut tbl = origin_as(&table.origin, ns::W, "tbl").unwrap_or_else(plain_table);
    controls::bare(&mut tbl);
    let pr = tbl.child_or_insert(ns::W, "tblPr");
    // PowerPoint's style GUIDs aren't Word's style ids.
    let style = table.style.clone().filter(|s| !s.starts_with('{'));
    if pr.child(ns::W, "tblStyle").and_then(val).map(str::to_string) != style {
        pr.remove_children(ns::W, "tblStyle");
        if let Some(s) = style {
            pr.children.insert(0, Node::Element(Element::new(ns::W, "tblStyle").with_attr(ns::W, "val", s)));
        }
    }
    let grid = crate::formats::common::grid(
        tbl.child(ns::W, "tblGrid"),
        &table.columns,
        || Element::new(ns::W, "tblGrid"),
        |col, w| {
            let mut col = col.unwrap_or_else(|| Element::new(ns::W, "gridCol"));
            if col.attr_ns(ns::W, "w").and_then(|v| Emu::parse(v, Emu::PER_TWIP)) != Some(w) {
                col.set_attr(ns::W, "w", w.twips().to_string());
            }
            col
        },
    );
    tbl.place(grid, &[&["tblPr"], &["tblGrid"], &["tr"]]);

    let mut rows = Vec::new();
    for (r, row) in table.rows.iter().enumerate() {
        let mut tr = origin_as(&row.origin, ns::W, "tr").unwrap_or_else(|| Element::new(ns::W, "tr"));
        let trpr_now = tr.child(ns::W, "trPr");
        let height_now = trpr_now
            .and_then(|p| p.child(ns::W, "trHeight"))
            .and_then(|h| h.attr_ns(ns::W, "val"))
            .and_then(|v| Emu::parse(v, Emu::PER_TWIP));
        let header_now = trpr_now.and_then(|p| super::props::toggle(p, "tblHeader")).unwrap_or(false);
        if height_now != row.height || header_now != row.header {
            let trpr = tr.child_or_insert(ns::W, "trPr");
            if height_now != row.height {
                trpr.remove_children(ns::W, "trHeight");
                if let Some(h) = row.height {
                    trpr.place(Element::new(ns::W, "trHeight").with_attr(ns::W, "val", h.twips().to_string()), TR_PR);
                }
            }
            if header_now != row.header {
                trpr.remove_children(ns::W, "tblHeader");
                if row.header {
                    trpr.place(Element::new(ns::W, "tblHeader"), TR_PR);
                }
            }
            // trPr comes first in a row, after tblPrEx.
            if let Some(i) = tr.children.iter().position(|n| matches!(n, Node::Element(e) if e.is(ns::W, "trPr"))) {
                let trpr = tr.children.remove(i);
                let at =
                    tr.children.iter().position(|n| matches!(n, Node::Element(e) if !e.is(ns::W, "tblPrEx"))).unwrap_or(tr.children.len());
                tr.children.insert(at, trpr);
            }
        }
        let omitted = |local: &str| {
            tr.child(ns::W, "trPr")
                .and_then(|pr| pr.child(ns::W, local))
                .and_then(val)
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0)
                .min(row.cells.len())
        };
        let old_before = omitted("gridBefore");
        let old_after = omitted("gridAfter");
        // Materialize omitted slots if the caller put content or formatting in them.
        let empty = crate::model::Cell::default();
        let before = row.cells.iter().take(old_before).take_while(|cell| **cell == empty).count();
        let after = row.cells[before..].iter().rev().take(old_after).take_while(|cell| **cell == empty).count();
        for (name, old, new) in [("gridBefore", old_before, before), ("gridAfter", old_after, after)] {
            if old != new {
                let pr = tr.child_or_insert(ns::W, "trPr");
                pr.remove_children(ns::W, name);
                if new > 0 {
                    pr.place(Element::new(ns::W, name).with_attr(ns::W, "val", new.to_string()), TR_PR);
                }
            }
        }
        let mut cells = Vec::new();
        let end = row.cells.len().saturating_sub(after);
        // Word stores no cell under a column span: `tcs` has none for what a cell to the left covers.
        for at in super::tcs(table, r).into_iter().filter(|at| (before..end).contains(&at.col)) {
            let (c, span) = (at.col, at.span as u32);
            let cell = &row.cells[c];
            let mut tc =
                origin_as(&cell.origin, ns::W, "tc").unwrap_or_else(|| {
                    let width: i64 = table.columns.iter().skip(c).take(span as usize).map(|w| w.twips()).sum();
                    Element::new(ns::W, "tc").with_child(
                        Element::new(ns::W, "tcPr").with_child(
                            Element::new(ns::W, "tcW").with_attr(ns::W, "w", width.to_string()).with_attr(ns::W, "type", "dxa"),
                        ),
                    )
                });
            controls::bare(&mut tc);
            let tcpr = tc.child_or_insert(ns::W, "tcPr");
            let span_now: u32 = tcpr.child(ns::W, "gridSpan").and_then(val).and_then(|v| v.parse().ok()).unwrap_or(1);
            if span_now != span {
                tcpr.clear(ns::W, &["gridSpan"]);
                if span > 1 {
                    tcpr.place(Element::new(ns::W, "gridSpan").with_attr(ns::W, "val", span.to_string()), TC_PR);
                }
            }
            let merge_now = match (tcpr.child(ns::W, "vMerge"), tcpr.child(ns::W, "cellMerge").and_then(|m| m.attr_ns(ns::W, "vMerge"))) {
                (Some(m), _) => Some(Some("restart").filter(|v| val(m) == Some(*v))),
                // A tracked merge says it by itself.
                (None, merge) => merge.map(|m| (m == "rest").then_some("restart")),
            };
            let merge = if at.joined {
                // What it was before the merge, for when that's rejected.
                merge_now
            } else if cell.covered {
                Some(None)
            } else if cell.row_span > 1 {
                Some(Some("restart"))
            } else {
                None
            };
            if merge_now != merge {
                tcpr.clear(ns::W, &["vMerge", "cellMerge"]);
                if let Some(v) = merge {
                    let mut m = Element::new(ns::W, "vMerge");
                    if let Some(v) = v {
                        m.set_attr(ns::W, "val", v);
                    }
                    tcpr.place(m, TC_PR);
                }
            }
            let fill_now = tcpr.child(ns::W, "shd").and_then(read_shading);
            if fill_now != cell.fill {
                tcpr.clear(ns::W, &["shd"]);
                if let Some(color) = &cell.fill {
                    tcpr.place(write_shading(color, &ctx.theme), TC_PR);
                }
            }
            let mut blocks = Vec::new();
            write_list(&cell.blocks, ctx, &mut blocks)?;
            // A cell must end with a paragraph.
            if !blocks.last().is_some_and(ends_in_paragraph) {
                blocks.push(Element::new(ns::W, "p"));
            }
            tc.children.extend(blocks.into_iter().map(Node::Element));
            for c in controls::around(cell).collect::<Vec<_>>().into_iter().rev() {
                tc = slots::wrap(tc, |tc| controls::close(c, vec![tc], false).remove(0));
            }
            cells.push(tc);
        }
        slots::fill(&mut tr, "tc", cells);
        rows.push(tr);
    }
    slots::fill(&mut tbl, "tr", rows);
    Ok(tbl)
}

/// A new package with what Word needs: the document with an A4 page, a theme, and styles that
/// give text Word's usual look (Calibri 11 from the theme, 8 pt after each paragraph).
fn scaffold(theme: &Theme) -> Result<Package> {
    let mut pkg = Package::new();
    let main = "word/document.xml";
    let mut root = Element::new(ns::W, "document");
    for (p, uri) in [("w", ns::W), ("r", ns::R), ("wp", ns::WP), ("a", ns::A), ("pic", ns::PIC)] {
        root.declare(Some(p), uri);
    }
    let w = |local: &str, attrs: &[(&str, &str)]| attrs.iter().fold(Element::new(ns::W, local), |el, (k, v)| el.with_attr(ns::W, k, *v));
    let sect = Element::new(ns::W, "sectPr")
        .with_child(w("pgSz", &[("w", "11906"), ("h", "16838")]))
        .with_child(w(
            "pgMar",
            &[
                ("top", "1440"),
                ("right", "1440"),
                ("bottom", "1440"),
                ("left", "1440"),
                ("header", "708"),
                ("footer", "708"),
                ("gutter", "0"),
            ],
        ))
        .with_child(w("cols", &[("space", "708")]));
    root.push(Element::new(ns::W, "body").with_child(sect));
    pkg.put_xml(main, &XmlDoc::new(root), types::DOCX_MAIN);
    pkg.relate("", kind::OFFICE_DOCUMENT, main)?;

    pkg.put_xml("word/styles.xml", &default_styles(), types::DOCX_STYLES);
    pkg.relate(main, kind::STYLES, "word/styles.xml")?;
    pkg.put_xml("word/theme/theme1.xml", &theme.to_xml(), types::THEME);
    pkg.relate(main, kind::THEME, "word/theme/theme1.xml")?;
    pkg.put_xml("word/settings.xml", &XmlDoc::new(new_settings()), types::DOCX_SETTINGS);
    pkg.relate(main, kind::SETTINGS, "word/settings.xml")?;
    Ok(pkg)
}

/// The settings of a new document.
fn new_settings() -> Element {
    let mut settings = Element::new(ns::W, "settings").with_child(compat());
    settings.declare(Some("w"), ns::W);
    settings
}

/// Says a document is for Word 2013 and newer (`w:compat`). Word opens one that doesn't in Compatibility Mode.
pub fn compat() -> Element {
    let mode = Element::new(ns::W, "compatSetting")
        .with_attr(ns::W, "name", "compatibilityMode")
        .with_attr(ns::W, "uri", "http://schemas.microsoft.com/office/word")
        .with_attr(ns::W, "val", "15");
    Element::new(ns::W, "compat").with_child(mode)
}

/// The style sheet a new document gets: Word's defaults (Calibri 11 from the theme, 8 pt after
/// each paragraph, 1.08 line spacing) and the styles every document has.
pub fn default_styles() -> XmlDoc {
    let mut styles = crate::xml::word_markup(DEFAULT_STYLES);
    styles.declare(Some("w"), ns::W);
    XmlDoc::new(styles)
}

const DEFAULT_STYLES: &str = concat!(
    r##"<w:styles>"##,
    r##"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi" w:eastAsiaTheme="minorEastAsia" w:cstheme="minorBidi"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault>"##,
    r##"<w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>"##,
    r##"<w:style w:type="paragraph" w:styleId="Normal" w:default="1"><w:name w:val="Normal"/><w:qFormat/></w:style>"##,
    r##"<w:style w:type="character" w:styleId="DefaultParagraphFont" w:default="1"><w:name w:val="Default Paragraph Font"/></w:style>"##,
    r##"<w:style w:type="table" w:styleId="TableNormal" w:default="1"><w:name w:val="Normal Table"/>"##,
    r##"<w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>"##,
    r##"<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:basedOn w:val="DefaultParagraphFont"/><w:rPr><w:color w:val="0563C1" w:themeColor="hyperlink"/><w:u w:val="single"/></w:rPr></w:style>"##,
    r##"</w:styles>"##,
);

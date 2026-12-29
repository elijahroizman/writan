//! Helpers every front end and back end uses.

use crate::model::{Document, Media, MediaData, Origin};
use crate::opc::{rels::kind, Package, Relationships};
use crate::xml::{ns, Element, Node};

/// `el` without the children `owned` says the model reads, as a node's [`Origin`].
pub fn shell(el: &Element, owned: impl Fn(&Element) -> bool) -> Origin {
    let mut copy = Element {
        prefix: el.prefix.clone(),
        local: el.local.clone(),
        ns: el.ns.clone(),
        attrs: el.attrs.clone(),
        children: Vec::with_capacity(4),
    };
    for n in &el.children {
        match n {
            Node::Element(e) if owned(e) => {}
            // Whitespace between elements comes back where the writer puts it, if anywhere.
            Node::Text(t) if t.trim().is_empty() => {}
            n => copy.children.push(n.clone()),
        }
    }
    Origin::new(copy)
}

/// One part's relationships, read once, for resolving `r:id`s while reading it.
pub struct PartRels<'a> {
    pub pkg: &'a Package,
    pub part: String,
    pub rels: Relationships,
}

impl<'a> PartRels<'a> {
    pub fn new(pkg: &'a Package, part: &str) -> crate::Result<PartRels<'a>> {
        Ok(PartRels { pkg, part: part.to_string(), rels: pkg.rels(part)? })
    }

    /// The part an internal relationship points at.
    pub fn part(&self, id: &str) -> Option<String> {
        self.rels.get(id).and_then(|r| self.pkg.target(&self.part, r))
    }

    /// An external relationship's URL (a hyperlink).
    pub fn url(&self, id: &str) -> Option<String> {
        self.rels.get(id).filter(|r| r.external).map(|r| r.target.clone())
    }

    /// Registers the picture a relationship points at as the document's media, and returns its id.
    /// One named itself ([`media_ref`]) needs no relationship.
    pub fn media(&self, doc: &mut Document, id: &str) -> Option<String> {
        if let Some(media) = from_media_ref(id) {
            return Some(media.to_string());
        }
        let rel = self.rels.get(id)?;
        if !rel.is(kind::IMAGE) && !rel.rel_type.ends_with("/media") && !rel.rel_type.ends_with("/video") {
            return None;
        }
        let part = self.pkg.target(&self.part, rel)?;
        if !self.pkg.has(&part) {
            return None;
        }
        if doc.media(&part).is_none() {
            let content_type = self.pkg.content_type(&part).unwrap_or("application/octet-stream").to_string();
            doc.push_media(Media { id: part.clone(), content_type, data: MediaData::InPackage });
        }
        Some(part)
    }
}

/// The `r:id`-style attribute in the relationships namespace.
pub fn rel_attr<'e>(el: &'e Element, local: &str) -> Option<&'e str> {
    el.attr_ns(ns::R, local)
}

/// What a theme part a main part relates to says, if it has one.
pub fn read_theme(pkg: &Package, part: &str) -> crate::Result<Option<crate::drawing::Theme>> {
    let Some((_, theme)) = pkg.related(part, kind::THEME)?.into_iter().next() else { return Ok(None) };
    if !pkg.has(&theme) {
        return Ok(None);
    }
    Ok(crate::drawing::Theme::parse(&pkg.xml(&theme)?))
}

// ---- writing ----

/// The origin's element, if it's `local` in `ns`. Origins from another format (a Word run in a
/// document being saved as PowerPoint) don't apply, and the writer starts fresh.
pub fn origin_as(origin: &Origin, ns: &str, local: &str) -> Option<Element> {
    origin.get().filter(|e| e.is(ns, local)).cloned()
}

/// Whether an element (or anything in it) names another part by relationship id.
pub fn names_parts(el: &Element) -> bool {
    el.attrs.iter().any(|a| a.ns.as_deref().is_some_and(|n| crate::xml::ns::same(n, crate::xml::ns::R))) || el.elements().any(names_parts)
}

/// What a picture in markup says in place of a relationship's id when it's one of the document's media,
/// as one pasted from another slide is. It gets a relationship when the slide is saved.
const MEDIA_REF: &str = "media:";

pub fn media_ref(media: &str) -> String {
    format!("{MEDIA_REF}{media}")
}

/// The media a picture's `r:embed` names itself, if it does.
pub fn from_media_ref(embed: &str) -> Option<&str> {
    embed.strip_prefix(MEDIA_REF)
}

/// The action of a click that goes to a certain slide, which its `r:id` names.
pub const SLIDE_JUMP: &str = "ppaction://hlinksldjump";

/// What such a click says in place of a relationship's id: the slide's part. It gets a relationship when it's saved.
const SLIDE_REF: &str = "slide:";

pub fn slide_ref(part: &str) -> String {
    format!("{SLIDE_REF}{part}")
}

/// The slide a click's `r:id` names itself, if it does.
pub fn from_slide_ref(id: &str) -> Option<&str> {
    id.strip_prefix(SLIDE_REF)
}

/// The kind of relationship an element names a video or a sound by, and the attribute it's in: a picture's
/// `a:videoFile` or `a:audioFile`, which all of PowerPoint reads, and `p14:media`, where 2010 and later keep it.
pub fn clip_attr(el: &Element) -> Option<(&'static str, &'static str)> {
    match el.local.as_str() {
        "videoFile" | "quickTimeFile" => Some(("video", "link")),
        "audioFile" => Some(("audio", "link")),
        "wavAudioFile" => Some(("audio", "embed")),
        "media" if el.ns.as_deref() == Some(P14) => Some((MEDIA_2007, "embed")),
        _ => None,
    }
}

pub const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
const MEDIA_2007: &str = "http://schemas.microsoft.com/office/2007/relationships/media";

/// Gives each picture, video and sound in `el` the id `name` gives for the one it has (`r:embed`), or none. A
/// picture whose video gets none is only a picture. A video that's only linked names nothing here, and stays.
pub fn name_pictures(el: &mut Element, name: &mut dyn FnMut(&str) -> Option<String>) {
    el.children.retain_mut(|n| {
        let Node::Element(e) = n else { return true };
        let Some((_, attr)) = clip_attr(e) else { return true };
        let Some(now) = rel_attr(e, attr) else { return true };
        let id = name(now);
        if let Some(id) = &id {
            e.set_attr(crate::xml::ns::R, attr, id);
        }
        id.is_some()
    });
    if matches!(el.local.as_str(), "blip" | "svgBlip") {
        el.attrs.retain_mut(|a| {
            if a.local.as_str() != "embed" || !a.ns.as_deref().is_some_and(|n| crate::xml::ns::same(n, crate::xml::ns::R)) {
                return true;
            }
            match name(&a.value) {
                Some(id) => {
                    a.value = id;
                    true
                }
                None => false,
            }
        });
    }
    el.elements_mut().for_each(|e| name_pictures(e, name));
}

/// A package being written, with where each of the document's media went.
pub struct Out<'a> {
    pub doc: &'a Document,
    pub pkg: Package,
    /// Whether `pkg` started as the document's own package.
    pub same: bool,
    media: std::collections::HashMap<String, String>,
    media_folder: &'static str,
    /// Names new pictures and edited charts by their bytes, for a part that's written over and over: it finds them there.
    pub by_bytes: bool,
    /// See [`Out::naming`].
    naming: bool,
}

/// A new part's name when it's named by its bytes ([`Out::by_bytes`]).
pub fn name_by_bytes(folder: &str, bytes: &[&[u8]], ext: &str) -> String {
    let mut hash = std::hash::DefaultHasher::new();
    bytes.iter().for_each(|b| std::hash::Hasher::write(&mut hash, b));
    format!("{folder}/{BY_BYTES}{:016x}.{ext}", std::hash::Hasher::finish(&hash))
}

/// Whether [`name_by_bytes`] named `part`.
pub fn named_by_bytes(part: &str) -> bool {
    let file = part.rsplit('/').next().unwrap_or(part);
    // Not its relationships, which go with it.
    let hash = file.strip_prefix(BY_BYTES).and_then(|f| f.split_once('.')).filter(|(_, ext)| !ext.ends_with(".rels")).map(|(h, _)| h);
    hash.is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

const BY_BYTES: &str = "design-";

impl<'a> Out<'a> {
    pub fn new(doc: &'a Document, pkg: Package, same: bool, media_folder: &'static str) -> Out<'a> {
        Out { doc, pkg, same, media: Default::default(), media_folder, by_bytes: false, naming: false }
    }

    /// For markup that names its pictures itself: each is related by its own name.
    pub fn naming(doc: &'a Document) -> Out<'a> {
        Out { naming: true, ..Out::new(doc, Package::default(), false, "") }
    }

    /// The part holding media `id` in the package being written, copying or adding it if needed.
    pub fn media_part(&mut self, id: &str) -> crate::Result<String> {
        if let Some(part) = self.media.get(id) {
            return Ok(part.clone());
        }
        if self.naming {
            return Ok(id.to_string());
        }
        let m = self.doc.media(id).ok_or_else(|| crate::Error::MissingPart(id.to_string()))?;
        let there = self.pkg.has(id) && (named_by_bytes(id) || self.same && matches!(m.data, MediaData::InPackage));
        let part = if there {
            id.to_string()
        } else {
            let ext = crate::opc::content_types::types::extension_for(&m.content_type).unwrap_or_else(|| crate::opc::names::extension(id));
            let ext = if ext.is_empty() { "bin".to_string() } else { ext };
            let bytes = self.doc.media_bytes(id)?;
            let part = if named_by_bytes(id) {
                id.to_string()
            } else if self.by_bytes {
                name_by_bytes(self.media_folder, &[&bytes], &ext)
            } else {
                let name = match m.content_type.split('/').next() {
                    Some("audio") => "audio",
                    Some("video") => "media",
                    _ => "image",
                };
                self.pkg.unused_name(&format!("{}/{name}{{}}.{ext}", self.media_folder))
            };
            if !(self.by_bytes && self.pkg.has(&part)) {
                self.pkg.put(&part, bytes.to_vec(), &m.content_type);
            }
            part
        };
        self.media.insert(id.to_string(), part.clone());
        Ok(part)
    }
}

/// One part's relationships while the part is written: read once, updated in memory, written
/// back by [`PartCtx::finish`].
pub struct PartCtx {
    pub part: String,
    pub rels: Relationships,
    /// `(kind_suffix, resolved_target_part) -> rId` for O(1) internal target lookups in `relate`.
    targets: std::collections::HashMap<(String, String), String>,
    targets_len: usize,
}

impl PartCtx {
    /// For a part that isn't there yet.
    pub fn new(part: &str) -> PartCtx {
        PartCtx { part: part.to_string(), rels: Default::default(), targets: Default::default(), targets_len: usize::MAX }
    }

    pub fn load(pkg: &Package, part: &str) -> crate::Result<PartCtx> {
        Ok(PartCtx { part: part.to_string(), rels: pkg.rels(part)?, targets: Default::default(), targets_len: usize::MAX })
    }

    pub fn finish(self, pkg: &mut Package) {
        pkg.put_rels(&self.part, &self.rels);
    }

    pub fn url(&self, id: &str) -> Option<&str> {
        self.rels.get(id).filter(|r| r.external).map(|r| r.target.as_str())
    }

    /// The id of an external hyperlink to `url`, made if there isn't one.
    pub fn link(&mut self, url: &str) -> String {
        self.rels.link(url)
    }

    fn sync_targets(&mut self) {
        if self.targets_len == self.rels.0.len() {
            return;
        }
        self.targets.clear();
        for r in &self.rels.0 {
            if !r.external {
                if let Some(kind_suffix) = r.rel_type.rsplit('/').next() {
                    let resolved = crate::opc::names::resolve(&self.part, &r.target);
                    self.targets.entry((kind_suffix.to_string(), resolved)).or_insert_with(|| r.id.clone());
                }
            }
        }
        self.targets_len = self.rels.0.len();
    }

    /// The id of a relationship of type `kind_` to `part`, made if there isn't one.
    pub fn relate(&mut self, kind_: &str, part: &str) -> String {
        self.sync_targets();
        // By its last word, as the ones there are.
        let key = (kind_.rsplit('/').next().unwrap_or(kind_).to_string(), part.to_string());
        if let Some(id) = self.targets.get(&key) {
            if self.rels.get(id).is_some_and(|r| !r.external && r.is(kind_) && crate::opc::names::resolve(&self.part, &r.target) == part) {
                return id.clone();
            }
        }
        let id = self.rels.add(kind_, crate::opc::names::relative(&self.part, part), false);
        self.targets.insert(key, id.clone());
        self.targets_len = self.rels.0.len();
        id
    }

    /// Whether two of the part's relationships are to the same one.
    pub fn same_part(&self, a: &str, b: &str) -> bool {
        let to = |id: &str| self.rels.get(id).filter(|r| !r.external).map(|r| crate::opc::names::resolve(&self.part, &r.target));
        a == b || to(a).is_some_and(|part| to(b) == Some(part))
    }

    /// Has `el`, written with [`Out::naming`], name its pictures itself.
    pub fn name(&self, el: &mut Element) {
        name_pictures(el, &mut |id| match self.rels.get(id) {
            Some(rel) => Some(media_ref(&rel.target)),
            None => Some(id.to_string()),
        });
    }

    /// Relates the pictures `el` names by their media (see [`media_ref`]).
    pub fn pictures(&mut self, out: &mut Out, el: &mut Element) -> crate::Result<()> {
        self.clips(out, el)?;
        let mut failed = None;
        name_pictures(el, &mut |id| {
            let media = from_media_ref(id).filter(|m| out.doc.media(m).is_some() || out.pkg.has(m));
            let related = media.map(|m| match out.doc.media(m) {
                Some(_) => self.image(out, m),
                // One of a layout's, which the document doesn't list.
                None => Ok(self.relate(kind::IMAGE, m)),
            });
            match related {
                Some(Err(e)) => {
                    failed = Some(e);
                    None
                }
                Some(Ok(rid)) => Some(rid),
                None => Some(id.to_string()),
            }
        });
        failed.map_or(Ok(()), Err)
    }

    /// Relates the videos and sounds `el` names by their media.
    fn clips(&mut self, out: &mut Out, el: &mut Element) -> crate::Result<()> {
        if let Some((kind, attr)) = clip_attr(el) {
            if let Some(media) = rel_attr(el, attr).and_then(from_media_ref).map(str::to_string) {
                let part = if out.doc.media(&media).is_some() { out.media_part(&media)? } else { media };
                el.set_attr(crate::xml::ns::R, attr, self.relate(kind, &part));
            }
        }
        el.elements_mut().try_for_each(|e| self.clips(out, e))
    }

    /// Relates the slides clicks in `el` go to, and takes away the clicks that go to one that isn't there any more.
    pub fn slides(&mut self, el: &mut Element, there: &dyn Fn(&str) -> bool) {
        el.children.retain_mut(|n| {
            let Node::Element(e) = n else { return true };
            let Some(part) = rel_attr(e, "id").and_then(from_slide_ref).map(str::to_string) else {
                self.slides(e, there);
                return true;
            };
            if there(&part) {
                e.set_attr(crate::xml::ns::R, "id", self.relate(kind::SLIDE, &part));
            }
            there(&part)
        });
    }

    /// Relates the sounds `el` names by their media, as an animation does.
    pub fn sounds(&mut self, out: &mut Out, el: &mut Element) -> crate::Result<()> {
        if el.is(crate::xml::ns::P, "sndTgt") {
            let media = el.attr_ns(crate::xml::ns::R, "embed").and_then(from_media_ref).map(str::to_string);
            if let Some(media) = media {
                let part = if out.doc.media(&media).is_some() { out.media_part(&media)? } else { media };
                el.set_attr(crate::xml::ns::R, "embed", self.relate("audio", &part));
            }
        }
        el.elements_mut().try_for_each(|e| self.sounds(out, e))
    }

    /// The id to use for picture `media`, from this part.
    pub fn image(&mut self, out: &mut Out, media: &str) -> crate::Result<String> {
        let part = out.media_part(media)?;
        Ok(self.relate(kind::IMAGE, &part))
    }
}

/// Writes a part unless it says the same as it does now, so an untouched part keeps its bytes.
/// A part that's there already keeps its declaration and whatever surrounds its root.
pub fn put_if_changed(pkg: &mut Package, part: &str, mut doc: crate::xml::XmlDoc, media: &str) -> crate::Result<()> {
    if let Some(old) = pkg.has(part).then(|| pkg.xml_shared(part).ok()).flatten() {
        doc.declaration = old.declaration.clone();
        doc.before = old.before.clone();
        doc.after = old.after.clone();
        if old.root.same_content(&doc.root) {
            return Ok(());
        }
    }
    pkg.put_xml(part, &doc, media);
    Ok(())
}

/// The media type to write the main part with. A file read as a macro-enabled document, a template
/// or a slide show is still one when it's saved, and Office refuses a file whose main part says
/// otherwise; a package made here has the plain type (`plain`) already.
pub fn main_type(pkg: &Package, main: &str, plain: &str) -> String {
    pkg.content_type(main).unwrap_or(plain).to_string()
}

/// A table's grid for its column widths, made from the grid it was read with: each column
/// reuses the one at its place (`col` keeps what it carries and sets the width), and the grid's
/// other children (Word's tracked grid change) stay after them.
pub fn grid(
    had: Option<&Element>,
    widths: &[crate::units::Emu],
    new: impl Fn() -> Element,
    col: impl Fn(Option<Element>, crate::units::Emu) -> Element,
) -> Element {
    let mut grid = had.cloned().unwrap_or_else(new);
    let ns = grid.ns.clone();
    let mut old = Vec::new();
    grid.children.retain(|n| match n {
        Node::Element(e) if e.local == "gridCol" && e.ns == ns => {
            old.push(e.clone());
            false
        }
        Node::Text(t) => !t.trim().is_empty(),
        _ => true,
    });
    let mut old = old.into_iter();
    let cols = widths.iter().map(|w| Node::Element(col(old.next(), *w)));
    grid.children.splice(0..0, cols);
    grid
}

/// Fails unless a main part's root is the element its format says. One in another namespace
/// (Excel 2007's beta wrote its own) would read as an empty document, and saving it would then
/// remove what the file held.
pub fn expect_root(root: &Element, part: &str, ns: &str, local: &str) -> crate::Result<()> {
    if root.is(ns, local) {
        return Ok(());
    }
    let found = root.ns.as_deref().unwrap_or("no namespace");
    Err(crate::Error::Invalid(format!("{part} isn't a document this app reads: its root is {} in {found}", root.local)))
}

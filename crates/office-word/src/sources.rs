//! A document's sources, which its citations and bibliography are made from. Word keeps them in a custom XML part
//! (`b:Sources`), and so does this. Each source is changed as a style is, by an id of its own.

use office_core::model::Document;
use office_core::opc::Package;
use office_core::xml::{Element, Node, XmlDoc};
use office_core::Result;

use crate::cite::{Names, Person, Source, Style, STYLES};
use crate::{word, word_mut};

const B: &str = "http://schemas.openxmlformats.org/officeDocument/2006/bibliography";
const DS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/customXml";
/// The kinds of relationship to a custom part, and to what says which it is.
const CUSTOM: &str = "customXml";
const CUSTOM_PROPS: &str = "customXmlProps";
const PROPS_TYPE: &str = "application/vnd.openxmlformats-officedocument.customXmlProperties+xml";

/// What a source goes by where styles' ids go too, before its tag. With no tag, it's the list of them itself, which
/// says what style they're cited in.
pub(crate) const SOURCE: &str = "\0source:";

fn is(e: &Element, local: &str) -> bool {
    e.is(B, local)
}

fn tag(e: &Element) -> String {
    e.child(B, "Tag").map(|t| t.text().trim().to_string()).unwrap_or_default()
}

/// The part with a document's sources.
fn part(pkg: &Package) -> Option<String> {
    let main = pkg.main_part().ok()?;
    let all = pkg.related(&main, CUSTOM).ok()?;
    all.into_iter().map(|(_, p)| p).find(|p| pkg.has(p) && pkg.xml_shared(p).is_ok_and(|x| is(&x.root, "Sources")))
}

/// The sources' markup as it is now.
fn markup(doc: &Document) -> Option<Element> {
    if let Some(edited) = word(doc).and_then(|w| w.sources.clone()) {
        return Some(edited);
    }
    let pkg = doc.package.as_ref()?;
    Some(pkg.xml_shared(&part(pkg)?).ok()?.root.clone())
}

/// Whether `el` is the source `id` names, or the list of them.
pub(crate) fn is_named(el: &Element, id: &str) -> bool {
    match id.strip_prefix(SOURCE) {
        Some("") => is(el, "Sources"),
        Some(name) => is(el, "Source") && tag(el) == name,
        None => false,
    }
}

/// A source's markup and where it is among the others, or for the list itself, what it says of them all.
pub(crate) fn source_markup(doc: &Document, id: &str) -> Option<(usize, Element)> {
    let mut all = markup(doc)?;
    if id == SOURCE {
        all.children.clear();
        // (One that says nothing is as good as none, which undoing the first source leaves.)
        return Some((0, crate::styles::plain(all))).filter(|(_, e)| !e.attrs.is_empty());
    }
    let found = all.children.into_iter().enumerate().find_map(|(i, n)| match n {
        Node::Element(e) if is_named(&e, id) => Some((i, e)),
        _ => None,
    })?;
    Some((found.0, crate::styles::plain(found.1)))
}

/// Puts a source in the list as `to` has it, or takes it out.
pub(crate) fn put_source(doc: &mut Document, id: &str, at: usize, to: Option<&Element>) {
    let mut all = markup(doc).unwrap_or_else(|| Element::new(B, "Sources"));
    if id == SOURCE {
        let children = std::mem::take(&mut all.children);
        all = Element { children, ..to.cloned().unwrap_or_else(|| Element::new(B, "Sources")) };
    } else {
        let there = all.children.iter().position(|n| matches!(n, Node::Element(e) if is_named(e, id)));
        match (there, to) {
            (Some(i), Some(e)) => all.children[i] = Node::Element(e.clone()),
            (Some(i), None) => _ = all.children.remove(i),
            (None, Some(e)) => all.children.insert(at.min(all.children.len()), Node::Element(e.clone())),
            (None, None) => {}
        }
    }
    word_mut(doc).sources = Some(all);
}

/// Two changes to a source made at once: each of its fields is one setting. `None` when both changed one of them,
/// differently.
pub(crate) fn merge(base: &Element, ours: &Element, theirs: &Element) -> Option<Element> {
    let mut out = ours.clone();
    let mut seen: Vec<&str> = Vec::new();
    for c in base.elements().chain(theirs.elements()) {
        if seen.contains(&c.local.as_str()) {
            continue;
        }
        seen.push(c.local.as_str());
        let [was, here, there] = [base, ours, theirs].map(|e| e.child(B, &c.local));
        let same = crate::styles::same;
        if same(there, was) || same(there, here) {
            continue;
        }
        if !same(here, was) {
            return None;
        }
        set(&mut out, &c.local, there.cloned());
    }
    Some(out)
}

/// Puts a field of a source in, in place of the one it has, or takes it out.
fn set(source: &mut Element, local: &str, to: Option<Element>) {
    let at = source.children.iter().position(|n| matches!(n, Node::Element(e) if is(e, local)));
    match (at, to) {
        (Some(i), Some(e)) => source.children[i] = Node::Element(e),
        (Some(i), None) => _ = source.children.remove(i),
        (None, Some(e)) => _ = source.push(e),
        (None, None) => {}
    }
}

/// Writes the sources, if they changed, where they were or in a part of their own.
pub(crate) fn write(doc: &Document, pkg: &mut Package) -> Result<()> {
    let Some(all) = word(doc).and_then(|w| w.sources.clone()) else { return Ok(()) };
    let xml = XmlDoc::new(all);
    if let Some(part) = part(pkg) {
        let kind = pkg.content_type(&part).unwrap_or("application/xml").to_string();
        pkg.put_xml(&part, &xml, &kind);
        return Ok(());
    }
    let free = |n: &u32| ["item", "itemProps"].iter().all(|name| !pkg.has(&format!("customXml/{name}{n}.xml")));
    let n = (1..).find(free).unwrap_or(1);
    let (item, props) = (format!("customXml/item{n}.xml"), format!("customXml/itemProps{n}.xml"));
    pkg.put_xml(&item, &xml, "application/xml");
    let main = pkg.main_part()?;
    pkg.relate(&main, CUSTOM, &item)?;
    // Its id only has to be its own in the file.
    let id = format!("{{57524954-414E-4000-8000-{n:012X}}}");
    let schema = Element::new(DS, "schemaRef").with_attr(DS, "uri", B);
    let refs = Element::new(DS, "schemaRefs").with_child(schema);
    let store = Element::new(DS, "datastoreItem").with_attr(DS, "itemID", id).with_child(refs);
    pkg.put_xml(&props, &XmlDoc::new(store), PROPS_TYPE);
    pkg.relate(&item, CUSTOM_PROPS, &props)?;
    Ok(())
}

/// A document's sources.
pub(crate) fn sources(doc: &Document) -> Vec<Source> {
    markup(doc).iter().flat_map(|all| all.elements()).filter(|e| is(e, "Source")).map(read).collect()
}

fn read(e: &Element) -> Source {
    let mut out = Source { tag: tag(e), ..Default::default() };
    for c in e.elements() {
        match c.local.as_str() {
            "Tag" => {}
            "SourceType" => out.kind = c.text().trim().into(),
            "Author" => {
                for role in c.elements() {
                    let part = |p: &Element, name: &str| {
                        p.elements().filter(|e| is(e, name)).map(|e| e.text().trim().to_string()).collect::<Vec<_>>().join(" ")
                    };
                    let names = match (role.child(B, "NameList"), role.child(B, "Corporate")) {
                        (Some(all), _) => {
                            let person = |p: &Element| Person { last: part(p, "Last"), first: part(p, "First"), middle: part(p, "Middle") };
                            Names::People(all.elements().map(person).collect())
                        }
                        (None, Some(group)) => Names::Group(group.text().trim().into()),
                        _ => continue,
                    };
                    out.names.insert(role.local.to_string(), names);
                }
            }
            name => _ = out.fields.insert(name.into(), c.text().trim().into()),
        }
    }
    out
}

/// A source's markup, with what `old` has that this doesn't know.
pub(crate) fn write_source(s: &Source, old: Option<&Element>) -> Element {
    let text = |local: &str, t: &str| Element::new(B, local).with_text(t);
    let known = old.map(read).unwrap_or_default();
    let mut out = old.cloned().unwrap_or_else(|| Element::new(B, "Source"));
    set(&mut out, "Tag", Some(text("Tag", &s.tag)));
    set(&mut out, "SourceType", Some(text("SourceType", &s.kind)));
    for name in known.fields.keys().chain(s.fields.keys()).filter(|n| known.fields.get(*n) != s.fields.get(*n)) {
        let to = s.fields.get(name).filter(|t| !t.trim().is_empty());
        set(&mut out, name, to.map(|t| text(name, t.trim())));
    }
    if known.names != s.names {
        let mut all = out.child(B, "Author").cloned().unwrap_or_else(|| Element::new(B, "Author"));
        known.names.keys().filter(|role| !s.names.contains_key(*role)).for_each(|role| set(&mut all, role, None));
        for (role, names) in s.names.iter().filter(|(role, names)| known.names.get(*role) != Some(names)) {
            let inside = match names {
                Names::Group(name) if name.trim().is_empty() => continue,
                Names::Group(name) => text("Corporate", name.trim()),
                Names::People(people) => {
                    let mut list = Element::new(B, "NameList");
                    for p in people {
                        let parts = [("Last", &p.last), ("First", &p.first), ("Middle", &p.middle)];
                        let parts = parts.into_iter().filter(|(_, t)| !t.trim().is_empty());
                        list.push(parts.fold(Element::new(B, "Person"), |e, (name, t)| e.with_child(text(name, t.trim()))));
                    }
                    if people.is_empty() {
                        continue;
                    }
                    list
                }
            };
            set(&mut all, role, Some(Element::new(B, role).with_child(inside)));
        }
        set(&mut out, "Author", Some(all).filter(|a| !a.children.is_empty()));
    }
    out
}

/// The style a document's sources are cited in, or `None` for one that isn't followed here. Word's own first choice
/// is APA.
pub(crate) fn style(doc: &Document) -> Option<&'static Style> {
    let all = markup(doc);
    let get = |a: &str| all.as_ref().and_then(|e| e.attr(a)).unwrap_or_default().to_string();
    let (name, file) = (get("StyleName"), get("SelectedStyle").to_lowercase());
    if name.is_empty() && file.is_empty() {
        return Some(&STYLES[0]);
    }
    // Older versions of Word have files of other names for the same styles.
    let stem =
        |f: &str| f.trim_start_matches(['\\', '/']).split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default().to_string();
    let (mine, all) = (stem(&file), &STYLES);
    let like = |s: &&Style| {
        let theirs = stem(&s.file.to_lowercase());
        let short = |f: &str| {
            ["sixthedition", "seventhedition", "2006", "2008"]
                .iter()
                .fold(f.to_string(), |f, cut| f.split(cut).next().unwrap_or_default().into())
        };
        !mine.is_empty() && short(&theirs) == short(&mine)
    };
    all.iter().find(|s| s.name == name).or_else(|| all.iter().find(like))
}

/// What the list of sources says of itself in a style.
pub(crate) fn styled(doc: &Document, style: &Style) -> Element {
    let mut all = source_markup(doc, SOURCE).map_or_else(|| Element::new(B, "Sources"), |(_, e)| e);
    for (name, value) in [("SelectedStyle", style.file), ("StyleName", style.name), ("Version", style.version)] {
        if value.is_empty() {
            all.remove_attr("", name);
        } else {
            all.set_attr("", name, value);
        }
    }
    all
}

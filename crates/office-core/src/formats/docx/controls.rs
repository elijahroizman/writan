//! Content controls (`w:sdt`), opened so that what's in them is text like any other.
//!
//! One in a line is two marks in its paragraph: its own element without its content where it
//! starts, and a `w:sdtEnd`, which no file has, where it ends. One around paragraphs and tables is
//! noted on each block that's in it, in the block's origin, the outermost first, and one around a
//! table's cell on the cell.
//! Saving puts the elements back around what's between or in them. Either way each control has a
//! key, so two that are alike aren't taken for one. None of this is ever in a file.
//!
//! `w:customXml` around blocks is kept the same way.

use std::hash::{Hash, Hasher};

use crate::model::{Block, Cell, Document, Inline, Origin};
use crate::xml::{ns, Element, Node};

/// The namespace of what's noted here.
pub const OWN: &str = "writan:controls";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
/// How the tag of an equation Writan made from LaTeX starts.
const LATEX: &str = "writan:latex:";

/// The next control's number. Every copy of a shared document reads the same file, so they agree.
#[derive(Clone, Debug, Default)]
struct Keys(u32);

pub(super) fn new_key(doc: &mut Document) -> String {
    if doc.extensions.get::<Keys>().is_none() {
        doc.extensions.insert(Keys::default());
    }
    let keys = doc.extensions.get_mut::<Keys>().unwrap();
    keys.0 += 1;
    keys.0.to_string()
}

/// What tells a control from the others, on its element or its end.
pub fn key(el: &Element) -> Option<&str> {
    el.attr_ns(OWN, "key")
}

pub fn set_key(el: &mut Element, key: &str) {
    el.set_attr(OWN, "key", key);
}

/// The control that starts here.
pub fn starts(i: &Inline) -> Option<&Element> {
    match i {
        Inline::Raw { xml } if xml.is(ns::W, "sdt") && key(xml).is_some() => Some(xml),
        _ => None,
    }
}

/// The key of the control that ends here.
pub fn ends(i: &Inline) -> Option<&str> {
    match i {
        Inline::Raw { xml } if xml.is(ns::W, "sdtEnd") => key(xml),
        _ => None,
    }
}

/// The two marks of a control in a line. `el` has its key and nothing in it.
pub fn marks(el: Element) -> [Inline; 2] {
    let mut end = Element::new(ns::W, "sdtEnd");
    set_key(&mut end, key(&el).unwrap_or_default());
    [Inline::Raw { xml: el }, Inline::Raw { xml: end }]
}

/// Whether some markup is one of the marks.
pub fn is_mark(xml: &Element) -> bool {
    xml.in_ns(ns::W) && matches!(&*xml.local, "sdt" | "sdtEnd") && key(xml).is_some()
}

fn noted(b: &Block) -> Option<&Element> {
    match b {
        Block::Paragraph(p) => p.origin.get(),
        Block::Table(t) => t.origin.get(),
        Block::Raw { xml, .. } => Some(xml),
    }
}

/// The controls a block is in, the outermost first.
pub fn held(b: &Block) -> impl Iterator<Item = &Element> {
    noted(b).and_then(|o| o.child(OWN, "in")).into_iter().flat_map(Element::elements)
}

/// The controls around a cell, the outermost first.
pub fn around(cell: &Cell) -> impl Iterator<Item = &Element> {
    cell.origin.get().and_then(|o| o.child(OWN, "in")).into_iter().flat_map(Element::elements)
}

/// Says which controls are around a cell.
pub fn put_around(cell: &mut Cell, controls: Vec<Element>) {
    let own = cell.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tc"));
    cell.origin = Origin::new(noting(own, controls));
}

fn noting(mut own: Element, controls: Vec<Element>) -> Element {
    bare(&mut own);
    if !controls.is_empty() {
        let mut held = Element::new(OWN, "in");
        held.children = controls.into_iter().map(Node::Element).collect();
        own.push(held);
    }
    own
}

/// Says which controls a block is in.
pub fn hold(b: &mut Block, controls: Vec<Element>) {
    let own = match b {
        Block::Paragraph(p) => p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p")),
        // (A table that isn't from a Word file is written from this.)
        Block::Table(t) => t.origin.get().cloned().unwrap_or_else(super::plain_table),
        Block::Raw { xml, .. } => std::mem::replace(xml, Element::new(ns::W, "")),
    };
    let own = noting(own, controls);
    match b {
        Block::Paragraph(p) => p.origin = Origin::new(own),
        Block::Table(t) => t.origin = Origin::new(own),
        Block::Raw { xml, .. } => *xml = own,
    }
}

/// What's in a control or a `w:customXml`, unless it's kept whole.
pub(super) fn opened(e: &Element, inline: bool) -> Option<&Element> {
    if e.is(ns::W, "customXml") && !inline {
        return Some(e);
    }
    let content = e.is(ns::W, "sdt").then(|| e.child(ns::W, "sdtContent")).flatten()?;
    let Some(pr) = e.child(ns::W, "sdtPr") else { return Some(content) };
    let named =
        |local: &str, path: &[&str]| pr.path(ns::W, path).and_then(|g| g.attr_ns(ns::W, "val")).is_some_and(|v| v.starts_with(local));
    // What's made from the rest of the document is changed as a whole, by code of its own.
    let made = ["citation", "bibliography", "equation"].iter().any(|k| pr.child(ns::W, k).is_some())
        || ["Table of Contents", "Bibliographies", "Watermarks"].iter().any(|g| named(g, &["docPartObj", "docPartGallery"]))
        || named(LATEX, &["tag"])
        || content.elements().any(|c| c.in_ns(ns::M));
    (!made).then_some(content)
}

/// Whether there's a paragraph or a table in some blocks' markup, for a control to be around.
pub(super) fn has_text(parent: &Element) -> bool {
    parent.elements().any(|e| e.is(ns::W, "p") || e.is(ns::W, "tbl") || opened(e, false).is_some_and(has_text))
}

/// `e` without what's in it, under a key of its own.
pub(super) fn shell(e: &Element, content: &Element, key: &str) -> Element {
    let mut out = Element { children: Vec::new(), ..e.clone() };
    let own = |c: &&Element| if e.local == "sdt" { !c.is(ns::W, "sdtContent") } else { c.is(ns::W, "customXmlPr") };
    out.children = e.elements().filter(own).map(|c| Node::Element(c.clone())).collect();
    set_key(&mut out, key);
    note_text(&mut out, content);
    out
}

/// Notes what a control says, where saving has to know whether that's still so.
fn note_text(shell: &mut Element, content: &Element) {
    let Some(pr) = shell.child(ns::W, "sdtPr") else { return };
    let told = [(ns::W, "dataBinding"), (W15, "dataBinding"), (ns::W, "showingPlcHdr")];
    if told.iter().any(|(n, k)| pr.child(n, k).is_some()) {
        shell.set_attr(OWN, "says", said(content));
    }
}

fn said(content: &Element) -> String {
    let mut h = std::hash::DefaultHasher::new();
    super::slots::text(content).hash(&mut h);
    format!("{:x}", h.finish())
}

/// What's read of a row whose cells can be in a control each: the row without those, and the ones each of its cells
/// is in, the outermost first.
pub(super) fn lift<'a>(tr: &'a Element, doc: &mut Document) -> (std::borrow::Cow<'a, Element>, Vec<Vec<Element>>) {
    fn cell(e: &Element) -> Option<&Element> {
        let content = opened(e, false).filter(|_| e.local == "sdt")?;
        let mut inside = content.elements();
        let only = inside.next().filter(|_| inside.next().is_none())?;
        if only.is(ns::W, "tc") {
            Some(only)
        } else {
            cell(only)
        }
    }
    if !tr.elements().any(|e| cell(e).is_some()) {
        return (std::borrow::Cow::Borrowed(tr), Vec::new());
    }
    let mut out = Element { children: Vec::new(), ..tr.clone() };
    let mut around = Vec::new();
    for n in &tr.children {
        let Node::Element(e) = n else {
            out.children.push(n.clone());
            continue;
        };
        let Some(tc) = cell(e) else {
            around.extend(super::slots::find_in(e, "tc").iter().map(|_| Vec::new()));
            out.children.push(n.clone());
            continue;
        };
        let (mut at, mut shells) = (e, Vec::new());
        while !at.is(ns::W, "tc") {
            let content = opened(at, false).unwrap();
            shells.push(shell(at, content, &new_key(doc)));
            at = content.elements().next().unwrap();
        }
        around.push(shells);
        out.children.push(Node::Element(tc.clone()));
    }
    (std::borrow::Cow::Owned(out), around)
}

/// `shell` as the file has it, around `content`.
pub(super) fn close(shell: &Element, content: Vec<Element>, inline: bool) -> Vec<Element> {
    let mut inside = Element::new(ns::W, "sdtContent");
    inside.children = content.into_iter().map(Node::Element).collect();
    // A control around blocks that lost them all goes. Marks that reach outside it stay, such as a bookmark's.
    if !inline && !has_text(&inside) && super::slots::find(&inside, "tc").is_empty() {
        return inside.children.into_iter().filter_map(|n| if let Node::Element(e) = n { Some(e) } else { None }).collect();
    }
    let mut out = shell.clone();
    // Word would put what a control's content is copied from back over an edit when it opens the file, or take the
    // edit for the control's placeholder.
    let changed = out.attr_ns(OWN, "says").is_some_and(|was| was != said(&inside));
    out.attrs.retain(|a| a.ns.as_deref() != Some(OWN) && !(a.is_ns_decl() && a.value == OWN));
    if changed {
        super::slots::unbind(&mut out);
    }
    if out.local == "sdt" {
        out.push(inside);
    } else {
        out.children.append(&mut inside.children);
    }
    vec![out]
}

/// Takes what's noted on a block or a cell out of its markup.
pub fn bare(el: &mut Element) {
    el.remove_children(OWN, "in");
}

/// Lets go of what a control's content is copied from, which Word would put back over what's in it now.
pub fn unbind(control: &mut Element) {
    if let Some(pr) = control.child_mut(ns::W, "sdtPr") {
        pr.remove_children(ns::W, "dataBinding");
        pr.remove_children(W15, "dataBinding");
    }
}

/// Notes what a control says now, once that was changed along with it.
pub fn says(shell: &mut Element, content: &Element) {
    shell.remove_attr(OWN, "says");
    note_text(shell, content);
}

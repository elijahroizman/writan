//! A table's rows and cells among the markup the model doesn't read. A row or cell can sit
//! inside content controls (`w:sdt/w:sdtContent`) or `w:customXml`. The model reads through
//! those; the shell kept with the table or row has an empty slot where each one was, so saving
//! puts it back inside its own control, whatever was added or deleted around it.

use std::collections::HashMap;

use crate::model::Origin;
use crate::xml::{ns, Element, Node};

/// Which slot a row or cell came from, kept on both. Never saved.
const SLOT: &str = "writan-slot";
/// A hash of the text that was in a slot.
const TEXT: &str = "writan-text";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";

/// The element holding what `e` wraps, if it wraps rows or cells.
fn content(e: &Element) -> Option<&Element> {
    match e.local.as_str() {
        "sdt" if e.in_ns(ns::W) => e.child(ns::W, "sdtContent"),
        "customXml" if e.in_ns(ns::W) => Some(e),
        _ => None,
    }
}

/// The rows of a table or the cells of a row, inside content controls or not.
pub(super) fn find<'a>(parent: &'a Element, local: &str) -> Vec<&'a Element> {
    fn walk<'a>(parent: &'a Element, local: &str, out: &mut Vec<&'a Element>) {
        for e in parent.elements() {
            if e.is(ns::W, local) {
                out.push(e);
            } else if let Some(inner) = content(e) {
                walk(inner, local, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(parent, local, &mut out);
    out
}

/// `el` with an empty slot for each row or cell, and the names the slots go by: none when nothing
/// is in a control, since then their order says enough. `scope` keeps the names of a table's rows
/// apart, so a cell moved to another row isn't taken for one of its own.
pub(super) fn shell(el: &Element, local: &str, scope: &str) -> (Origin, Vec<String>) {
    fn copy(el: &Element, local: &str, name: &mut dyn FnMut(&Element) -> Element) -> Element {
        let mut out = Element {
            prefix: el.prefix.clone(),
            local: el.local.clone(),
            ns: el.ns.clone(),
            attrs: el.attrs.clone(),
            children: Vec::new(),
        };
        for n in &el.children {
            out.children.push(match n {
                Node::Text(t) if t.trim().is_empty() => continue,
                Node::Element(e) if e.is(ns::W, local) => Node::Element(name(e)),
                Node::Element(e) if e.is(ns::W, "sdtContent") || content(e).is_some() => Node::Element(copy(e, local, name)),
                n => n.clone(),
            });
        }
        out
    }
    let plain = el.children_named(ns::W, local).count() == find(el, local).len();
    let mut names = Vec::new();
    let shell = copy(el, local, &mut |e| {
        let slot = Element::new(ns::W, local);
        if plain {
            return slot;
        }
        names.push(format!("{scope}{}", names.len()));
        slot.with_attr("", SLOT, names.last().unwrap()).with_attr("", TEXT, text_hash(e).to_string())
    });
    (Origin::new(shell), names)
}

/// Notes which slot a row's or cell's own shell belongs in.
pub(super) fn name(origin: Origin, slot: Option<&String>) -> Origin {
    match (origin.get(), slot) {
        (Some(o), Some(slot)) => Origin::new(o.clone().with_attr("", SLOT, slot)),
        _ => origin,
    }
}

fn text_hash(el: &Element) -> u64 {
    fn walk(el: &Element, h: &mut u64) {
        if el.is(ns::W, "t") {
            for b in el.text().bytes() {
                *h = (*h ^ b as u64).wrapping_mul(0x100_0000_01b3);
            }
            return;
        }
        el.elements().for_each(|e| walk(e, h));
    }
    let mut h = 0xcbf2_9ce4_8422_2325;
    walk(el, &mut h);
    h
}

/// Puts a table's rows or a row's cells back in its shell. Each goes in the slot it came from. A
/// new one goes next to the one before it, inside a control only if that control goes on after it.
/// A control left empty goes too.
pub(super) fn fill(parent: &mut Element, local: &str, children: Vec<Element>) {
    let mut slots = Vec::new();
    collect(parent, local, &mut Vec::new(), &mut vec![true], &mut slots);
    if slots.iter().all(|s| s.name.is_empty()) {
        return fill_in_order(parent, local, children);
    }
    let mut fill = Fill { local, kept: HashMap::new(), after: HashMap::new() };
    let mut before = Vec::new();
    // What's been placed so far is all in slots before this one.
    let mut next = 0;
    let mut new: Vec<Element> = Vec::new();
    for mut child in children {
        let from = child.remove_attr("", SLOT);
        let at = from.and_then(|name| slots[next..].iter().position(|s| s.name == name)).map(|i| next + i);
        let Some(at) = at else {
            new.push(child);
            continue;
        };
        let last = slots[..next].iter().rev().find(|s| fill.kept.contains_key(&s.path));
        match last {
            Some(last) => fill.place(last, Some(&slots[at]), std::mem::take(&mut new)),
            None => before = std::mem::take(&mut new),
        }
        let changed = text_hash(&child).to_string() != slots[at].text;
        fill.kept.insert(slots[at].path.clone(), (child, changed));
        next = at + 1;
    }
    match slots[..next].iter().rev().find(|s| fill.kept.contains_key(&s.path)) {
        Some(last) => fill.place(last, None, new),
        None => before = new,
    }
    // What comes before every slot goes in front of the first, outside its controls.
    let first = slots[0].path[0];
    let old = std::mem::take(&mut parent.children);
    let (rest, _) = fill.rebuild(old, &mut Vec::new(), &mut |i| if i == first { std::mem::take(&mut before) } else { Vec::new() });
    parent.children = rest;
}

struct Slot {
    name: String,
    text: String,
    /// Where it is: its index in each element down from the parent, control and content apart.
    path: Vec<usize>,
    /// For the parent and each element on the way, whether new rows or cells can go straight in it.
    open: Vec<bool>,
}

/// Every slot in `parent`, in order. `path` and `open` are those of `parent` itself.
fn collect(parent: &Element, local: &str, path: &mut Vec<usize>, open: &mut Vec<bool>, out: &mut Vec<Slot>) {
    for (i, n) in parent.children.iter().enumerate() {
        let Node::Element(e) = n else { continue };
        path.push(i);
        if e.is(ns::W, local) {
            let attr = |k: &str| e.attr(k).unwrap_or("").to_string();
            out.push(Slot { name: attr(SLOT), text: attr(TEXT), path: path.clone(), open: open.clone() });
        } else if e.is(ns::W, "sdtContent") || content(e).is_some() {
            // A repeating section holds its items, not rows, and a control holds its content.
            let section = parent.child(ns::W, "sdtPr").is_some_and(|p| p.child(W15, "repeatingSection").is_some());
            open.push(!e.is(ns::W, "sdt") && !section);
            collect(e, local, path, open, out);
            open.pop();
        }
        path.pop();
    }
}

struct Fill<'a> {
    local: &'a str,
    /// What goes in each slot, by its path, and whether its text changed.
    kept: HashMap<Vec<usize>, (Element, bool)>,
    /// What goes after a slot, or after the control it's in.
    after: HashMap<Vec<usize>, Vec<Element>>,
}

impl Fill<'_> {
    /// Places new rows or cells between two slots.
    fn place(&mut self, last: &Slot, next: Option<&Slot>, new: Vec<Element>) {
        if new.is_empty() {
            return;
        }
        let shared = next.map_or(0, |n| last.path.iter().zip(&n.path).take_while(|(a, b)| a == b).count());
        let depth = if last.open.get(shared) == Some(&true) { shared } else { last.path.len() - 1 };
        self.after.entry(last.path[..=depth].to_vec()).or_default().extend(new);
    }

    /// The children of an element of the shell with the slots filled, and what came of the slots.
    fn rebuild(&mut self, old: Vec<Node>, path: &mut Vec<usize>, before: &mut dyn FnMut(usize) -> Vec<Element>) -> (Vec<Node>, Came) {
        let mut out = Vec::with_capacity(old.len());
        let mut came = Came::default();
        for (i, node) in old.into_iter().enumerate() {
            if path.is_empty() {
                out.extend(before(i).into_iter().map(Node::Element));
            }
            path.push(i);
            match node {
                Node::Element(e) if e.is(ns::W, self.local) => {
                    came.slots = true;
                    match self.kept.remove(path) {
                        Some((e, changed)) => {
                            came.kept = true;
                            came.changed |= changed;
                            out.push(Node::Element(e));
                        }
                        None => came.changed = true,
                    }
                }
                Node::Element(mut e) if e.is(ns::W, "sdtContent") || content(&e).is_some() => {
                    let (children, inner) = self.rebuild(std::mem::take(&mut e.children), path, before);
                    e.children = children;
                    came.slots |= inner.slots;
                    came.kept |= inner.kept;
                    came.changed |= inner.changed;
                    if !inner.slots || inner.kept || e.is(ns::W, "sdtContent") {
                        if inner.changed {
                            unbind(&mut e);
                        }
                        out.push(Node::Element(e));
                    } else {
                        // Nothing left in it: only marks that reach outside it stay, such as a bookmark's.
                        let inside = if e.is(ns::W, "sdt") { e.child_mut(ns::W, "sdtContent") } else { Some(&mut e) };
                        let rest = inside.map(|c| std::mem::take(&mut c.children)).unwrap_or_default();
                        out.extend(rest.into_iter().filter(|n| !matches!(n, Node::Element(e) if e.local.ends_with("Pr"))));
                    }
                }
                node => out.push(node),
            }
            if let Some(new) = self.after.remove(path) {
                came.changed = true;
                out.extend(new.into_iter().map(Node::Element));
            }
            path.pop();
        }
        (out, came)
    }
}

/// What came of the slots inside an element: whether it had any, kept any, or any changed.
#[derive(Default)]
struct Came {
    slots: bool,
    kept: bool,
    changed: bool,
}

/// Lets go of what a control's content is copied from. Word would put that back over the edit when
/// it opens the file, or take the edit for the control's prompt.
fn unbind(control: &mut Element) {
    if let Some(pr) = control.child_mut(ns::W, "sdtPr") {
        pr.remove_children(ns::W, "dataBinding");
        pr.remove_children(W15, "dataBinding");
        pr.remove_children(ns::W, "showingPlcHdr");
    }
}

/// Fills slots that are all straight in `parent`, in order. Removed model children drop their
/// slots; added ones follow the last slot, before any trailing raw XML.
fn fill_in_order(parent: &mut Element, local: &str, children: Vec<Element>) {
    let last = parent.children.iter().rposition(|n| matches!(n, Node::Element(e) if e.is(ns::W, local)));
    let mut children = children.into_iter().map(|mut child| {
        // From another table, where it was in a control.
        child.remove_attr("", SLOT);
        child
    });
    let old = std::mem::take(&mut parent.children);
    for (i, node) in old.into_iter().enumerate() {
        if matches!(&node, Node::Element(e) if e.is(ns::W, local)) {
            if let Some(child) = children.next() {
                parent.push(child);
            }
        } else {
            parent.children.push(node);
        }
        if last == Some(i) {
            parent.children.extend(children.by_ref().map(Node::Element));
        }
    }
    parent.children.extend(children.map(Node::Element));
}

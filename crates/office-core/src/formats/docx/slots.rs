//! A table's rows and cells among the markup the model doesn't read. A row or cell can sit
//! inside content controls (`w:sdt/w:sdtContent`) or `w:customXml`. The model reads through
//! those; the shell kept with the table or row has an empty slot where each one was, so saving
//! puts it back inside its own control, whatever was added or deleted around it.

use std::collections::HashMap;

use crate::model::Origin;
use crate::xml::{ns, Element, Node};

/// Which slot a row or cell came from, kept on both. Never saved.
const SLOT: &str = "writan-slot";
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

/// [`find`] for `e` itself and what's in it.
pub(super) fn find_in<'a>(e: &'a Element, local: &str) -> Vec<&'a Element> {
    if e.is(ns::W, local) {
        vec![e]
    } else {
        content(e).map(|inner| find(inner, local)).unwrap_or_default()
    }
}

/// `el` with a slot for each row or cell, and the names the slots go by: none when nothing is in a
/// control, since then their order says enough. A slot in a control keeps what was in it, and the
/// rest are empty. `scope` keeps the names of a table's rows
/// apart, so a cell moved to another row isn't taken for one of its own.
pub(super) fn shell(el: &Element, local: &str, scope: &str) -> (Origin, Vec<String>) {
    fn copy(el: &Element, local: &str, inside: bool, name: &mut dyn FnMut(&Element, bool) -> Element) -> Element {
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
                Node::Element(e) if e.is(ns::W, local) => Node::Element(name(e, inside)),
                Node::Element(e) if e.is(ns::W, "sdtContent") || content(e).is_some() => Node::Element(copy(e, local, true, name)),
                n => n.clone(),
            });
        }
        out
    }
    let plain = el.children_named(ns::W, local).count() == find(el, local).len();
    let mut names = Vec::new();
    let shell = copy(el, local, false, &mut |e, inside| {
        let slot = if inside { e.clone() } else { Element::new(ns::W, local) };
        if plain {
            return slot;
        }
        names.push(format!("{scope}{}", names.len()));
        slot.with_attr("", SLOT, names.last().unwrap())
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

/// Puts something around a row or cell that goes in a slot, which that then goes in.
pub(super) fn wrap(mut el: Element, around: impl FnOnce(Element) -> Element) -> Element {
    let slot = el.remove_attr("", SLOT);
    let mut out = around(el);
    if let Some(slot) = slot {
        out.set_attr("", SLOT, slot);
    }
    out
}

/// What `el` says: its text, with a mark for each paragraph, tab and line break.
pub(super) fn text(el: &Element) -> String {
    fn walk(el: &Element, out: &mut String) {
        match el.local.as_str() {
            name if name.ends_with("Pr") => return,
            "t" => return out.push_str(&el.text()),
            "p" => out.push('\r'),
            "tab" => out.push('\t'),
            "br" | "cr" => out.push('\n'),
            _ => {}
        }
        el.elements().for_each(|e| walk(e, out));
    }
    let mut out = String::new();
    walk(el, &mut out);
    out
}

/// `el` as saving leaves it when nothing in it changed: each run says which tracked changes it's in,
/// by what the model reads of them, and paragraphs have no ids.
fn plain(el: &Element) -> Element {
    fn copy(el: &Element, marks: &str) -> Element {
        let mut out = Element { prefix: None, local: el.local.clone(), ns: el.ns.clone(), attrs: Vec::new(), children: Vec::new() };
        out.attrs = el.attrs.iter().filter(|a| !a.is_ns_decl() && a.ns.as_deref() != Some(ns::W14)).cloned().collect();
        if !marks.is_empty() {
            out.set_attr("", "marks", marks);
        }
        fill(&el.children, "", &mut out);
        out
    }
    fn fill(children: &[Node], marks: &str, out: &mut Element) {
        for n in children {
            match n {
                Node::Text(t) if t.trim().is_empty() && !out.is(ns::W, "t") => {}
                Node::Element(e) if e.is(ns::W, "ins") || e.is(ns::W, "del") => {
                    let read = ["id", "author", "date"].map(|k| e.attr_ns(ns::W, k).unwrap_or(""));
                    fill(&e.children, &format!("{marks}{}{read:?}", e.local), out);
                }
                // A run or cell properties with nothing in them come and go.
                Node::Element(e) if e.is(ns::W, "tcPr") && e.elements().next().is_none() => {}
                Node::Element(e) if e.is(ns::W, "r") && e.elements().all(|c| c.is(ns::W, "rPr")) => {}
                Node::Element(e) => out.children.push(Node::Element(copy(e, marks))),
                n => out.children.push(n.clone()),
            }
        }
    }
    copy(el, "")
}

/// `saved`, or when nothing in it changed, the `original` it was read from, which has what the model
/// doesn't read. Its paragraphs get the ids they have now.
fn unchanged_or(mut original: Element, saved: Element) -> Element {
    fn ids<'a>(el: &'a Element, out: &mut Vec<&'a Element>) {
        if el.is(ns::W, "p") {
            out.push(el);
        }
        el.elements().for_each(|e| ids(e, out));
    }
    fn set<'a>(el: &mut Element, from: &mut impl Iterator<Item = &'a Element>) {
        if let Some(p) = el.is(ns::W, "p").then(|| from.next()).flatten() {
            el.attrs = p.attrs.clone();
        }
        el.elements_mut().for_each(|e| set(e, from));
    }
    if plain(&original) != plain(&saved) {
        return saved;
    }
    let mut now = Vec::new();
    ids(&saved, &mut now);
    set(&mut original, &mut now.into_iter());
    original
}

/// Puts the controls round a table's rows or a row's cells in the order those are in now. Says where
/// the first one in `el` goes, and whether any moved.
fn arrange(el: &mut Element, local: &str, order: &HashMap<String, usize>) -> (Option<usize>, bool) {
    let mut moved = false;
    let mut at = Vec::new();
    for (i, n) in el.children.iter_mut().enumerate() {
        let Node::Element(e) = n else { continue };
        let to = if e.is(ns::W, local) {
            e.attr(SLOT).and_then(|name| order.get(name).copied())
        } else if e.is(ns::W, "sdtContent") || content(e).is_some() {
            let (to, inner) = arrange(e, local, order);
            if inner {
                unbind(e);
            }
            moved |= inner;
            to
        } else {
            None
        };
        at.extend(to.map(|to| (to, i)));
    }
    let first = at.iter().map(|(to, _)| *to).min();
    if !at.is_sorted() {
        moved = true;
        let places: Vec<usize> = at.iter().map(|(_, i)| *i).collect();
        crate::sort::sort_by(&mut at, Ord::cmp);
        let nodes: Vec<Node> = at.iter().map(|(_, i)| el.children[*i].clone()).collect();
        places.into_iter().zip(nodes).for_each(|(i, n)| el.children[i] = n);
    }
    (first, moved)
}

/// Puts a table's rows or a row's cells back in its shell. Each goes in the slot it came from, whose
/// controls move with it. (A cell taken out from between two others in one control leaves it.) A
/// new one goes next to the one before it, inside a control only if that control goes on after it.
/// A control left empty goes too.
pub(super) fn fill(parent: &mut Element, local: &str, children: Vec<Element>) {
    let mut order = HashMap::new();
    for (i, c) in children.iter().enumerate() {
        if let Some(name) = c.attr(SLOT) {
            order.entry(name.to_string()).or_insert(i);
        }
    }
    arrange(parent, local, &order);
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
        fill.kept.insert(slots[at].path.clone(), child);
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
            out.push(Slot { name: e.attr(SLOT).unwrap_or("").to_string(), path: path.clone(), open: open.clone() });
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
    /// What goes in each slot, by its path.
    kept: HashMap<Vec<usize>, Element>,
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
                Node::Element(mut slot) if slot.is(ns::W, self.local) => {
                    came.slots = true;
                    match self.kept.remove(path) {
                        Some(e) => {
                            slot.remove_attr("", SLOT);
                            came.kept = true;
                            came.changed |= text(&slot) != text(&e);
                            out.push(Node::Element(if path.len() > 1 { unchanged_or(slot, e) } else { e }));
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
pub(super) fn unbind(control: &mut Element) {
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

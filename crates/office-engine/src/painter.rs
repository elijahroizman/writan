//! What the format painters of Word and PowerPoint share. Text looks as it does because of what it
//! says itself and what it inherits: a style in Word, a layout and a master in PowerPoint. Painted
//! where it inherits something else, it has to say the difference. Both are markup, so a property the
//! model doesn't know goes along like any other.

use office_core::model::Block;
use office_core::xml::{parse_element, Element, Node};

use crate::pos::{self, Path, Pos};
use crate::text;

/// How one kind of properties element is put together.
pub struct Kind<'a> {
    /// Its children in schema order, those that exclude each other in one slot.
    pub order: &'a [&'a [&'a str]],
    /// What says that an attribute's or a child's property is off, where it's inherited and shouldn't
    /// be. `None` for one that can't be turned off, or doesn't matter.
    pub off_attr: fn(&str) -> Option<&'static str>,
    pub off_child: fn(&str) -> Option<Element>,
}

/// `own` with what it takes for text that inherits `there` to look as it does where it inherits
/// `here`. What's the same in both stays inherited, so a change to a style still reaches it.
pub fn settle(own: &Element, here: &Element, there: &Element, kind: &Kind) -> Element {
    let mut out = own.clone();
    let attrs = here.attrs.iter().chain(&there.attrs).filter(|a| a.ns.is_none() && !a.is_ns_decl());
    for a in attrs {
        if own.attr(&a.local).is_some() || here.attr(&a.local) == there.attr(&a.local) {
            continue;
        }
        if let Some(v) = here.attr(&a.local).or_else(|| (kind.off_attr)(&a.local)) {
            out.set_attr("", &a.local, v);
        }
    }
    for slot in kind.order {
        let in_slot = |e: &&Element| slot.contains(&e.local.as_str());
        let (from, over) = (here.elements().find(in_slot), there.elements().find(in_slot));
        let same = match (from, over) {
            (Some(a), Some(b)) => a.same_content(b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if same || own.elements().any(|e| in_slot(&e)) {
            continue;
        }
        if let Some(e) = from.cloned().or_else(|| (kind.off_child)(&over?.local)) {
            out.place(e, kind.order);
        }
    }
    out
}

/// Puts the children of `from` named in `names` in `el`, in place of its own: what stays as it was
/// where a format is painted.
pub fn keep(el: &mut Element, from: Option<&Element>, names: &[&str], order: &[&[&str]]) {
    el.children.retain(|n| !matches!(n, Node::Element(e) if names.contains(&e.local.as_str())));
    for e in from.into_iter().flat_map(Element::elements).filter(|e| names.contains(&e.local.as_str())) {
        el.place(e.clone(), order);
    }
}

/// Reads markup copied as text, without the namespaces it had to declare on its own.
pub fn read(xml: &str) -> Option<Element> {
    let mut el = parse_element(xml).ok()?;
    el.attrs.retain(|a| !a.is_ns_decl());
    Some(el)
}

/// Whether a selection has all of the cells it's in.
pub fn whole_cells(blocks: &[Block], from: &Pos, to: &Pos) -> bool {
    let (a, b) = (from.path.cell(), to.path.cell());
    let end = |p: &Pos| pos::para(blocks, &p.path).is_some_and(|x| p.offset == text::len(x));
    let inside = |other: Option<Path>, p: &Pos| other.is_some_and(|o| o.cell() == p.path.cell());
    a.is_some()
        && (a != b
            || from.offset == 0
                && end(to)
                && !inside(pos::prev_para(blocks, &from.path), from)
                && !inside(pos::next_para(blocks, &to.path), to))
}

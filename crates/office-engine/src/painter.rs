//! What the format painters of Word and PowerPoint share. Text looks as it does because of what it
//! says itself and what it inherits: a style in Word, a layout and a master in PowerPoint. Painted
//! where it inherits something else, it has to say the difference. Both are markup, so a property the
//! model doesn't know goes along like any other.

use office_core::drawing::shape::{LN, SP_PR};
use office_core::drawing::Theme;
use office_core::formats::common::names_parts;
use office_core::model::Block;
use office_core::xml::{ns, parse_element, Element, Node};
use serde_json::{json, Value};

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
    fn bare(el: &mut Element) {
        el.attrs.retain(|a| !a.is_ns_decl());
        el.elements_mut().for_each(bare);
    }
    let mut el = parse_element(xml).ok()?;
    bare(&mut el);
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

/// Takes away the children that name pictures or other parts, which another document doesn't have.
pub fn drop_parts(el: &mut Element) {
    el.elements_mut().filter(|e| e.is(ns::A, "ln")).for_each(drop_parts);
    el.children.retain(|n| !matches!(n, Node::Element(e) if names_parts(e)));
}

/// A shape's place and outline are its own.
const SHAPE_KEEPS: &[&str] = &["xfrm", "custGeom", "prstGeom", "extLst"];
/// What a line or a picture has of a shape's look.
const OUTLINE: &[&str] = &["ln", "effectLst", "effectDag"];

/// Puts `color` where a theme's look has the color it's given (`phClr`), changed as it says there.
fn recolor(el: &mut Element, color: &Element) {
    if el.is(ns::A, "schemeClr") && el.attr("val") == Some("phClr") {
        let changes = std::mem::take(&mut el.children);
        *el = color.clone();
        el.children.extend(changes);
        return;
    }
    el.elements_mut().for_each(|e| recolor(e, color));
}

/// How a shape looks: its `spPr`, without its place and outline, and its `style`.
pub struct ShapeLook {
    pub props: Element,
    pub style: Option<Element>,
    /// It's a line or a picture, which only an outline and effects are copied from.
    pub outline: bool,
}

impl ShapeLook {
    pub fn of(el: &Element, outline: bool) -> Option<ShapeLook> {
        let mut props = el.child_local("spPr")?.clone();
        props.clear(ns::A, SHAPE_KEEPS);
        // How much of a color picture shows (`bwMode`) is about printing.
        props.attrs.clear();
        Some(ShapeLook { props, style: el.child_local("style").cloned(), outline })
    }

    pub fn to_json(&self) -> Value {
        json!({ "props": self.props.to_xml_string(), "style": self.style.as_ref().map(Element::to_xml_string), "outline": self.outline })
    }

    /// Reads one from what [`ShapeLook::to_json`] makes, each piece of markup through `read`.
    pub fn read(look: &Value, read: &dyn Fn(&Value) -> Option<Element>) -> Option<ShapeLook> {
        Some(ShapeLook { props: read(&look["props"])?, style: read(&look["style"]), outline: look["outline"] == true })
    }

    /// The line and effects with what its style takes from the theme written out, for a picture in Word, which
    /// can't have a style.
    pub fn spelled_out(&self, theme: &Theme) -> ShapeLook {
        let mut props = self.props.clone();
        let named = |reference: &str, list: &str| {
            let reference = self.style.as_ref()?.child(ns::A, reference)?;
            let i = reference.attr("idx")?.parse::<usize>().ok()?.checked_sub(1)?;
            let mut look = theme.format_scheme.as_ref()?.child(ns::A, list)?.elements().nth(i)?.clone();
            if let Some(color) = reference.elements().next() {
                recolor(&mut look, color);
            }
            Some(look)
        };
        if let Some(mut ln) = named("lnRef", "lnStyleLst") {
            if let Some(own) = props.child(ns::A, "ln") {
                own.attrs.iter().filter(|a| !a.is_ns_decl()).for_each(|a| ln.set_attr("", &a.local, &a.value));
                own.elements().for_each(|e| ln.place(e.clone(), LN));
            }
            props.place(ln, SP_PR);
        }
        if !props.elements().any(|e| matches!(e.local.as_str(), "effectLst" | "effectDag")) {
            if let Some(e) = named("effectRef", "effectStyleLst").and_then(|s| s.child(ns::A, "effectLst").cloned()) {
                props.place(e, SP_PR);
            }
        }
        ShapeLook { props, style: None, outline: self.outline }
    }

    /// Gives a shape this look. `outline`: it's a line or a picture. `order` is its children's.
    pub fn paint(&self, el: &mut Element, outline: bool, order: &[&[&str]]) {
        let outline = outline || self.outline;
        let Some(own) = el.elements_mut().find(|e| e.local == "spPr") else { return };
        let takes = |e: &Element| !SHAPE_KEEPS.contains(&e.local.as_str()) && (!outline || OUTLINE.contains(&e.local.as_str()));
        own.children.retain(|n| !matches!(n, Node::Element(e) if takes(e)));
        for e in self.props.elements().filter(|e| takes(e)) {
            own.place(e.clone(), SP_PR);
        }
        // What the shape would have of its own style or its layout, where the copied one has nothing.
        let none = |own: &mut Element, names: &[&str], off: Element| {
            if !own.elements().any(|e| names.contains(&e.local.as_str())) {
                own.place(off, SP_PR);
            }
        };
        let no_fill = || Element::new(ns::A, "noFill");
        if self.style.is_none() {
            if !outline {
                none(own, SP_PR[2], no_fill());
            }
            none(own, &["ln"], Element::new(ns::A, "ln").with_child(no_fill()));
            none(own, &["effectLst", "effectDag"], Element::new(ns::A, "effectLst"));
        }
        let Some(style) = &self.style else { return };
        // A line's and a shape's style each say how the other would be filled.
        let mut style = style.clone();
        if outline {
            let mut mixed = el.child_local("style").cloned().unwrap_or_else(|| style.clone());
            for name in ["lnRef", "effectRef"] {
                if let Some(e) = style.child(ns::A, name) {
                    mixed.place(e.clone(), &[&["lnRef"], &["fillRef"], &["effectRef"], &["fontRef"]]);
                }
            }
            style = mixed;
        }
        el.place(style, order);
    }
}

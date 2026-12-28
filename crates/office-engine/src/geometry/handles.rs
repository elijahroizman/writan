//! The handles that change a shape's adjustments: how round a corner is, how long an arrow's head. A handle
//! names the adjustments it changes, with the least and the most each can be, and where it is. Dragging one
//! needs that the other way around, from where it's dragged to the adjustments, so [`drag`] searches for the
//! ones that put it nearest.

use super::*;

/// What a handle changes, one adjustment or two, and its point.
struct Handle {
    /// An adjustment's place among the guides, its least and its most.
    changes: Vec<(usize, Operand, Operand)>,
    at: [Operand; 2],
}

/// A shape's outline as its `a:prstGeom` or `a:custGeom` says it, with its adjustments.
pub fn of(geometry: &Element, w: f64, h: f64) -> Option<Geometry> {
    if geometry.local.as_str() == "custGeom" {
        return custom(geometry, w, h);
    }
    preset(geometry.attr("prst")?, w, h, &adjustments(geometry))
}

/// The adjustments a geometry sets, as [`preset`] takes them.
pub(super) fn adjustments(geometry: &Element) -> Vec<(String, String)> {
    let set = |g: &Element| Some((g.attr("name")?.to_string(), g.attr("fmla")?.to_string()));
    geometry.child(ns::A, "avLst").map(|list| list.children_named(ns::A, "gd").filter_map(set).collect()).unwrap_or_default()
}

/// Every adjustment of a geometry and what it comes to, in a box `w` by `h` pixels.
pub fn adjusted(geometry: &Element, w: f64, h: f64) -> Vec<(String, f64)> {
    with(geometry, |def, _| {
        let values = def.with_values(w, h, &adjustments(geometry), |v, _, _| Some(v[..def.adjustments].to_vec()))?;
        Some(def.guides.iter().map(|g| g.name.clone()).zip(values).collect())
    })
    .unwrap_or_default()
}

/// Where a geometry's handles are, in pixels in a box `w` by `h`.
pub fn handles(geometry: &Element, w: f64, h: f64) -> Vec<(f64, f64)> {
    with(geometry, |def, handles| {
        def.with_values(w, h, &adjustments(geometry), |v, w, h| Some(handles.iter().map(|a| a.point(v, w, h)).collect()))
    })
    .unwrap_or_default()
}

/// All of a geometry's adjustments with handle `index` dragged as near to a point as it goes.
pub fn drag(geometry: &Element, w: f64, h: f64, index: usize, to: (f64, f64)) -> Option<Vec<(String, f64)>> {
    with(geometry, |def, handles| {
        let handle = handles.get(index)?;
        let mut values = def.with_values(w, h, &adjustments(geometry), |v, _, _| Some(v.to_vec()))?;
        let (ew, eh) = (w * EMU_PER_PX, h * EMU_PER_PX);
        // Where one of a pair goes can depend on the other.
        for _ in 0..handle.changes.len() {
            for &(at, least, most) in &handle.changes {
                let (least, most) = (least.value(&values, ew, eh), most.value(&values, ew, eh));
                let mut far = |v: f64| {
                    values[at] = v;
                    def.settle(&mut values, ew, eh);
                    let (x, y) = handle.point(&values, ew, eh);
                    (x - to.0).hypot(y - to.1)
                };
                let best = nearest(&mut far, least, most.max(least)).round();
                far(best);
            }
        }
        Some(def.guides.iter().map(|g| g.name.clone()).zip(values).take(def.adjustments).collect())
    })
}

/// Sets a geometry's adjustments: PowerPoint writes all of them once one isn't what it was.
pub fn adjust(geometry: &mut Element, values: &[(String, f64)]) {
    let mut list = Element::new(ns::A, "avLst");
    for (name, value) in values {
        list.push(Element::new(ns::A, "gd").with_attr("", "name", name).with_attr("", "fmla", format!("val {}", value.round() as i64)));
    }
    geometry.remove_children(ns::A, "avLst");
    geometry.children.insert(0, office_core::xml::Node::Element(list));
}

/// Where between `least` and `most` `far` is smallest: the best of a few places, and then ever closer around it.
fn nearest(far: &mut dyn FnMut(f64) -> f64, least: f64, most: f64) -> f64 {
    const PLACES: usize = 64;
    let step = (most - least) / PLACES as f64;
    let mut best = (least, f64::INFINITY);
    for i in 0..=PLACES {
        let at = least + step * i as f64;
        let d = far(at);
        if d < best.1 {
            best = (at, d);
        }
    }
    let (mut a, mut b) = ((best.0 - step).max(least), (best.0 + step).min(most));
    while b - a > 0.5 {
        let third = (b - a) / 3.0;
        if far(a + third) <= far(b - third) {
            b -= third;
        } else {
            a += third;
        }
    }
    (a + b) / 2.0
}

impl Handle {
    fn point(&self, values: &[f64], w: f64, h: f64) -> (f64, f64) {
        let [x, y] = self.at.map(|a| a.value(values, w, h) / EMU_PER_PX);
        (x, y)
    }

    /// Reads a handle's changes and its point, each as text.
    fn new(changes: &[[&str; 3]], at: [&str; 2], def: &Definition) -> Option<Handle> {
        let operand = |text| Operand::compile(text, &def.guides);
        let changes = changes.iter().map(|&[name, least, most]| {
            let at = def.guides[..def.adjustments].iter().position(|g| g.name == name)?;
            Some((at, operand(least)?, operand(most)?))
        });
        Some(Handle { changes: changes.collect::<Option<_>>()?, at: [operand(at[0])?, operand(at[1])?] })
    }

    fn from_line(line: &str, def: &Definition) -> Option<Handle> {
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        let (changes, at) = words.split_at(words.len().checked_sub(2)?);
        Handle::new(changes.as_chunks::<3>().0, [at[0], at[1]], def)
    }

    fn from_xml(el: &Element, def: &Definition) -> Option<Handle> {
        // Without an end, it goes as far as it can.
        let change = |of: &str| {
            let end = |k: &str| el.attr(&format!("{k}{of}"));
            let (least, most) = if of == "Ang" { ("0", "21599999") } else { ("-2147483647", "2147483647") };
            Some([end("gdRef")?, end("min").unwrap_or(least), end("max").unwrap_or(most)])
        };
        let changes: Vec<_> = ["Ang", "R", "X", "Y"].into_iter().filter_map(change).collect();
        let at = el.child(ns::A, "pos").filter(|_| !changes.is_empty())?;
        Handle::new(&changes, [at.attr("x")?, at.attr("y")?], def)
    }
}

impl Definition {
    /// Works out the guides again from the adjustments in `values`.
    fn settle(&self, values: &mut [f64], w: f64, h: f64) {
        for (i, guide) in self.guides.iter().enumerate().skip(self.adjustments) {
            values[i] = guide.formula.evaluate(values, w, h);
        }
    }
}

/// Gives `f` a geometry's definition and its handles.
fn with<T>(geometry: &Element, f: impl FnOnce(&Definition, &[Handle]) -> Option<T>) -> Option<T> {
    if geometry.local.as_str() == "custGeom" {
        let def = Definition::from_xml(geometry)?;
        let handles: Vec<_> =
            geometry.child(ns::A, "ahLst").into_iter().flat_map(|l| l.elements()).filter_map(|el| Handle::from_xml(el, &def)).collect();
        return f(&def, &handles);
    }
    let name = geometry.attr("prst")?;
    let presets = presets();
    let def = presets[presets.binary_search_by_key(&name, |p| p.name).ok()?].definition();
    let table = include_str!("handles.dat");
    let lines = table.split('@').skip(1).find_map(|entry| entry.split_once('\n').filter(|(n, _)| n.trim_end() == name)).map_or("", |e| e.1);
    let handles: Vec<_> = lines.lines().filter_map(|line| Handle::from_line(line, def)).collect();
    f(def, &handles)
}

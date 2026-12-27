//! Where cells link to outside the workbook. A file has that in the sheet's relationships, and the link's
//! markup only names one (`<hyperlink ref="A1" r:id="rId3"/>`). While a workbook is open the address is in
//! the markup itself (`target`), so a link can be made, or go to another sheet with its cells, as one that
//! goes to a place in the workbook can.

use std::collections::HashSet;

use crate::formats::common::rel_attr;
use crate::opc::{rels::kind, Package};
use crate::xml::{ns, Attr, Element};
use crate::Result;

/// The address of a link that goes outside the workbook. Its `location` is a place in what's there.
pub const TARGET: &str = "target";

fn links(root: &mut Element) -> impl Iterator<Item = &mut Element> {
    root.child_mut(ns::X, "hyperlinks").into_iter().flat_map(|l| l.elements_mut().filter(|e| e.is(ns::X, "hyperlink")))
}

fn names_part(a: &Attr) -> bool {
    a.local == "id" && !a.is_ns_decl() && a.ns.as_deref().is_some_and(|n| ns::same(n, ns::R))
}

/// Puts the addresses of the links on the sheet in `part` in its markup.
pub(super) fn read(pkg: &Package, part: &str, root: &mut Element) {
    let Ok(rels) = pkg.rels_shared(part) else { return };
    for link in links(root) {
        for a in link.attrs.iter_mut().filter(|a| names_part(a)) {
            if let Some(rel) = rels.get(&a.value).filter(|r| r.external && r.is(kind::HYPERLINK)) {
                *a = Attr { prefix: None, local: TARGET.into(), ns: None, value: rel.target.clone() };
            }
        }
    }
}

/// Puts them back in the relationships of `part`, which `root` is about to be written to. One no link
/// has any more goes.
pub(super) fn write(root: &mut Element, part: &str, pkg: &mut Package) -> Result<()> {
    let mut rels = pkg.rels(part)?;
    for link in links(root) {
        for a in link.attrs.iter_mut().filter(|a| a.ns.is_none() && !a.is_ns_decl() && a.local == TARGET) {
            *a = Attr { prefix: Some("r".into()), local: "id".into(), ns: Some(ns::R.into()), value: rels.link(&a.value) };
        }
    }
    let used: HashSet<String> = links(root).filter_map(|l| rel_attr(l, "id").map(str::to_string)).collect();
    rels.0.retain(|r| !(r.external && r.is(kind::HYPERLINK)) || used.contains(&r.id));
    pkg.put_rels(part, &rels);
    Ok(())
}

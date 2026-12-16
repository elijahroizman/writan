//! Paint each visible annotation's normal appearance into an independent PDF.
//! Preserve vector content, page resources and selectable text. Refuse an
//! incomplete copy when a visible mark would require appearance regeneration.
use anyhow::{Context, Result, bail, ensure};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::fmt::Write;

fn numbers<const N: usize>(pdf: &Document, value: &Object) -> Result<[f64; N]> {
    let items = value.as_array()?;
    ensure!(items.len() == N, "Invalid PDF coordinates");
    let mut result = [0.; N];
    for (slot, value) in result.iter_mut().zip(items) {
        *slot = pdf.dereference(value)?.1.as_float()? as f64;
        ensure!(slot.is_finite(), "Invalid PDF coordinates");
    }
    Ok(result)
}

// The form's Matrix is applied by the Do operator itself. Map the bounds
// after that transformation to the annotation rectangle, in page space.
fn placement(
    [x, y, r, t]: [f64; 4],
    [l, b, u, v]: [f64; 4],
    [a, c, d, e, f, g]: [f64; 6],
) -> Result<[f64; 4]> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for (h, k) in [(l, b), (l, v), (u, b), (u, v)] {
        for (i, n) in [a * h + d * k + f, c * h + e * k + g]
            .into_iter()
            .enumerate()
        {
            lo[i] = lo[i].min(n);
            hi[i] = hi[i].max(n);
        }
    }
    let sx = (r - x).abs() / (hi[0] - lo[0]);
    let sy = (t - y).abs() / (hi[1] - lo[1]);
    let transform = [sx, sy, x.min(r) - sx * lo[0], y.min(t) - sy * lo[1]];
    ensure!(
        sx > 0. && sy > 0. && transform.iter().all(|n| n.is_finite()),
        "Invalid mark bounds"
    );
    Ok(transform)
}
fn resources(pdf: &Document, mut id: ObjectId) -> Result<Dictionary> {
    for _ in 0..128 {
        let node = pdf.get_dictionary(id)?;
        if node.has(b"Resources") {
            return Ok(node.get_deref(b"Resources", pdf)?.as_dict()?.clone());
        }
        if !node.has(b"Parent") {
            return Ok(Dictionary::new());
        }
        id = node.get(b"Parent")?.as_reference()?;
    }
    bail!("Invalid PDF page tree")
}

fn page(pdf: &mut Document, id: ObjectId) -> Result<()> {
    let p = pdf.get_dictionary(id)?;
    if !p.has(b"Annots") {
        return Ok(());
    }
    let mut res = resources(pdf, id)?;
    let mut objects = if res.has(b"XObject") {
        res.get_deref(b"XObject", pdf)?.as_dict()?.clone()
    } else {
        Dictionary::new()
    };
    let mut content = String::from("Q\n");
    let mut number = 0;
    for item in p.get_deref(b"Annots", pdf)?.as_array()? {
        let mark = pdf.dereference(item)?.1.as_dict()?;
        let kind = mark.get_deref(b"Subtype", pdf)?.as_name()?;
        let flags = mark.get(b"F").and_then(Object::as_i64).unwrap_or(0);
        let print = flags & 4 != 0;
        // Main flattens form widgets according to their Print flag, while
        // visible ink and other on-screen annotations print by default.
        if flags & 2 != 0 || (!print && (flags & 32 != 0 || kind == b"Widget")) || kind == b"Popup"
        {
            continue;
        }
        if kind == b"Link" && !mark.has(b"AP") {
            continue;
        }
        let rect: [f64; 4] = numbers(pdf, mark.get_deref(b"Rect", pdf)?)?;
        if rect[0] == rect[2] || rect[1] == rect[3] {
            continue;
        }
        let normal = mark
            .get_deref(b"AP", pdf)
            .context("Visible mark has no appearance")?
            .as_dict()?
            .get(b"N")?;
        let (mut oid, mut form) = pdf.dereference(normal)?;
        if let Object::Dictionary(states) = form {
            let state = mark.get_deref(b"AS", pdf)?.as_name()?;
            (oid, form) = pdf.dereference(states.get(state)?)?;
        }
        let form_id = oid.context("Missing appearance stream")?;
        let dict = &form.as_stream()?.dict;
        let bbox = numbers(pdf, dict.get_deref(b"BBox", pdf)?)?;
        let matrix = if dict.has(b"Matrix") {
            numbers(pdf, dict.get_deref(b"Matrix", pdf)?)?
        } else {
            [1., 0., 0., 1., 0., 0.]
        };
        let [sx, sy, x, y] = placement(rect, bbox, matrix)?;
        let key = loop {
            number += 1;
            let key = format!("WritanMark{number}");
            if !objects.has(key.as_bytes()) {
                break key;
            }
        };
        objects.set(key.as_bytes(), form_id);
        writeln!(content, "q {sx} 0 0 {sy} {x} {y} cm /{key} Do Q")?;
    }
    if number > 0 {
        res.set("XObject", objects);
        let mut streams = vec![];
        if p.has(b"Contents") {
            let (ref_id, old) = pdf.dereference(p.get(b"Contents")?)?;
            match old {
                Object::Array(list) => streams.extend(list.clone()),
                Object::Stream(_) => {
                    streams.push(Object::Reference(ref_id.context("Missing content stream")?))
                }
                Object::Null => {}
                _ => bail!("Invalid page content"),
            }
        }
        // Isolate transforms and clips left over from the page's original drawing.
        let prefix = pdf.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
        let suffix = pdf.add_object(Stream::new(Dictionary::new(), content.into_bytes()));
        streams.insert(0, Object::Reference(prefix));
        streams.push(Object::Reference(suffix));
        let p = pdf.get_object_mut(id)?.as_dict_mut()?;
        p.set("Contents", Object::Array(streams));
        p.set("Resources", res);
    }
    pdf.get_object_mut(id)?.as_dict_mut()?.remove(b"Annots");
    Ok(())
}

pub fn copy(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut pdf = Document::load_mem(bytes)?;
    let catalog = pdf.catalog()?;
    if catalog.has(b"AcroForm") {
        let form = catalog.get_deref(b"AcroForm", &pdf)?.as_dict()?;
        ensure!(
            !form.has(b"XFA") && !matches!(form.get(b"NeedAppearances"), Ok(Object::Boolean(true))),
            "This form requires new field appearances"
        );
    }
    for (index, id) in pdf.get_pages() {
        page(&mut pdf, id)
            .with_context(|| format!("Cannot flatten page {index} without losing visible marks"))?;
    }
    pdf.catalog_mut()?.remove(b"AcroForm");
    pdf.prune_objects();
    let mut out = vec![];
    pdf.save_to(&mut out)?;
    Ok(out)
}
#[cfg(test)]
mod tests {
    #[test]
    fn missing_appearance_must_not_silently_erase_a_visible_mark() -> anyhow::Result<()> {
        use lopdf::{Document, dictionary};
        let mut pdf = Document::new();
        let mark = pdf.add_object(dictionary! {
            "Type"=>"Annot","Subtype"=>"Stamp","Rect"=>vec![1.into(),2.into(),30.into(),40.into()]
        });
        let page = pdf.add_object(dictionary! {"Type"=>"Page","Annots"=>vec![mark.into()]});
        assert!(super::page(&mut pdf, page).is_err());
        assert_eq!(pdf.get_page_annotations(page)?.len(), 1);
        pdf.get_object_mut(mark)?.as_dict_mut()?.set("F", 2);
        super::page(&mut pdf, page)?;
        assert!(pdf.get_page_annotations(page)?.is_empty());
        Ok(())
    }
    #[test]
    fn rotated_form_maps_transformed_bbox_to_rect() {
        assert_eq!(
            super::placement(
                [100., 200., 140., 210.],
                [0., 0., 10., 20.],
                [0., 1., -1., 0., 5., 7.]
            )
            .unwrap(),
            [2., 1., 130., 193.]
        );
    }
}

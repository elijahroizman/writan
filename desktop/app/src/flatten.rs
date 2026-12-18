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
        // A damaged file can list annotations it no longer has.
        let Ok(mark) = pdf.dereference(item).and_then(|(_, o)| o.as_dict()) else {
            continue;
        };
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
        // As in PDFium, which main flattens with, a mark without an
        // appearance has nothing to draw. Filled fields got theirs above.
        let Some(normal) = mark
            .get_deref(b"AP", pdf)
            .ok()
            .and_then(|ap| ap.as_dict().ok())
            .and_then(|ap| ap.get(b"N").ok())
        else {
            continue;
        };
        let (mut oid, mut form) = pdf.dereference(normal)?;
        if let Object::Dictionary(states) = form {
            // A state with no drawing of its own, such as an unticked box
            // without an Off appearance, draws nothing.
            let Some(state) = mark
                .get_deref(b"AS", pdf)
                .ok()
                .and_then(|s| s.as_name().ok())
                .and_then(|s| states.get(s).ok())
            else {
                continue;
            };
            (oid, form) = pdf.dereference(state)?;
        }
        let Some(form_id) = oid else { continue };
        if !matches!(form, Object::Stream(_)) {
            continue;
        }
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

#[cfg(test)]
pub fn copy(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut pdf = Document::load_mem(bytes)?;
    flatten(&mut pdf)?;
    let mut out = vec![];
    pdf.save_to(&mut out)?;
    Ok(out)
}

/// Makes every visible annotation and field part of its page.
pub fn flatten(pdf: &mut Document) -> Result<()> {
    // Filled fields without an appearance, or a form that asks readers to
    // draw its fields again, get appearances first so their values stay.
    let redraw_all = pdf
        .catalog()?
        .get_deref(b"AcroForm", pdf)
        .ok()
        .and_then(|f| f.as_dict().ok())
        .is_some_and(|f| matches!(f.get(b"NeedAppearances"), Ok(Object::Boolean(true))));
    let widgets = pdf
        .objects
        .iter()
        .filter_map(|(id, o)| {
            let d = o.as_dict().ok()?;
            let widget = d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget");
            (widget && (redraw_all || !d.has(b"AP"))).then_some(*id)
        })
        .collect::<Vec<_>>();
    for id in widgets {
        // A field that can't be drawn keeps the appearance it had.
        let _ = crate::forms::redraw(pdf, id);
    }
    for (index, id) in pdf.get_pages() {
        page(pdf, id)
            .with_context(|| format!("Cannot flatten page {index} without losing visible marks"))?;
    }
    pdf.catalog_mut()?.remove(b"AcroForm");
    pdf.prune_objects();
    Ok(())
}
#[cfg(test)]
mod tests {
    #[test]
    fn filled_fields_without_appearances_stay_visible() -> anyhow::Result<()> {
        use lopdf::{Document, Object, dictionary};
        let mut pdf = Document::with_version("1.7");
        let pages = pdf.new_object_id();
        let page = pdf.new_object_id();
        // A stamp with nothing to draw goes, as in PDFium, which main uses.
        let mark = pdf.add_object(dictionary! {
            "Type"=>"Annot","Subtype"=>"Stamp","Rect"=>vec![1.into(),2.into(),30.into(),40.into()]
        });
        let field = pdf.add_object(dictionary! {
            "Type"=>"Annot","Subtype"=>"Widget","FT"=>"Tx","T"=>Object::string_literal("Name"),
            "V"=>Object::string_literal("Visible value"),"F"=>4,"P"=>page,
            "Rect"=>vec![20.into(),100.into(),200.into(),130.into()]
        });
        pdf.objects.insert(page, dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),300.into(),300.into()],"Annots"=>vec![mark.into(), field.into()]}.into());
        pdf.objects.insert(
            pages,
            dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}.into(),
        );
        let root = pdf.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages,"AcroForm"=>dictionary!{"Fields"=>vec![field.into()],"XFA"=>Object::string_literal("x")}});
        pdf.trailer.set("Root", root);
        let mut bytes = vec![];
        pdf.save_to(&mut bytes)?;
        let flat = super::copy(&bytes)?;
        let doc = hayro::hayro_syntax::Pdf::new(flat.clone()).unwrap();
        assert!(crate::convert::pdf_text(&doc)?.contains("Visible value"));
        let flat = Document::load_mem(&flat)?;
        assert!(flat.get_page_annotations(flat.get_pages()[&1])?.is_empty());
        assert!(!flat.catalog()?.has(b"AcroForm"));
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

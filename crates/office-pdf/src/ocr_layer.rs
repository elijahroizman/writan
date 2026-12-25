use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use lopdf::{decode_text_string, Dictionary, Document, IncrementalDocument, LoadOptions, Object, ObjectId, Stream};
use pdf_writer::{types::TextRenderingMode, Content, Name, Pdf, Ref};

use crate::flate;
use crate::fonts::{FontId, FontSpec, FontStore, Fonts};
use crate::model::{OcrPageLayer, PdfInspection};
use crate::svg_path::Matrix;

fn load_pdf(pdf_bytes: &[u8], password: &str) -> Result<Document, String> {
    let unreadable = |e| format!("Could not read PDF: {e}");
    let mut doc = Document::load_mem(pdf_bytes).map_err(unreadable)?;
    // Still encrypted: it needs a password to be read.
    if doc.is_encrypted() {
        let revision = doc.get_encrypted().and_then(|dict| dict.get(b"R")).and_then(Object::as_i64).map_err(unreadable)?;
        // Before AES-256, lopdf 0.43 takes the owner's password but gets the wrong key from it.
        if revision < 5 && doc.authenticate_user_password(password).is_err() {
            return Err("Text can only be added to this PDF when it’s opened with the password for reading it, not the owner’s.".into());
        }
        doc = Document::load_mem_with_options(pdf_bytes, LoadOptions::with_password(password)).map_err(unreadable)?;
    }
    // A filter lopdf doesn't know would be written as RC4.
    if let Some(state) = doc.encryption_state.as_ref().filter(|state| state.version() >= 4) {
        if ![state.default_stream_filter(), state.default_string_filter()].iter().all(|&name| state.crypt_filters().contains_key(name)) {
            return Err("Text can’t be added to a PDF that’s encrypted this way.".into());
        }
    }
    Ok(doc)
}

/// `password` is the one an encrypted PDF was opened with, or empty.
pub fn inspect_pdf(pdf_bytes: &[u8], password: &str) -> Result<PdfInspection, String> {
    let doc = load_pdf(pdf_bytes, password)?;
    let catalog = doc.catalog().map_err(|e| format!("Invalid PDF catalog: {e}"))?;
    let pages = page_ids(&doc)?;
    let mut annotation_count = 0;
    for page in &pages {
        let page = doc.get_dictionary(*page).map_err(|e| e.to_string())?;
        if page.has(b"Annots") {
            let annots = page.get_deref(b"Annots", &doc).and_then(Object::as_array).map_err(|e| format!("Invalid PDF annotations: {e}"))?;
            annotation_count += annots.len();
        }
    }
    let (has_digital_signature, signature_fields) = signatures(&doc);
    Ok(PdfInspection {
        page_count: pages.len(),
        encrypted: doc.encryption_state.is_some(),
        has_digital_signature,
        signature_fields,
        has_forms: catalog.has(b"AcroForm"),
        annotation_count,
    })
}

fn signatures(doc: &Document) -> (bool, Vec<String>) {
    let mut names = BTreeSet::new();
    let mut found = false;
    let mut objects: Vec<_> = doc.objects.values().collect();
    while let Some(object) = objects.pop() {
        let dict = match object {
            Object::Array(items) => {
                objects.extend(items);
                continue;
            }
            Object::Dictionary(dict) => dict,
            Object::Stream(stream) => &stream.dict,
            _ => continue,
        };
        objects.extend(dict.iter().map(|(_, value)| value));
        let has_name = |key| dict.get_deref(key, doc).and_then(Object::as_name).ok() == Some(b"Sig");
        // A signature field without a value is blank and can still be signed, so only a filled
        // field or a signature dictionary counts.
        let has_value = dict.get_deref(b"V", doc).is_ok_and(|v| !matches!(v, Object::Null));
        if has_name(b"Type") || (has_name(b"FT") && has_value) || dict.has(b"ByteRange") {
            found = true;
            let mut seen = HashSet::new();
            let mut parts = Vec::new();
            let mut field = dict;
            loop {
                if let Ok(name) = field.get_deref(b"T", doc).and_then(decode_text_string) {
                    parts.push(name);
                }
                let Ok(id) = field.get(b"Parent").and_then(Object::as_reference) else {
                    break;
                };
                if !seen.insert(id) {
                    break;
                }
                let Ok(parent) = doc.get_dictionary(id) else {
                    break;
                };
                field = parent;
            }
            if !parts.is_empty() {
                parts.reverse();
                names.insert(parts.join("."));
            }
        }
    }
    (found, names.into_iter().collect())
}

fn page_ids(doc: &Document) -> Result<Vec<ObjectId>, String> {
    let catalog = doc.catalog().map_err(|e| format!("Invalid PDF catalog: {e}"))?;
    let root = catalog.get(b"Pages").and_then(Object::as_reference).map_err(|e| format!("Invalid PDF page tree: {e}"))?;
    let mut pending = vec![root];
    let mut seen = HashSet::new();
    let mut pages = Vec::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            return Err("Cyclic or repeated node in PDF page tree".into());
        }
        let node = doc.get_dictionary(id).map_err(|e| format!("Invalid PDF page tree: {e}"))?;
        match node.get(b"Type").and_then(Object::as_name) {
            Ok(b"Page") => pages.push(id),
            Ok(b"Pages") => {
                let children =
                    node.get_deref(b"Kids", doc).and_then(Object::as_array).map_err(|e| format!("Invalid PDF page children: {e}"))?;
                for child in children.iter().rev() {
                    pending.push(child.as_reference().map_err(|e| format!("Invalid PDF child page: {e}"))?);
                }
            }
            _ => return Err("Invalid PDF page tree node type".into()),
        }
    }
    Ok(pages)
}

fn inherited<'a>(doc: &'a Document, mut id: ObjectId, key: &[u8]) -> Result<Option<&'a Object>, String> {
    let mut seen = HashSet::new();
    loop {
        if !seen.insert(id) {
            return Err("Cyclic PDF page inheritance".into());
        }
        let dict = doc.get_dictionary(id).map_err(|e| format!("Invalid PDF page parent: {e}"))?;
        if let Ok(value) = dict.get(key) {
            let (_, value) = doc.dereference(value).map_err(|e| format!("Invalid inherited PDF property: {e}"))?;
            if !matches!(value, Object::Null) {
                return Ok(Some(value));
            }
        }
        let Ok(parent) = dict.get(b"Parent") else {
            return Ok(None);
        };
        id = parent.as_reference().map_err(|e| format!("Invalid PDF parent reference: {e}"))?;
    }
}

fn page_box(doc: &Document, value: &Object) -> Result<[f64; 4], String> {
    let values = value.as_array().map_err(|e| format!("Invalid PDF page box: {e}"))?;
    if values.len() != 4 {
        return Err("PDF page box must have four coordinates".into());
    }
    let mut coords = [0.; 4];
    for (target, value) in coords.iter_mut().zip(values) {
        let (_, value) = doc.dereference(value).map_err(|e| e.to_string())?;
        *target = match value {
            Object::Integer(int) => *int as f64,
            Object::Real(real) if real.is_finite() => f64::from(*real),
            _ => return Err("Invalid PDF page box coordinate".into()),
        };
    }
    let [x, y, x2, y2] = coords;
    Ok([x.min(x2), y.min(y2), x.max(x2), y.max(y2)])
}

fn display_transform(doc: &Document, id: ObjectId, layer: &OcrPageLayer) -> Result<Matrix, String> {
    let media = inherited(doc, id, b"MediaBox")?.ok_or("Missing PDF MediaBox")?;
    let [mut x, mut y, mut r, mut t] = page_box(doc, media)?;
    if let Some(crop) = inherited(doc, id, b"CropBox")? {
        let [cx, cy, cr, ct] = page_box(doc, crop)?;
        x = x.max(cx);
        y = y.max(cy);
        r = r.min(cr);
        t = t.min(ct);
    }
    if r <= x || t <= y {
        return Err("Empty PDF display box".into());
    }
    let rotate = inherited(doc, id, b"Rotate")?
        .map(Object::as_i64)
        .transpose()
        .map_err(|e| format!("Invalid PDF rotation: {e}"))?
        .unwrap_or(0)
        .rem_euclid(360);
    let (transform, width, height) = match rotate {
        0 => (Matrix([1., 0., 0., -1., x, t]), r - x, t - y),
        90 => (Matrix([0., 1., 1., 0., x, y]), t - y, r - x),
        180 => (Matrix([-1., 0., 0., 1., r, y]), r - x, t - y),
        270 => (Matrix([0., -1., -1., 0., r, t]), t - y, r - x),
        _ => return Err(format!("Unsupported PDF page rotation {rotate}")),
    };
    Ok(transform.then_local(layer_scale(layer, width, height)?))
}

pub(crate) fn layer_scale(layer: &OcrPageLayer, width: f64, height: f64) -> Result<Matrix, String> {
    let [w, h] = [layer.page_width_pt, layer.page_height_pt];
    let [sx, sy] = [width / w, height / h];
    if ![sx, sy].iter().all(|&scale| scale.is_finite() && scale > 0. && scale <= 1e12) {
        return Err("Invalid OCR layer dimensions".into());
    }
    Ok(Matrix::scale(sx, sy))
}

fn resources(doc: &Document, id: ObjectId) -> Result<(Dictionary, Dictionary), String> {
    let resources = inherited(doc, id, b"Resources")?
        .map(Object::as_dict)
        .transpose()
        .map_err(|e| format!("Invalid PDF resource dictionary: {e}"))?
        .cloned()
        .unwrap_or_default();
    let existing_fonts = if resources.has(b"Font") {
        resources.get_deref(b"Font", doc).and_then(Object::as_dict).map_err(|e| format!("Invalid PDF font dictionary: {e}"))?.clone()
    } else {
        Dictionary::new()
    };
    Ok((resources, existing_fonts))
}

fn original_contents(doc: &Document, id: ObjectId) -> Result<Vec<Object>, String> {
    let page = doc.get_dictionary(id).map_err(|e| e.to_string())?;
    let Ok(initial) = page.get(b"Contents") else {
        return Ok(Vec::new());
    };
    let (id, contents) = doc.dereference(initial).map_err(|e| format!("Invalid PDF content reference: {e}"))?;
    match contents {
        Object::Null => Ok(Vec::new()),
        Object::Stream(_) => Ok(vec![Object::Reference(id.ok_or("PDF page content stream must be indirect")?)]),
        Object::Array(items) => {
            for item in items {
                let (id, stream) = doc.dereference(item).map_err(|e| format!("Invalid PDF stream reference: {e}"))?;
                if id.is_none() || !matches!(stream, Object::Stream(_)) {
                    return Err("PDF content array must contain indirect streams".into());
                }
            }
            Ok(items.clone())
        }
        _ => Err("Invalid PDF page contents".into()),
    }
}

struct Update {
    page_id: ObjectId,
    resources: Dictionary,
    fonts: Dictionary,
    stream: Vec<u8>,
    contents: Vec<Object>,
}

fn is_sig_dict(dict: &Dictionary, doc: &Document) -> bool {
    let has_name = |key| dict.get_deref(key, doc).and_then(Object::as_name).ok() == Some(b"Sig");
    has_name(b"Type") || has_name(b"FT") || dict.has(b"ByteRange")
}

fn push_ref_chain(doc: &Document, mut id: ObjectId, ids: &mut HashSet<ObjectId>, pending: &mut Vec<ObjectId>) {
    while ids.insert(id) {
        pending.push(id);
        match doc.objects.get(&id) {
            Some(Object::Reference(next)) => id = *next,
            _ => break,
        }
    }
}

fn collect_sig_ids(doc: &Document) -> HashSet<ObjectId> {
    let mut ids = HashSet::new();
    let mut pending = Vec::new();
    for (&id, object) in &doc.objects {
        let dict = match object {
            Object::Dictionary(dict) => dict,
            Object::Stream(stream) => &stream.dict,
            _ => continue,
        };
        if is_sig_dict(dict, doc) && ids.insert(id) {
            pending.push(id);
        }
    }
    if ids.is_empty() {
        return ids;
    }
    loop {
        let before = ids.len();
        while let Some(id) = pending.pop() {
            let Some(dict) =
                doc.get_dictionary(id).ok().or_else(|| doc.get_object(id).ok().and_then(|o| o.as_stream().ok().map(|s| &s.dict)))
            else {
                continue;
            };
            if let Ok(sig_val) = dict.get(b"V").and_then(Object::as_reference) {
                push_ref_chain(doc, sig_val, &mut ids, &mut pending);
            }
            if let Ok(kids) = dict.get_deref(b"Kids", doc).and_then(Object::as_array) {
                for kid in kids {
                    if let Ok(kid_id) = kid.as_reference() {
                        push_ref_chain(doc, kid_id, &mut ids, &mut pending);
                    }
                }
            }
        }
        // Close over indirect aliases (e.g. separate /Annots chains pointing to a stripped widget)
        // and any child widget whose /Parent resolves into the signature set.
        for (&id, object) in &doc.objects {
            if ids.contains(&id) {
                continue;
            }
            let alias = matches!(object, Object::Reference(target) if ids.contains(target));
            let child = matches!(
                object,
                Object::Dictionary(d) if d.get(b"Parent").and_then(Object::as_reference).is_ok_and(|p| ids.contains(&p))
            );
            if (alias || child) && ids.insert(id) {
                pending.push(id);
            }
        }
        if ids.len() == before && pending.is_empty() {
            break;
        }
    }
    ids
}

fn collect_sig_name_ids(doc: &Document) -> HashSet<ObjectId> {
    let mut ids = HashSet::new();
    for (&id, object) in &doc.objects {
        if matches!(object, Object::Name(name) if name == b"Sig") {
            ids.insert(id);
        }
    }
    loop {
        let before = ids.len();
        for (&id, object) in &doc.objects {
            if matches!(object, Object::Reference(target) if ids.contains(target)) {
                ids.insert(id);
            }
        }
        if ids.len() == before {
            break;
        }
    }
    ids
}

fn is_sig_dict_with_names(dict: &Dictionary, sig_name_ids: &HashSet<ObjectId>) -> bool {
    let has_sig = |key| match dict.get(key) {
        Ok(Object::Name(name)) => name == b"Sig",
        Ok(Object::Reference(id)) => sig_name_ids.contains(id),
        _ => false,
    };
    has_sig(b"Type") || has_sig(b"FT") || dict.has(b"ByteRange")
}

fn prune_sig_object(object: &mut Object, sig_name_ids: &HashSet<ObjectId>, sig_ids: &HashSet<ObjectId>, keep: &mut bool) {
    match object {
        Object::Reference(id) if sig_ids.contains(id) => *keep = false,
        Object::Array(items) => {
            items.retain_mut(|item| {
                let mut child_keep = true;
                prune_sig_object(item, sig_name_ids, sig_ids, &mut child_keep);
                child_keep
            });
        }
        Object::Dictionary(dict) => {
            if is_sig_dict_with_names(dict, sig_name_ids) {
                *keep = false;
                return;
            }
            prune_sig_dict(dict, sig_name_ids, sig_ids);
        }
        Object::Stream(stream) => {
            if is_sig_dict_with_names(&stream.dict, sig_name_ids) {
                *keep = false;
                return;
            }
            prune_sig_dict(&mut stream.dict, sig_name_ids, sig_ids);
        }
        _ => {}
    }
}

fn prune_sig_dict(dict: &mut Dictionary, sig_name_ids: &HashSet<ObjectId>, sig_ids: &HashSet<ObjectId>) {
    let keys: Vec<Vec<u8>> = dict.iter().map(|(k, _)| k.clone()).collect();
    for key in keys {
        if key == b"SigFlags" {
            dict.remove(&key);
            continue;
        }
        if let Ok(val) = dict.get_mut(&key) {
            let mut keep = true;
            prune_sig_object(val, sig_name_ids, sig_ids, &mut keep);
            if !keep {
                dict.remove(&key);
            }
        }
    }
}

fn collect_indirect_refs(object: &Object, seen: &mut HashSet<ObjectId>, stack: &mut Vec<ObjectId>) {
    match object {
        Object::Reference(id) => {
            if seen.insert(*id) {
                stack.push(*id);
            }
        }
        Object::Array(items) => {
            for item in items {
                collect_indirect_refs(item, seen, stack);
            }
        }
        Object::Dictionary(dict) => {
            for (_, val) in dict.iter() {
                collect_indirect_refs(val, seen, stack);
            }
        }
        Object::Stream(stream) => {
            for (_, val) in stream.dict.iter() {
                collect_indirect_refs(val, seen, stack);
            }
        }
        _ => {}
    }
}

fn reach_from(doc: &Document, seeds: Vec<ObjectId>) -> HashSet<ObjectId> {
    let mut seen: HashSet<ObjectId> = seeds.iter().copied().collect();
    let mut stack = seeds;
    while let Some(id) = stack.pop() {
        if let Some(obj) = doc.objects.get(&id) {
            collect_indirect_refs(obj, &mut seen, &mut stack);
        }
    }
    seen
}

fn strip_signatures(doc: &mut Document) -> Result<(), String> {
    let sig_ids = collect_sig_ids(doc);
    let sig_name_ids = collect_sig_name_ids(doc);
    let sig_attached = reach_from(doc, sig_ids.iter().copied().collect());
    for &id in &sig_ids {
        doc.objects.remove(&id);
    }
    let object_ids: Vec<ObjectId> = doc.objects.keys().copied().collect();
    for id in object_ids {
        if let Some(obj) = doc.objects.get_mut(&id) {
            let mut keep = true;
            prune_sig_object(obj, &sig_name_ids, &sig_ids, &mut keep);
            if !keep {
                doc.objects.remove(&id);
            }
        }
    }
    if let Ok(catalog_id) = doc.trailer.get(b"Root").and_then(Object::as_reference) {
        let acroform_empty = doc
            .get_dictionary(catalog_id)
            .ok()
            .and_then(|cat| cat.get_deref(b"AcroForm", doc).ok())
            .and_then(|obj| obj.as_dict().ok())
            .is_some_and(|form| form.get_deref(b"Fields", doc).and_then(Object::as_array).is_ok_and(|fields| fields.is_empty()));
        if let Ok(catalog) = doc.get_object_mut(catalog_id).and_then(Object::as_dict_mut) {
            catalog.remove(b"Perms");
            if acroform_empty {
                catalog.remove(b"AcroForm");
            }
        }
    }
    let mut trailer_seen = HashSet::new();
    let mut trailer_seeds = Vec::new();
    for (_, val) in doc.trailer.iter() {
        collect_indirect_refs(val, &mut trailer_seen, &mut trailer_seeds);
    }
    let reachable = reach_from(doc, trailer_seeds);
    for id in sig_attached {
        if !reachable.contains(&id) {
            doc.objects.remove(&id);
        }
    }
    if signatures(doc).0 {
        return Err("Could not remove digital signature from copy".into());
    }
    Ok(())
}

/// `pdf_bytes` with each layer's words as invisible text on its page. It's added after the end of
/// the file, encrypted as the rest of it is. A signed PDF is written anew without its signatures.
pub fn inject_ocr_text_layer<K: Borrow<str> + Ord, V: AsRef<[u8]>>(
    pdf_bytes: &[u8],
    layers: &[OcrPageLayer],
    blobs: &HashMap<K, V>,
    allow_signed: bool,
    password: &str,
) -> Result<Vec<u8>, String> {
    let doc = load_pdf(pdf_bytes, password)?;
    let was_signed = signatures(&doc).0;
    if !allow_signed && was_signed {
        return Err("OCR cannot modify a digitally signed PDF".into());
    }
    // Written anew, it would lose its encryption.
    if was_signed && doc.encryption_state.is_some() {
        return Err("OCR cannot modify a PDF that is both signed and encrypted".into());
    }
    let pages = page_ids(&doc)?;
    let mut by_page = BTreeMap::<ObjectId, Vec<&OcrPageLayer>>::new();
    for layer in layers {
        let id = *pages.get(layer.page_index).ok_or_else(|| format!("OCR page {} is out of range", layer.page_index))?;
        if !layer.words.is_empty() {
            by_page.entry(id).or_default().push(layer);
        }
    }
    let mut occupied = HashSet::new();
    let mut page_resources = BTreeMap::new();
    for &page_id in by_page.keys() {
        let (resources, fonts) = resources(&doc, page_id)?;
        occupied.extend(fonts.iter().map(|(name, _)| name.clone()));
        page_resources.insert(page_id, (resources, fonts));
    }
    let font_store = FontStore::new(blobs);
    let mut fonts = Fonts::new(&font_store);
    let names = (0..)
        .map(|i| format!("F_WOCR_{i}"))
        .filter(|name| {
            !occupied
                .iter()
                .any(|existing| existing.strip_prefix(name.as_bytes()).is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(b"_")))
        })
        .take(fonts.len())
        .enumerate()
        .collect();
    let mut updates = Vec::new();
    for (page_id, layers) in by_page {
        let mut content = Content::new();
        for layer in layers {
            content.save_state();
            display_transform(&doc, page_id, layer)?.apply(&mut content);
            write_words(&mut content, layer, &mut fonts, &names)?;
            content.restore_state();
        }
        let (resources, fonts) = page_resources.remove(&page_id).ok_or("Missing OCR page resources")?;
        let raw = [b"\nQ\n", content.finish().as_slice()].concat();
        updates.push(Update { page_id, resources, fonts, stream: flate(&raw)?, contents: original_contents(&doc, page_id)? });
    }
    let has_text = fonts.used().next().is_some();
    if !has_text && !was_signed {
        return Ok(pdf_bytes.to_vec());
    }
    let font_objects = fonts.used().map(|(_, aliases)| 4 + 2 * aliases as u64).sum::<u64>();
    if u64::from(doc.max_id) + font_objects + updates.len() as u64 + 6 >= u64::from(u32::MAX) {
        return Err("PDF object numbering is exhausted".into());
    }
    if was_signed {
        let mut unsigned = doc;
        if has_text {
            let refs = append_fonts(&mut unsigned, &fonts)?;
            let prefix = unsigned.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
            for mut update in updates {
                for (&index, &id) in &refs {
                    update.fonts.set(index.resource_name(&names).as_bytes(), Object::Reference(id));
                }
                update.resources.set("Font", update.fonts);
                let mut dict = Dictionary::new();
                dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
                let suffix = unsigned.add_object(Stream::new(dict, update.stream));
                update.contents.insert(0, Object::Reference(prefix));
                update.contents.push(Object::Reference(suffix));
                let page = unsigned.get_object_mut(update.page_id).and_then(Object::as_dict_mut).map_err(|e| e.to_string())?;
                page.set("Resources", update.resources);
                page.set("Contents", Object::Array(update.contents));
            }
        }
        strip_signatures(&mut unsigned)?;
        let mut output = Vec::new();
        unsigned.save_to(&mut output).map_err(|e| format!("Could not save OCR layer: {e}"))?;
        return Ok(output);
    }
    let encryption = doc.encryption_state.clone();
    let mut updated = IncrementalDocument::create_from(pdf_bytes.to_vec(), doc);
    let refs = append_fonts(&mut updated.new_document, &fonts)?;
    let prefix = updated.new_document.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
    for mut update in updates {
        for (&index, &id) in &refs {
            update.fonts.set(index.resource_name(&names).as_bytes(), Object::Reference(id));
        }
        update.resources.set("Font", update.fonts);
        let mut dict = Dictionary::new();
        dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        let suffix = updated.new_document.add_object(Stream::new(dict, update.stream));
        update.contents.insert(0, Object::Reference(prefix));
        update.contents.push(Object::Reference(suffix));
        let page_id = update.page_id;
        updated.opt_clone_object_to_new_document(page_id).map_err(|e| e.to_string())?;
        let page = updated.new_document.get_object_mut(page_id).and_then(Object::as_dict_mut).map_err(|e| e.to_string())?;
        page.set("Resources", update.resources);
        page.set("Contents", Object::Array(update.contents));
    }
    if let Some(state) = encryption {
        // lopdf 0.43 writes what it adds to an encrypted file plain. This encrypts it with the file's
        // own key, and writes the file's /Encrypt again for the new trailer to refer to.
        updated.new_document.encrypt(&state).map_err(|e| format!("Could not encrypt OCR layer: {e}"))?;
    }
    let mut output = Vec::new();
    updated.save_to(&mut output).map_err(|e| format!("Could not save OCR layer: {e}"))?;
    Ok(output)
}

// Transfer only the new font objects from the shared PDF writer into the incremental update.
fn append_fonts(doc: &mut Document, fonts: &Fonts<'_>) -> Result<BTreeMap<FontId, ObjectId>, String> {
    let mut temporary = Pdf::new();
    temporary.catalog(Ref::new(1)).pages(Ref::new(2));
    let refs = fonts.embed(&mut temporary, &mut Ref::new(4))?;
    temporary.pages(Ref::new(2)).kids([Ref::new(3)]).count(1);
    let mut page = temporary.page(Ref::new(3));
    page.parent(Ref::new(2));
    let mut resources = page.resources();
    let mut font_dict = resources.fonts();
    for (index, id) in refs.values().enumerate() {
        font_dict.pair(Name(format!("F{index}").as_bytes()), *id);
    }
    drop(font_dict);
    drop(resources);
    drop(page);
    let mut objects = Document::load_mem(&temporary.finish()).map_err(|e| format!("Could not read PDF font objects: {e}"))?;
    let offset = doc.max_id;
    objects.renumber_objects_with(offset + 1);
    doc.max_id = objects.max_id;
    doc.objects.extend(objects.objects.split_off(&(offset + 4, 0)));
    Ok(refs.into_iter().map(|(index, id)| (index, (offset + id.get() as u32, 0))).collect())
}

pub(crate) fn write_words(
    content: &mut Content,
    layer: &OcrPageLayer,
    fonts: &mut Fonts<'_>,
    names: &BTreeMap<usize, String>,
) -> Result<(), String> {
    // Scale each word to its box after shaping so repeated words share one cache entry.
    let spec = FontSpec::from_family("Liberation Sans", 12., false, false);
    content.begin_text().set_text_rendering_mode(TextRenderingMode::Invisible);
    for word in &layer.words {
        if word.text.trim().is_empty() {
            continue;
        }
        let oriented_h = word.oriented_h_pt.filter(|h| h.is_finite() && *h > 0. && *h <= 1e12);
        if word.w_pt <= 0.
            || word.h_pt <= 0.
            || ![
                word.x_pt,
                word.y_pt,
                word.w_pt,
                word.h_pt,
                word.baseline_y_pt.unwrap_or(0.),
                word.baseline_x0_pt.unwrap_or(0.),
                word.baseline_y0_pt.unwrap_or(0.),
                word.baseline_x1_pt.unwrap_or(0.),
                word.baseline_y1_pt.unwrap_or(0.),
            ]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 1e12)
        {
            return Err("Invalid OCR word box".into());
        }
        if let (Some(bx0), Some(by0), Some(bx1), Some(by1)) =
            (word.baseline_x0_pt, word.baseline_y0_pt, word.baseline_x1_pt, word.baseline_y1_pt)
        {
            let vx = bx1 - bx0;
            let vy = by1 - by0;
            let len = vx.hypot(vy);
            if len > 0.5 && (vy.abs() > 1e-3 || vx < 0.) {
                let word_h = oriented_h.unwrap_or_else(|| word.h_pt.min(word.w_pt).max(1.));
                let shaped = fonts.shape(&word.text, &spec, Some(word.rtl), false, 0.)?;
                if shaped.width <= 0. {
                    continue;
                }
                let scale_y = (word_h / (shaped.ascent + shaped.descent).max(f64::EPSILON)).clamp(1e-6, 1e6);
                let sx = len / shaped.width;
                let sx = if sx.is_finite() { sx.clamp(1e-6, 1e6) } else { continue };
                let cos = vx / len;
                let sin = vy / len;
                content.end_text();
                content.save_state();
                Matrix([cos, sin, -sin, cos, bx0, by0]).apply(content);
                content.begin_text().set_text_rendering_mode(TextRenderingMode::Invisible);
                shaped.write(content, names, [0., 0.], [sx, scale_y]);
                content.end_text();
                content.restore_state();
                content.begin_text().set_text_rendering_mode(TextRenderingMode::Invisible);
                continue;
            }
        }
        let word_h = oriented_h.unwrap_or(word.h_pt);
        let shaped = fonts.shape(&word.text, &spec, Some(word.rtl), false, 0.)?;
        if shaped.width <= 0. {
            continue;
        }
        let scale_y = (word_h / (shaped.ascent + shaped.descent).max(f64::EPSILON)).clamp(1e-6, 1e6);
        let sx = word.w_pt / shaped.width;
        let sx = if sx.is_finite() { sx.clamp(1e-6, 1e6) } else { continue };
        let baseline = word.baseline_y_pt.or(word.baseline_y0_pt).unwrap_or(word.y_pt + shaped.ascent * scale_y);
        if !baseline.is_finite() || !(baseline as f32).is_finite() {
            continue;
        }
        shaped.write(content, names, [word.x_pt, baseline], [sx, scale_y]);
    }
    content.end_text();
    Ok(())
}

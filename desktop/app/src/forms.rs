// AcroForm fields. The view owns only the widgets on its current page.
// Replay updates the original field dictionaries, including sibling widgets,
// so edits stay interactive in other viewers and survive flattening.
use anyhow::{Context, Result, bail, ensure};
use hayro::hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name},
};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use std::fmt::Write;

pub struct Field {
    id: ObjectId,
    pub label: String,
    pub value: String,
    pub rect: [f32; 4],
    pub button: bool,
    pub choices: Vec<String>,
}

impl Field {
    pub fn edit(&self, value: &str) -> Edit {
        Edit {
            widget: self.id,
            value: value.to_string(),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Edit {
    widget: ObjectId,
    value: String,
}

fn inherited<'a>(pdf: &'a Document, mut id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    for _ in 0..64 {
        let node = pdf.get_dictionary(id).ok()?;
        if node.has(key) {
            return node.get_deref(key, pdf).ok();
        }
        id = node.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

fn flags(pdf: &Document, id: ObjectId) -> Result<i64> {
    inherited(pdf, id, b"Ff")
        .map(Object::as_i64)
        .transpose()
        .map(|v| v.unwrap_or_default())
        .map_err(Into::into)
}

fn options(pdf: &Document, id: ObjectId) -> Result<Vec<(String, String)>> {
    let Some(list) = inherited(pdf, id, b"Opt") else {
        return Ok(Vec::new());
    };
    list.as_array()?
        .iter()
        .map(|item| {
            let obj = pdf.dereference(item)?.1;
            match obj {
                Object::Array(pair) if pair.len() == 2 => Ok((
                    lopdf::decode_text_string(pdf.dereference(&pair[0])?.1)?,
                    lopdf::decode_text_string(pdf.dereference(&pair[1])?.1)?,
                )),
                _ => {
                    let s = lopdf::decode_text_string(obj)?;
                    Ok((s.clone(), s))
                }
            }
        })
        .collect()
}

fn kind(pdf: &Document, id: ObjectId) -> Result<&[u8]> {
    let widget = pdf.get_dictionary(id)?;
    ensure!(
        widget.get(b"Subtype")?.as_name()? == b"Widget",
        "Not a form field"
    );
    let annot_flags = if widget.has(b"F") {
        widget.get_deref(b"F", pdf)?.as_i64()?
    } else {
        0
    };
    ensure!(
        annot_flags & (1 | 2 | 32 | 64 | 128) == 0,
        "Hidden or locked widget"
    );
    let flags = flags(pdf, id)?;
    ensure!(flags & 1 == 0, "Read-only field");
    let ft = inherited(pdf, id, b"FT")
        .context("Missing field type")?
        .as_name()?;
    match ft {
        b"Btn" if flags & (1 << 16) == 0 => {}
        b"Tx" if flags & ((1 << 12) | (1 << 13) | (1 << 20) | (1 << 24) | (1 << 25)) == 0 => {}
        b"Ch" if flags & (1 << 21) == 0 => {}
        _ => bail!("Unsupported form field"),
    }
    Ok(ft)
}

fn rect(pdf: &Document, id: ObjectId) -> Result<[f64; 4]> {
    let widget = pdf.get_dictionary(id)?;
    let raw = widget.get_deref(b"Rect", pdf)?.as_array()?;
    ensure!(raw.len() == 4, "Invalid widget");
    let mut xy = [0.; 4];
    for (slot, obj) in xy.iter_mut().zip(raw) {
        *slot = pdf.dereference(obj)?.1.as_float()? as f64;
        ensure!(slot.is_finite(), "Invalid widget");
    }
    Ok(xy)
}

// Rewriting a PDF invalidates byte-range signatures, even when the edit
// only moves a page. Some producers omit the optional AcroForm SigFlags.
pub fn check_editable(pdf: &Document) -> Result<()> {
    let catalog = pdf.catalog()?;
    ensure!(
        !pdf.is_encrypted() && !catalog.has(b"Perms"),
        "Cannot rewrite a protected PDF"
    );
    if !catalog.has(b"AcroForm") {
        return Ok(());
    }
    let form = catalog.get_deref(b"AcroForm", pdf)?.as_dict()?;
    ensure!(!form.has(b"XFA"), "Cannot rewrite an XFA form");
    let flagged = form.has(b"SigFlags") && form.get_deref(b"SigFlags", pdf)?.as_i64()? & 3 != 0;
    let signed = pdf
        .objects
        .values()
        .filter_map(|obj| obj.as_dict().ok())
        .any(|dict| {
            let signature = |d: &Dictionary| d.has(b"ByteRange") && d.has(b"Contents");
            signature(dict)
                || dict
                    .get(b"V")
                    .and_then(Object::as_dict)
                    .is_ok_and(signature)
        });
    ensure!(!flagged && !signed, "Cannot rewrite a signed PDF");
    Ok(())
}

fn check_form(pdf: &Document) -> Result<()> {
    check_editable(pdf)?;
    pdf.catalog()?.get_deref(b"AcroForm", pdf)?.as_dict()?;
    Ok(())
}

pub fn visible(doc: &Pdf, page: usize) -> Vec<Field> {
    let p = &doc.pages()[page];
    let Some(annotations) = p.raw().get::<Array>(b"Annots") else {
        return Vec::new();
    };
    if !annotations.filter_iter::<Dict>().any(|a| {
        a.get::<Name>(b"Subtype")
            .is_some_and(|s| s.as_str() == "Widget")
    }) {
        return Vec::new();
    }
    let Ok(pdf) = Document::load_mem(doc.data().as_ref()) else {
        return Vec::new();
    };
    if check_form(&pdf).is_err() {
        return Vec::new();
    }
    let Some(id) = pdf.page_iter().nth(page) else {
        return Vec::new();
    };
    let Ok(annots) = pdf
        .get_dictionary(id)
        .and_then(|p| p.get_deref(b"Annots", &pdf))
        .and_then(Object::as_array)
    else {
        return Vec::new();
    };
    let [a, b, c, d, e, f] = p.initial_transform(true).as_coeffs();
    let (width, height) = p.render_dimensions();
    annots
        .iter()
        .filter_map(|obj| {
            let id = obj.as_reference().ok()?;
            let kind = kind(&pdf, id).ok()?;
            let [x, y, r, t] = rect(&pdf, id).ok()?;
            let tx = |x, y| {
                [
                    ((a * x + c * y + e) / width as f64) as f32,
                    ((b * x + d * y + f) / height as f64) as f32,
                ]
            };
            let [x, y] = tx(x, y);
            let [r, t] = tx(r, t);
            let rect = [x.min(r), y.min(t), x.max(r), y.max(t)];
            let label = [b"TU".as_slice(), b"T"]
                .into_iter()
                .find_map(|key| {
                    inherited(&pdf, id, key).and_then(|obj| lopdf::decode_text_string(obj).ok())
                })
                .unwrap_or_else(|| format!("Field {}", id.0));
            let button = kind == b"Btn";
            let choices = if kind == b"Ch" {
                options(&pdf, id).ok()?
            } else {
                Vec::new()
            };
            let value = if button {
                let active = pdf
                    .get_dictionary(id)
                    .ok()?
                    .get(b"AS")
                    .and_then(Object::as_name)
                    .unwrap_or(b"Off");
                if active == b"Off" {
                    "☐".into()
                } else {
                    "☑".into()
                }
            } else {
                let raw = inherited(&pdf, id, b"V")
                    .and_then(|v| lopdf::decode_text_string(v).ok())
                    .unwrap_or_default();
                choices
                    .iter()
                    .find(|(v, _)| v == &raw)
                    .map(|(_, v)| v.clone())
                    .unwrap_or(raw)
            };
            Some(Field {
                id,
                label,
                value,
                rect,
                button,
                choices: choices.into_iter().map(|(_, s)| s).collect(),
            })
        })
        .collect()
}

fn states<'a>(pdf: &'a Document, widget: &'a Dictionary) -> Result<&'a Dictionary> {
    Ok(widget
        .get_deref(b"AP", pdf)?
        .as_dict()?
        .get_deref(b"N", pdf)?
        .as_dict()?)
}

impl Edit {
    pub fn apply(&self, pdf: &mut Document) -> Result<()> {
        check_form(pdf)?;
        let id = self.widget;
        let kind = kind(pdf, id)?.to_vec();
        let flags = flags(pdf, id)?;
        let widget = pdf.get_dictionary(id)?;
        let field = if widget.has(b"T") || !widget.has(b"Parent") {
            id
        } else {
            widget.get(b"Parent")?.as_reference()?
        };
        let dict = pdf.get_dictionary(field)?;
        let kids = if dict.has(b"Kids") {
            dict.get_deref(b"Kids", pdf)?
                .as_array()?
                .iter()
                .map(Object::as_reference)
                .collect::<lopdf::Result<Vec<_>>>()?
        } else {
            vec![id]
        };
        ensure!(kids.contains(&id), "Missing form widget");
        if kind == b"Btn" {
            let on = states(pdf, widget)?
                .iter()
                .find(|(key, _)| key.as_slice() != b"Off")
                .context("Missing checked appearance")?
                .0
                .clone();
            let radio = flags & (1 << 15) != 0;
            let checked = widget
                .get(b"AS")
                .and_then(Object::as_name)
                .is_ok_and(|s| s == on);
            let new = if checked && (!radio || flags & (1 << 14) == 0) {
                b"Off".to_vec()
            } else {
                on
            };
            for child in kids {
                let states = states(pdf, pdf.get_dictionary(child)?)?;
                let selected =
                    (!radio || child == id || flags & (1 << 25) != 0) && states.has(&new);
                let state = if selected {
                    new.clone()
                } else {
                    b"Off".to_vec()
                };
                ensure!(states.has(&state), "Missing field appearance");
                pdf.get_object_mut(child)?
                    .as_dict_mut()?
                    .set("AS", Object::Name(state));
            }
            pdf.get_object_mut(field)?
                .as_dict_mut()?
                .set("V", Object::Name(new));
            return Ok(());
        }
        if let Some(max) = inherited(pdf, id, b"MaxLen") {
            ensure!(
                self.value.chars().count() as i64 <= max.as_i64()?,
                "Field is too long"
            );
        }
        let choices = if kind == b"Ch" {
            options(pdf, id)?
        } else {
            Vec::new()
        };
        let choice = choices.iter().position(|(_, s)| s == &self.value);
        ensure!(
            kind != b"Ch" || choice.is_some() || flags & (1 << 18) != 0,
            "Select a listed value"
        );
        let value = choice.map_or(&self.value, |i| &choices[i].0);
        for child in kids {
            appearance(pdf, child, &self.value)?;
        }
        let dict = pdf.get_object_mut(field)?.as_dict_mut()?;
        dict.set("V", lopdf::text_string(value));
        if kind == b"Ch" {
            dict.remove(b"I");
            if let Some(i) = choice {
                dict.set("I", vec![Object::Integer(i as i64)]);
            }
        }
        Ok(())
    }
}

// Emit a clipped, self-contained normal appearance. Hex strings keep typed
// punctuation out of the PDF operators. Reject text the base font can't draw.
pub fn latin_hex(value: &str) -> Result<String> {
    let mut hex = String::new();
    for c in value.chars() {
        ensure!(
            (' '..='~').contains(&c) || ('\u{a0}'..='ÿ').contains(&c),
            "Enter a single line of Latin text"
        );
        write!(hex, "{:02X}", c as u32)?;
    }
    Ok(hex)
}

fn appearance(pdf: &mut Document, widget: ObjectId, value: &str) -> Result<()> {
    let [x, y, r, t] = rect(pdf, widget)?;
    let (w, h) = ((r - x).abs(), (t - y).abs());
    ensure!(w > 2. && h > 2., "Invalid field size");
    let hex = latin_hex(value)?;
    let size = (h * 0.7)
        .min(12.)
        .min((w - 4.).max(1.) / value.chars().count().max(1) as f64);
    let y = (h - size) * 0.5 + size * 0.19;
    let content = format!("q 0 0 {w} {h} re W n BT /Helv {size} Tf 0 g 2 {y} Td <{hex}> Tj ET Q");
    let font = dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"};
    let stream = Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),w.into(),h.into()],
            "Resources"=>dictionary!{"Font"=>dictionary!{"Helv"=>font}}
        },
        content.into_bytes(),
    );
    let ap = pdf.add_object(stream);
    pdf.get_object_mut(widget)?
        .as_dict_mut()?
        .set("AP", dictionary! {"N"=>ap});
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Document, Object, Result, Stream, dictionary};
    use crate::picture::Picture;
    type View = Picture<Vec<u8>>;

    fn fixture(print: bool) -> Result<Vec<u8>> {
        let mut pdf = Document::with_version("1.7");
        let pages = pdf.new_object_id();
        let page = pdf.new_object_id();
        let text = pdf.new_object_id();
        let widget=pdf.add_object(dictionary!{
            "Type"=>"Annot","Subtype"=>"Widget","Parent"=>text,"P"=>page,"Rect"=>vec![20.into(),200.into(),190.into(),225.into()]
        });
        pdf.objects.insert(text,dictionary!{"FT"=>"Tx","T"=>lopdf::text_string("Name"),"MaxLen"=>18,"Kids"=>vec![widget.into()]}.into());
        let mut states = lopdf::Dictionary::new();
        for (name, ops) in [("Off", ""), ("Paid", "0 0 15 15 re f")] {
            let appearance=pdf.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),15.into(),15.into()]},ops.as_bytes().to_vec()));
            states.set(name, appearance);
        }
        let check=pdf.add_object(dictionary!{"FT"=>"Btn","T"=>lopdf::text_string("Paid"),"Subtype"=>"Widget","P"=>page,"Rect"=>vec![20.into(),150.into(),35.into(),165.into()],"AP"=>dictionary!{"N"=>states},"AS"=>"Off","V"=>"Off"});
        let choice=pdf.add_object(dictionary!{"FT"=>"Ch","T"=>lopdf::text_string("City"),"Subtype"=>"Widget","P"=>page,"Rect"=>vec![20.into(),100.into(),190.into(),125.into()],"Ff"=>1<<17,
            "Opt"=>vec![Object::Array(vec![lopdf::text_string("ny"),lopdf::text_string("New York")]),lopdf::text_string("Paris")]});
        let locked=pdf.add_object(dictionary!{"FT"=>"Tx","T"=>lopdf::text_string("Locked"),"Ff"=>1,"Subtype"=>"Widget","P"=>page,"Rect"=>vec![20.into(),20.into(),190.into(),45.into()],"F"=>2});
        pdf.objects.insert(page,dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),300.into(),300.into()],"Resources"=>dictionary!{},"Annots"=>vec![widget.into(),check.into(),choice.into(),locked.into()]}.into());
        pdf.objects.insert(
            pages,
            dictionary! {"Type"=>"Pages","Count"=>1,"Kids"=>vec![page.into()]}.into(),
        );
        let catalog=pdf.add_object(dictionary!{"Type"=>"Catalog","Pages"=>pages,"AcroForm"=>dictionary!{"Fields"=>vec![text.into(),check.into(),choice.into(),locked.into()]}});
        if print {
            for id in [widget, check, choice] {
                pdf.get_object_mut(id)?.as_dict_mut()?.set("F", 4);
            }
        }
        pdf.trailer.set("Root", catalog);
        let mut data = Vec::new();
        pdf.save_to(&mut data)?;
        Ok(data)
    }

    #[test]
    fn fields_keep_values_and_appearances_across_history_and_save() -> Result<()> {
        let mut p = View::open("pdf", fixture(true)?.into())?;
        assert_eq!(p.fields.len(), 3);
        assert_eq!(p.fields[0].label, "Name");
        assert!((p.fields[0].rect[1] - 0.25).abs() < 0.01);
        let blank = p.image.clone();
        p.fill_field(0, "A (résumé)")?;
        assert!(blank != p.image, "Text should be visible");
        let before = p.image.clone();
        p.fill_field(1, "")?;
        assert!(
            before != p.image,
            "The custom check appearance should be visible"
        );
        p.fill_field(2, "New York")?;
        let saved = p.bytes("pdf")?;
        p.mark_saved();
        assert!(!p.dirty());
        let restored = View::open("pdf", saved.clone().into())?;
        assert_eq!(restored.fields[0].value, "A (résumé)");
        assert_eq!(restored.fields[1].value, "☑");
        assert_eq!(restored.fields[2].value, "New York");
        let raw = Document::load_mem(&saved)?;
        assert_eq!(
            lopdf::decode_text_string(raw.get_dictionary(restored.fields[2].id)?.get(b"V")?)?,
            "ny"
        );
        p.command("Undo")?;
        assert!(p.dirty());
        assert_eq!(p.fields[2].value, "");
        p.command("Redo")?;
        assert!(!p.dirty());
        p.command("Rotate right")?;
        assert_ne!(p.fields[0].rect, restored.fields[0].rect);
        let flat = crate::flatten::copy(&saved)?;
        let copy = View::open("pdf", flat.into())?;
        assert!(copy.fields.is_empty());
        assert!(copy.image != blank);
        Ok(())
    }

    #[test]
    fn non_printing_fields_remain_interactive_but_do_not_print() -> Result<()> {
        let mut view = View::open("pdf", fixture(false)?.into())?;
        let blank = view.image.clone();
        view.fill_field(0, "screen only")?;
        let saved = view.bytes("pdf")?;
        let reopened = View::open("pdf", saved.clone().into())?;
        assert_eq!(reopened.fields[0].value, "screen only");
        assert!(reopened.image != blank);
        let flat = crate::flatten::copy(&saved)?;
        let printed = View::open("pdf", flat.into())?;
        assert!(printed.image == blank);
        assert!(printed.fields.is_empty());
        Ok(())
    }

    #[test]
    fn signed_and_xfa_forms_refuse_edits() -> Result<()> {
        for signed in [true, false] {
            let mut pdf = Document::load_mem(&fixture(true)?)?;
            let id = pdf.trailer.get(b"Root")?.as_reference()?;
            let form = pdf
                .get_object_mut(id)?
                .as_dict_mut()?
                .get_mut(b"AcroForm")?
                .as_dict_mut()?;
            if signed {
                let id = form.get(b"Fields")?.as_array()?[0].as_reference()?;
                let field = pdf.get_object_mut(id)?.as_dict_mut()?;
                field.set("FT", "Sig");
                field.set(
                    "V",
                    dictionary! {
                        "Type"=>"Sig", "ByteRange"=>vec![0.into(),10.into()],
                        "Contents"=>Object::string_literal("sig")
                    },
                );
            } else {
                form.set("XFA", Object::string_literal("xml"));
            }
            let mut bytes = Vec::new();
            pdf.save_to(&mut bytes)?;
            let mut p = View::open("pdf", bytes.clone().into())?;
            assert!(p.fields.is_empty());
            assert!(p.command("Rotate right").is_err());
            assert!(!p.dirty());
            assert!(p.bytes("pdf")? == bytes);
        }
        Ok(())
    }

    #[test]
    fn invalid_form_values_leave_the_file_unchanged() -> Result<()> {
        let bytes = fixture(true)?;
        let mut p = View::open("pdf", bytes.clone().into())?;
        assert!(p.fill_field(0, "too long to fit in this field").is_err());
        assert!(p.fill_field(2, "not a choice").is_err());
        assert!(p.fill_field(3, "locked").is_err());
        assert!(!p.dirty());
        assert!(p.bytes("pdf")? == bytes);
        Ok(())
    }
}

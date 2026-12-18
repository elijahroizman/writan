// AcroForm fields. Reading uses the already parsed document, so moving
// between pages never parses the file again. A fill is an edit replayed on
// the original bytes: it sets the field's value on the field dictionary that
// owns it, updates every widget of the field and writes new appearances, so
// the value shows in other readers and survives flattening.
use anyhow::{Context, Result, bail, ensure};
use hayro::hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, Object as PdfObject, Rect as PdfRect, String as PdfString},
};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Text {
        multiline: bool,
        password: bool,
        comb: bool,
    },
    Check,
    Radio,
    Combo {
        editable: bool,
    },
    List,
    Signature,
}

#[derive(Clone, Debug)]
pub struct Field {
    /// The widget's object.
    pub id: (u32, u16),
    pub name: String,
    pub label: String,
    pub kind: FieldKind,
    pub value: String,
    pub checked: bool,
    /// Export value and label of each choice.
    pub options: Vec<(String, String)>,
    pub selected: Option<usize>,
    /// The most characters a text field holds.
    pub max_len: Option<usize>,
    pub font_size: f32,
    /// Left, top, right and bottom in display points.
    pub rect: [f32; 4],
}
impl Field {
    pub fn filled(&self) -> bool {
        match self.kind {
            FieldKind::Check | FieldKind::Radio => self.checked,
            FieldKind::Combo { .. } | FieldKind::List => self.selected.is_some(),
            FieldKind::Signature => false,
            FieldKind::Text { .. } => !self.value.trim().is_empty(),
        }
    }
    /// Radio buttons in a group share a name and count once.
    pub fn group(&self) -> String {
        if self.name.is_empty() {
            format!("{} {}", self.id.0, self.id.1)
        } else {
            self.name.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Checked(bool),
    Choice(usize),
}

#[derive(Clone, PartialEq)]
pub struct Edit {
    pub widget: (u32, u16),
    pub value: Value,
}

const READ_ONLY: u32 = 1;
const MULTILINE: u32 = 1 << 12;
const PASSWORD: u32 = 1 << 13;
const NO_TOGGLE_OFF: u32 = 1 << 14;
const RADIO: u32 = 1 << 15;
const PUSH: u32 = 1 << 16;
const COMBO: u32 = 1 << 17;
const EDIT: u32 = 1 << 18;
const FILE: u32 = 1 << 20;
const MULTI_SELECT: u32 = 1 << 21;
const COMB: u32 = 1 << 24;
const IN_UNISON: u32 = 1 << 25;

fn text(s: &PdfString) -> String {
    lopdf::decode_text_string(&Object::string_literal(s.as_bytes())).unwrap_or_default()
}
// The nearest of the field's ancestors that sets a key.
fn owner<'a>(dict: &Dict<'a>, key: &[u8]) -> Option<Dict<'a>> {
    let mut node = dict.clone();
    for _ in 0..32 {
        if node.contains_key(key) {
            return Some(node);
        }
        node = node.get::<Dict>(b"Parent")?;
    }
    None
}
// A value inherited from the field's ancestors.
macro_rules! inherited {
    ($dict:expr, $key:expr, $t:ty) => {
        owner($dict, $key).and_then(|n| n.get::<$t>($key))
    };
}
fn full_name(dict: &Dict) -> String {
    let mut parts = vec![];
    let mut node = Some(dict.clone());
    for _ in 0..32 {
        let Some(n) = node else { break };
        if let Some(t) = n.get::<PdfString>(b"T") {
            parts.push(text(&t));
        }
        node = n.get::<Dict>(b"Parent");
    }
    parts.reverse();
    parts.join(".")
}
fn font_size(da: Option<PdfString>) -> f32 {
    let da = da.map(|s| String::from_utf8_lossy(s.as_bytes()).into_owned());
    let words = da
        .as_deref()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>();
    words
        .windows(2)
        .find(|w| w[1] == "Tf")
        .and_then(|w| w[0].parse::<f32>().ok())
        .filter(|s| s.is_finite() && *s >= 0. && *s < 200.)
        .unwrap_or(0.)
}
/// The fields on a page that can be filled, in the page's order.
pub fn visible(pdf: &Pdf, index: usize) -> Vec<Field> {
    let Some(page) = pdf.pages().get(index) else {
        return vec![];
    };
    let Some(list) = page.raw().get::<Array>(b"Annots") else {
        return vec![];
    };
    let xref = pdf.xref();
    let form = xref
        .get::<Dict>(xref.root_id())
        .and_then(|c| c.get::<Dict>(b"AcroForm"));
    let Some(form) = form else {
        return vec![];
    };
    let default_da = form.get::<PdfString>(b"DA");
    let [a, b, c, d, e, f] = page.initial_transform(true).as_coeffs();
    let shown = |x: f64, y: f64| [(a * x + c * y + e) as f32, (b * x + d * y + f) as f32];
    let mut fields = vec![];
    for widget in list.iter::<PdfObject>().take(5000) {
        let PdfObject::Dict(widget) = widget else {
            continue;
        };
        if widget
            .get::<Name>(b"Subtype")
            .is_none_or(|s| s.as_str() != "Widget")
        {
            continue;
        }
        let Some(id) = widget.obj_id() else { continue };
        let flags = widget.get::<u32>(b"F").unwrap_or(0);
        if flags & (1 | 2 | 32 | 64 | 128) != 0 {
            continue;
        }
        let ff = inherited!(&widget, b"Ff", u32).unwrap_or(0);
        if ff & READ_ONLY != 0 {
            continue;
        }
        let Some(ft) = inherited!(&widget, b"FT", Name) else {
            continue;
        };
        let kind = match ft.as_str() {
            "Btn" if ff & PUSH != 0 => continue,
            "Btn" if ff & RADIO != 0 => FieldKind::Radio,
            "Btn" => FieldKind::Check,
            "Tx" if ff & FILE != 0 => continue,
            "Tx" => FieldKind::Text {
                multiline: ff & MULTILINE != 0,
                password: ff & PASSWORD != 0,
                comb: ff & COMB != 0,
            },
            "Ch" if ff & COMBO != 0 => FieldKind::Combo {
                editable: ff & EDIT != 0,
            },
            "Ch" if ff & MULTI_SELECT != 0 => continue,
            "Ch" => FieldKind::List,
            "Sig" => FieldKind::Signature,
            _ => continue,
        };
        let Some(PdfRect { x0, y0, x1, y1 }) = widget.get::<PdfRect>(b"Rect") else {
            continue;
        };
        let p = [shown(x0, y0), shown(x1, y1)];
        let rect = [
            p[0][0].min(p[1][0]),
            p[0][1].min(p[1][1]),
            p[0][0].max(p[1][0]),
            p[0][1].max(p[1][1]),
        ];
        if !rect.iter().all(|v| v.is_finite()) || rect[2] - rect[0] < 1. || rect[3] - rect[1] < 1. {
            continue;
        }
        let options = inherited!(&widget, b"Opt", Array)
            .map(|opts| {
                opts.iter::<PdfObject>()
                    .take(1000)
                    .filter_map(|o| match o {
                        PdfObject::String(s) => Some((text(&s), text(&s))),
                        PdfObject::Array(pair) => {
                            let mut it = pair.iter::<PdfString>();
                            let export = it.next()?;
                            let label = it.next().unwrap_or_else(|| export.clone());
                            Some((text(&export), text(&label)))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let value = match inherited!(&widget, b"V", PdfObject) {
            Some(PdfObject::String(s)) => text(&s),
            Some(PdfObject::Name(n)) => n.as_str().to_string(),
            Some(PdfObject::Array(a)) => a
                .iter::<PdfString>()
                .next()
                .map(|s| text(&s))
                .unwrap_or_default(),
            _ => String::new(),
        };
        let checked = widget
            .get::<Name>(b"AS")
            .is_some_and(|s| s.as_str() != "Off");
        let selected = options.iter().position(|(export, _)| *export == value);
        let name = full_name(&widget);
        let label = inherited!(&widget, b"TU", PdfString)
            .map(|s| text(&s))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| name.clone());
        fields.push(Field {
            id: (
                id.obj_number,
                id.gen_number.clamp(0, u16::MAX as i32) as u16,
            ),
            name,
            label,
            kind,
            value,
            checked,
            options,
            selected,
            max_len: inherited!(&widget, b"MaxLen", u32).map(|n| n as usize),
            font_size: font_size(
                inherited!(&widget, b"DA", PdfString).or_else(|| default_da.clone()),
            ),
            rect,
        });
    }
    fields
}

/// Whether the document has fields at all, read from the catalog.
pub fn has_form(pdf: &Pdf) -> bool {
    let xref = pdf.xref();
    xref.get::<Dict>(xref.root_id())
        .and_then(|c| c.get::<Dict>(b"AcroForm"))
        .and_then(|f| f.get::<Array>(b"Fields"))
        .is_some_and(|f| f.iter::<PdfObject>().next().is_some())
}

fn lo_inherited<'a>(pdf: &'a Document, mut id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    for _ in 0..32 {
        let node = pdf.get_dictionary(id).ok()?;
        if node.has(key) {
            return node.get_deref(key, pdf).ok();
        }
        id = node.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}
fn lo_flags(pdf: &Document, id: ObjectId) -> i64 {
    lo_inherited(pdf, id, b"Ff")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0)
}
fn lo_options(pdf: &Document, id: ObjectId) -> Result<Vec<(String, String)>> {
    let Some(list) = lo_inherited(pdf, id, b"Opt") else {
        return Ok(Vec::new());
    };
    list.as_array()?
        .iter()
        .map(|item| match pdf.dereference(item)?.1 {
            Object::Array(pair) if !pair.is_empty() => {
                let export = lopdf::decode_text_string(pdf.dereference(&pair[0])?.1)?;
                let label = match pair.get(1) {
                    Some(l) => lopdf::decode_text_string(pdf.dereference(l)?.1)?,
                    None => export.clone(),
                };
                Ok((export, label))
            }
            other => {
                let s = lopdf::decode_text_string(other)?;
                Ok((s.clone(), s))
            }
        })
        .collect()
}
fn lo_rect(pdf: &Document, id: ObjectId) -> Result<[f64; 4]> {
    let raw = pdf
        .get_dictionary(id)?
        .get_deref(b"Rect", pdf)?
        .as_array()?;
    ensure!(raw.len() == 4, "Invalid widget");
    let mut xy = [0.; 4];
    for (slot, obj) in xy.iter_mut().zip(raw) {
        *slot = pdf.dereference(obj)?.1.as_float()? as f64;
        ensure!(slot.is_finite(), "Invalid widget");
    }
    Ok([
        xy[0].min(xy[2]),
        xy[1].min(xy[3]),
        xy[0].max(xy[2]),
        xy[1].max(xy[3]),
    ])
}
fn states(pdf: &Document, widget: ObjectId) -> Result<Vec<Vec<u8>>> {
    let ap = pdf
        .get_dictionary(widget)?
        .get_deref(b"AP", pdf)?
        .as_dict()?;
    Ok(ap
        .get_deref(b"N", pdf)?
        .as_dict()?
        .iter()
        .map(|(k, _)| k.clone())
        .collect())
}

// Hybrid forms keep an XFA copy of the values that other readers prefer.
// Once the AcroForm values change, that copy is stale, so it goes.
fn drop_xfa(pdf: &mut Document) -> Result<()> {
    let root = pdf.trailer.get(b"Root")?.as_reference()?;
    let form = match pdf.get_dictionary(root)?.get(b"AcroForm")? {
        Object::Reference(id) => *id,
        _ => {
            let catalog = pdf.get_object_mut(root)?.as_dict_mut()?;
            catalog.get_mut(b"AcroForm")?.as_dict_mut()?.remove(b"XFA");
            return Ok(());
        }
    };
    pdf.get_object_mut(form)?.as_dict_mut()?.remove(b"XFA");
    Ok(())
}

impl Edit {
    pub fn apply(&self, pdf: &mut Document) -> Result<()> {
        let id = self.widget;
        let widget = pdf.get_dictionary(id).context("This form field is gone")?;
        ensure!(
            widget.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Widget"),
            "Not a form field"
        );
        let flags = lo_flags(pdf, id);
        ensure!(flags & READ_ONLY as i64 == 0, "This field is read-only");
        let kind = lo_inherited(pdf, id, b"FT")
            .context("Missing field type")?
            .as_name()?
            .to_vec();
        // The field that owns the value: the widget itself when it is
        // merged with its field, otherwise its parent.
        let field = if widget.has(b"T") || !widget.has(b"Parent") {
            id
        } else {
            widget.get(b"Parent")?.as_reference()?
        };
        let kids = {
            let dict = pdf.get_dictionary(field)?;
            if dict.has(b"Kids") {
                dict.get_deref(b"Kids", pdf)?
                    .as_array()?
                    .iter()
                    .filter_map(|o| o.as_reference().ok())
                    .collect::<Vec<_>>()
            } else {
                vec![id]
            }
        };
        ensure!(kids.contains(&id), "Missing form widget");
        drop_xfa(pdf)?;
        match (&self.value, kind.as_slice()) {
            (Value::Checked(on), b"Btn") => {
                let radio = flags & RADIO as i64 != 0;
                let own = states(pdf, id)?
                    .into_iter()
                    .find(|s| s != b"Off")
                    .context("Missing checked appearance")?;
                if !on && radio && flags & NO_TOGGLE_OFF as i64 != 0 {
                    return Ok(());
                }
                let value = if *on { own.clone() } else { b"Off".to_vec() };
                for child in kids {
                    let states = states(pdf, child)?;
                    // Radio buttons with the same state turn on together only
                    // when the field says so.
                    let same = !radio || child == id || flags & IN_UNISON as i64 != 0;
                    let state = if *on && same && states.contains(&own) {
                        own.clone()
                    } else {
                        b"Off".to_vec()
                    };
                    pdf.get_object_mut(child)?
                        .as_dict_mut()?
                        .set("AS", Object::Name(state));
                }
                pdf.get_object_mut(field)?
                    .as_dict_mut()?
                    .set("V", Object::Name(value));
            }
            (Value::Choice(i), b"Ch") => {
                let options = lo_options(pdf, id)?;
                let (export, label) = options.get(*i).context("Select a listed value")?.clone();
                for child in &kids {
                    appearance(pdf, *child, &label, flags)?;
                }
                let dict = pdf.get_object_mut(field)?.as_dict_mut()?;
                dict.set("V", lopdf::text_string(&export));
                dict.set("I", vec![Object::Integer(*i as i64)]);
            }
            (Value::Text(text), b"Tx" | b"Ch") => {
                if kind == b"Ch" {
                    ensure!(flags & EDIT as i64 != 0, "Select a listed value");
                }
                if let Some(max) = lo_inherited(pdf, id, b"MaxLen") {
                    ensure!(
                        text.chars().count() as i64 <= max.as_i64()?,
                        "This field holds up to {} characters",
                        max.as_i64()?
                    );
                }
                ensure!(
                    flags & MULTILINE as i64 != 0 || !text.contains('\n'),
                    "Enter a single line"
                );
                for child in &kids {
                    appearance(pdf, *child, text, flags)?;
                }
                let dict = pdf.get_object_mut(field)?.as_dict_mut()?;
                dict.set("V", lopdf::text_string(text));
                dict.remove(b"I");
            }
            _ => bail!("This field takes another kind of value"),
        }
        Ok(())
    }
}

/// Draws a filled text or choice field's value again, for flattening.
pub fn redraw(pdf: &mut Document, widget: ObjectId) -> Result<()> {
    let kind = lo_inherited(pdf, widget, b"FT")
        .context("Missing field type")?
        .as_name()?
        .to_vec();
    ensure!(
        kind == b"Tx" || kind == b"Ch",
        "Only text and choices are drawn"
    );
    let value = lo_inherited(pdf, widget, b"V")
        .and_then(|v| lopdf::decode_text_string(v).ok())
        .unwrap_or_default();
    ensure!(!value.is_empty(), "Nothing to draw");
    let shown = if kind == b"Ch" {
        lo_options(pdf, widget)?
            .into_iter()
            .find(|(export, _)| *export == value)
            .map_or(value, |(_, label)| label)
    } else {
        value
    };
    let flags = lo_flags(pdf, widget);
    appearance(pdf, widget, &shown, flags)
}

// Emit hex strings, so typed punctuation never reaches the PDF operators.
// The standard font only draws Latin text.
pub fn latin_hex(value: &str) -> Result<String> {
    let mut hex = String::new();
    for c in value.chars() {
        let code = match c {
            ' '..='~' | '\u{a0}'..='ÿ' => c as u32,
            '€' => 0x80,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            '•' => 0x95,
            '–' => 0x96,
            '—' => 0x97,
            '…' => 0x85,
            _ => bail!("Use Latin letters, digits and punctuation"),
        };
        write!(hex, "{code:02X}")?;
    }
    Ok(hex)
}

/// Helvetica's widths for printable ASCII, in thousandths of the size.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
/// How wide text is in Helvetica at a size, in points.
pub fn helvetica_width(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|c| match c as u32 {
            32..=126 => HELVETICA[c as usize - 32] as f32,
            _ => 556.,
        })
        .sum::<f32>()
        * size
        / 1000.
}

// Break text into lines that fit a width.
fn wrap(text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines = vec![];
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && helvetica_width(&candidate, size) > width {
                lines.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = candidate;
            }
        }
        lines.push(line);
    }
    lines
}

fn appearance(pdf: &mut Document, widget: ObjectId, value: &str, flags: i64) -> Result<()> {
    let [x, y, r, t] = lo_rect(pdf, widget)?;
    let (w, h) = ((r - x) as f32, (t - y) as f32);
    ensure!(w > 1. && h > 1., "Invalid field size");
    let da = lo_inherited(pdf, widget, b"DA")
        .and_then(|o| o.as_str().ok())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .unwrap_or_default();
    let words = da.split_whitespace().collect::<Vec<_>>();
    let wanted = words
        .windows(2)
        .find(|w| w[1] == "Tf")
        .and_then(|w| w[0].parse::<f32>().ok())
        .filter(|s| s.is_finite() && *s > 0. && *s < 200.);
    let color = words
        .windows(4)
        .find(|w| w[3] == "rg")
        .map(|w| format!("{} {} {} rg", w[0], w[1], w[2]))
        .or_else(|| {
            words
                .windows(2)
                .find(|w| w[1] == "g")
                .map(|w| format!("{} g", w[0]))
        })
        .unwrap_or_else(|| "0 g".into());
    let align = lo_inherited(pdf, widget, b"Q")
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0);
    let multiline = flags & MULTILINE as i64 != 0;
    let shown = if flags & PASSWORD as i64 != 0 {
        "*".repeat(value.chars().count())
    } else {
        value.to_string()
    };
    let mut ops = String::from("/Tx BMC q ");
    // Keep the field's own background and border.
    let mk = pdf
        .get_dictionary(widget)?
        .get_deref(b"MK", pdf)
        .and_then(Object::as_dict)
        .ok()
        .cloned();
    let fill = |key: &[u8]| -> Option<String> {
        let c = mk.as_ref()?.get(key).ok()?.as_array().ok()?;
        let v = c
            .iter()
            .filter_map(|o| o.as_float().ok())
            .collect::<Vec<_>>();
        match v.len() {
            1 => Some(format!("{} g", v[0])),
            3 => Some(format!("{} {} {} rg", v[0], v[1], v[2])),
            _ => None,
        }
    };
    if let Some(bg) = fill(b"BG") {
        write!(ops, "{bg} 0 0 {w} {h} re f ")?;
    }
    if let Some(bc) = fill(b"BC") {
        let stroke = bc.replace(" rg", " RG").replace(" g", " G");
        write!(ops, "{stroke} 1 w 0.5 0.5 {} {} re S ", w - 1., h - 1.)?;
    }
    write!(ops, "1 1 {} {} re W n BT {color} ", w - 2., h - 2.)?;
    let max_len = lo_inherited(pdf, widget, b"MaxLen").and_then(|o| o.as_i64().ok());
    if flags & COMB as i64 != 0
        && let Some(cells) = max_len.filter(|n| *n > 0)
    {
        let cell = w / cells as f32;
        let size = wanted.unwrap_or((h * 0.7).min(cell * 1.4).min(12.));
        write!(ops, "/Helv {size} Tf ")?;
        for (i, c) in shown.chars().enumerate() {
            let s = c.to_string();
            let x = cell * i as f32 + (cell - helvetica_width(&s, size)) / 2.;
            let y = (h - size) / 2. + size * 0.22;
            write!(ops, "1 0 0 1 {x:.2} {y:.2} Tm <{}> Tj ", latin_hex(&s)?)?;
        }
    } else if multiline {
        let size = wanted.unwrap_or(10.);
        write!(ops, "/Helv {size} Tf ")?;
        let mut baseline = h - 2. - size;
        for line in wrap(&shown, size, w - 4.) {
            let width = helvetica_width(&line, size);
            let x = match align {
                1 => (w - width) / 2.,
                2 => w - 2. - width,
                _ => 2.,
            };
            write!(
                ops,
                "1 0 0 1 {x:.2} {baseline:.2} Tm <{}> Tj ",
                latin_hex(&line)?
            )?;
            baseline -= size * 1.15;
        }
    } else {
        let fit = (w - 4.).max(1.) / helvetica_width(&shown, 1.).max(1.);
        let size = wanted.unwrap_or((h * 0.7).min(12.).min(fit.max(4.)));
        let width = helvetica_width(&shown, size);
        let x = match align {
            1 => (w - width) / 2.,
            2 => w - 2. - width,
            _ => 2.,
        };
        let y = (h - size) / 2. + size * 0.22;
        write!(
            ops,
            "/Helv {size} Tf 1 0 0 1 {x:.2} {y:.2} Tm <{}> Tj ",
            latin_hex(&shown)?
        )?;
    }
    ops.push_str("ET Q EMC");
    let font = dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"};
    let stream = Stream::new(
        dictionary! {
            "Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),w.into(),h.into()],
            "Resources"=>dictionary!{"Font"=>dictionary!{"Helv"=>font}}
        },
        ops.into_bytes(),
    );
    let ap = pdf.add_object(stream);
    pdf.get_object_mut(widget)?
        .as_dict_mut()?
        .set("AP", dictionary! {"N"=>ap});
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Document, Edit, FieldKind, Object, Result, Stream, Value, dictionary};
    use crate::picture::Picture;
    type View = Picture<Vec<u8>>;

    pub fn fixture(print: bool) -> Result<Vec<u8>> {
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
        let fields = p.fields(0);
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0].label, "Name");
        assert!(matches!(fields[0].kind, FieldKind::Text { .. }));
        assert_eq!(fields[1].kind, FieldKind::Check);
        assert_eq!(fields[2].kind, FieldKind::Combo { editable: false });
        // 300 points high, the widget's top at 225.
        assert!((fields[0].rect[1] - 75.).abs() < 0.01);
        let blank = p.image.clone();
        p.fill(
            0,
            Edit {
                widget: fields[0].id,
                value: Value::Text("A (résumé)".into()),
            },
        )?;
        assert!(blank != p.image, "Text should be visible");
        let before = p.image.clone();
        p.fill(
            0,
            Edit {
                widget: fields[1].id,
                value: Value::Checked(true),
            },
        )?;
        assert!(
            before != p.image,
            "The custom check appearance should be visible"
        );
        p.fill(
            0,
            Edit {
                widget: fields[2].id,
                value: Value::Choice(0),
            },
        )?;
        let saved = p.bytes("pdf")?;
        p.mark_saved();
        assert!(!p.dirty());
        let mut restored = View::open("pdf", saved.clone().into())?;
        let again = restored.fields(0);
        assert_eq!(again[0].value, "A (résumé)");
        assert!(again[1].checked);
        assert_eq!(again[2].selected, Some(0));
        assert_eq!(again[2].value, "ny");
        p.command("Undo")?;
        assert!(p.dirty());
        assert_eq!(p.fields(0)[2].selected, None);
        p.command("Redo")?;
        assert!(!p.dirty());
        p.command("Rotate right")?;
        assert_ne!(p.fields(0)[0].rect, again[0].rect);
        let flat = crate::flatten::copy(&saved)?;
        let mut copy = View::open("pdf", flat.into())?;
        assert!(copy.fields(0).is_empty());
        assert!(copy.image != blank);
        Ok(())
    }

    #[test]
    fn non_printing_fields_remain_interactive_but_do_not_print() -> Result<()> {
        let mut view = View::open("pdf", fixture(false)?.into())?;
        let blank = view.image.clone();
        let id = view.fields(0)[0].id;
        view.fill(
            0,
            Edit {
                widget: id,
                value: Value::Text("screen only".into()),
            },
        )?;
        let saved = view.bytes("pdf")?;
        let mut reopened = View::open("pdf", saved.clone().into())?;
        assert_eq!(reopened.fields(0)[0].value, "screen only");
        assert!(reopened.image != blank);
        let flat = crate::flatten::copy(&saved)?;
        let printed = View::open("pdf", flat.into())?;
        assert!(printed.image == blank);
        Ok(())
    }

    #[test]
    fn signed_and_hybrid_xfa_forms_stay_editable() -> Result<()> {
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
            assert_eq!(p.warning().is_some(), signed);
            let check = p.fields(0)[1].id;
            p.fill(
                0,
                Edit {
                    widget: check,
                    value: Value::Checked(true),
                },
            )?;
            let saved = Document::load_mem(&p.bytes("pdf")?)?;
            let root = saved.catalog()?;
            let form = root.get_deref(b"AcroForm", &saved)?.as_dict()?;
            assert!(!form.has(b"XFA"));
        }
        Ok(())
    }

    #[test]
    fn invalid_form_values_leave_the_file_unchanged() -> Result<()> {
        let bytes = fixture(true)?;
        let mut p = View::open("pdf", bytes.clone().into())?;
        let fields = p.fields(0);
        let long = Value::Text("too long to fit in this field".into());
        assert!(
            p.fill(
                0,
                Edit {
                    widget: fields[0].id,
                    value: long
                }
            )
            .is_err()
        );
        assert!(
            p.fill(
                0,
                Edit {
                    widget: fields[2].id,
                    value: Value::Choice(9)
                }
            )
            .is_err()
        );
        assert!(
            p.fill(
                0,
                Edit {
                    widget: fields[2].id,
                    value: Value::Text("Rome".into())
                }
            )
            .is_err()
        );
        assert!(
            p.fill(
                0,
                Edit {
                    widget: (999, 0),
                    value: Value::Checked(true)
                }
            )
            .is_err()
        );
        assert!(!p.dirty());
        assert!(p.bytes("pdf")? == bytes);
        Ok(())
    }

    #[test]
    fn multiline_and_comb_text_fit_their_fields() {
        let lines = super::wrap("one two three four five six", 10., 60.);
        assert!(lines.len() > 1);
        assert!(
            lines
                .iter()
                .all(|l| super::helvetica_width(l, 10.) <= 60. || !l.contains(' '))
        );
        assert!((super::helvetica_width("Hi", 10.) - 9.44).abs() < 1e-3);
        assert!(super::latin_hex("Café – ok").is_ok());
        assert!(super::latin_hex("日本").is_err());
    }
}

#[cfg(test)]
pub mod demo {
    use lopdf::{Dictionary, Document, Object, Stream, dictionary};
    /// A form with one field of every kind Writan fills.
    pub fn every_kind() -> anyhow::Result<Vec<u8>> {
        let mut pdf = Document::with_version("1.7");
        let pages = pdf.new_object_id();
        let page = pdf.new_object_id();
        let rect = |x: i64, y: i64, w: i64, h: i64| {
            vec![x.into(), y.into(), (x + w).into(), (y + h).into()]
        };
        let mut fields = vec![];
        let mut annots = vec![];
        fn add(
            pdf: &mut Document,
            fields: &mut Vec<Object>,
            annots: &mut Vec<Object>,
            dict: Dictionary,
        ) {
            let id = pdf.add_object(dict);
            fields.push(Object::Reference(id));
            annots.push(Object::Reference(id));
        }
        let text = |name: &str, r: Vec<Object>, ff: i64| {
            dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Tx","T"=>Object::string_literal(name),"Rect"=>r,"F"=>4,"Ff"=>ff,"P"=>page,"DA"=>Object::string_literal("/Helv 0 Tf 0 g")}
        };
        add(
            &mut pdf,
            &mut fields,
            &mut annots,
            text("Name", rect(50, 700, 250, 22), 0),
        );
        add(
            &mut pdf,
            &mut fields,
            &mut annots,
            text("Notes", rect(50, 620, 250, 60), 1 << 12),
        );
        let mut comb = text("Code", rect(50, 580, 120, 22), 1 << 24);
        comb.set("MaxLen", 6);
        add(&mut pdf, &mut fields, &mut annots, comb);
        add(
            &mut pdf,
            &mut fields,
            &mut annots,
            text("Secret", rect(200, 580, 100, 22), 1 << 13),
        );
        let state = |pdf: &mut Document, on: &str| {
            let mut states = Dictionary::new();
            for (name, ops) in [
                ("Off", "0.5 G 1 1 12 12 re S"),
                (on, "0.5 G 1 1 12 12 re S 0 g 3 3 8 8 re f"),
            ] {
                let ap = pdf.add_object(Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),14.into(),14.into()]}, ops.as_bytes().to_vec()));
                states.set(name, ap);
            }
            states
        };
        let ap = state(&mut pdf, "Yes");
        add(
            &mut pdf,
            &mut fields,
            &mut annots,
            dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Btn","T"=>Object::string_literal("Agree"),"Rect"=>rect(50, 540, 14, 14),"F"=>4,"P"=>page,"AP"=>dictionary!{"N"=>ap},"AS"=>"Off"},
        );
        let group = pdf.new_object_id();
        let mut kids = vec![];
        for (i, choice) in ["Red", "Green", "Blue"].iter().enumerate() {
            let ap = state(&mut pdf, choice);
            let kid = pdf.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Widget","Parent"=>group,"Rect"=>rect(50 + i as i64 * 40, 500, 14, 14),"F"=>4,"P"=>page,"AP"=>dictionary!{"N"=>ap},"AS"=>"Off"});
            kids.push(Object::Reference(kid));
            annots.push(Object::Reference(kid));
        }
        pdf.objects.insert(group, dictionary! {"FT"=>"Btn","Ff"=>(1<<15)|(1<<14),"T"=>Object::string_literal("Color"),"Kids"=>kids}.into());
        fields.push(Object::Reference(group));
        let options = vec![
            Object::string_literal("Sydney"),
            Object::string_literal("Melbourne"),
            Object::string_literal("Perth"),
        ];
        add(
            &mut pdf,
            &mut fields,
            &mut annots,
            dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Ch","Ff"=>1<<17,"T"=>Object::string_literal("City"),"Opt"=>options.clone(),"Rect"=>rect(50, 450, 150, 22),"F"=>4,"P"=>page,"DA"=>Object::string_literal("/Helv 10 Tf 0 g")},
        );
        add(
            &mut pdf,
            &mut fields,
            &mut annots,
            dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Ch","T"=>Object::string_literal("Office"),"Opt"=>options,"Rect"=>rect(250, 420, 150, 52),"F"=>4,"P"=>page,"DA"=>Object::string_literal("/Helv 10 Tf 0 g")},
        );
        add(
            &mut pdf,
            &mut fields,
            &mut annots,
            dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Sig","T"=>Object::string_literal("Signature"),"Rect"=>rect(50, 350, 200, 40),"F"=>4,"P"=>page},
        );
        let content = pdf.add_object(Stream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf 50 740 Td (Every kind of field) Tj ET".to_vec(),
        ));
        pdf.objects.insert(page, dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()],"Contents"=>content,"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"}}},"Annots"=>annots}.into());
        pdf.objects.insert(
            pages,
            dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}.into(),
        );
        let root = pdf.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages,"AcroForm"=>dictionary!{"Fields"=>fields,"DA"=>Object::string_literal("/Helv 0 Tf 0 g")}});
        pdf.trailer.set("Root", root);
        let mut out = vec![];
        pdf.save_to(&mut out)?;
        Ok(out)
    }

    #[test]
    fn every_kind_of_field_fills() -> anyhow::Result<()> {
        use super::{Edit, FieldKind, Value};
        let bytes = every_kind()?;
        if let Some(dir) = std::env::var_os("WRITAN_PDF_OUT") {
            std::fs::write(std::path::Path::new(&dir).join("forms-demo.pdf"), &bytes)?;
        }
        let mut p = crate::picture::Picture::<Vec<u8>>::open("pdf", bytes.into())?;
        let fields = p.fields(0);
        let kinds = fields.iter().map(|f| f.kind.clone()).collect::<Vec<_>>();
        assert!(kinds.contains(&FieldKind::Radio) && kinds.contains(&FieldKind::List));
        assert!(kinds.contains(&FieldKind::Signature));
        let find = |name: &str| fields.iter().find(|f| f.name == name).unwrap().clone();
        let radios = fields
            .iter()
            .filter(|f| f.kind == FieldKind::Radio)
            .cloned()
            .collect::<Vec<_>>();
        p.fill(
            0,
            Edit {
                widget: find("Notes").id,
                value: Value::Text("Line one\nline two is long enough to wrap".into()),
            },
        )?;
        p.fill(
            0,
            Edit {
                widget: find("Code").id,
                value: Value::Text("AB12".into()),
            },
        )?;
        p.fill(
            0,
            Edit {
                widget: find("Secret").id,
                value: Value::Text("hunter2".into()),
            },
        )?;
        p.fill(
            0,
            Edit {
                widget: radios[1].id,
                value: Value::Checked(true),
            },
        )?;
        p.fill(
            0,
            Edit {
                widget: radios[2].id,
                value: Value::Checked(true),
            },
        )?;
        p.fill(
            0,
            Edit {
                widget: find("City").id,
                value: Value::Choice(2),
            },
        )?;
        p.fill(
            0,
            Edit {
                widget: find("Office").id,
                value: Value::Choice(1),
            },
        )?;
        assert!(
            p.fill(
                0,
                Edit {
                    widget: find("Name").id,
                    value: Value::Text("two\nlines".into())
                }
            )
            .is_err()
        );
        let after = p.fields(0);
        let on = after
            .iter()
            .filter(|f| f.kind == FieldKind::Radio && f.checked)
            .count();
        assert_eq!(on, 1, "one radio button in a group");
        assert_eq!(
            after.iter().find(|f| f.name == "City").unwrap().selected,
            Some(2)
        );
        let text = crate::convert::pdf_text(
            &hayro::hayro_syntax::Pdf::new(crate::flatten::copy(&p.bytes("pdf")?)?).unwrap(),
        )?;
        assert!(
            text.contains("Perth") && text.contains("Melbourne") && text.contains("line two"),
            "{text}"
        );
        assert!(!text.contains("hunter2"), "password fields draw stars");
        Ok(())
    }
}

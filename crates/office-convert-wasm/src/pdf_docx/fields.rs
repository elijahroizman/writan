//! A PDF's form fields as Word's content controls, which can be filled in as the fields could.
//! Each goes through the page's layout as one character of text where the field is.
use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FieldIn {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// `text`, `checkbox`, `radio`, `combo` or `list`.
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    checked: bool,
    #[serde(default)]
    multiline: bool,
    /// The size of its text; 0 when that depends on the field's.
    #[serde(default)]
    size: f64,
    #[serde(default)]
    options: Vec<String>,
}

/// The first of the private characters that stand for fields. Those before are for equations.
const FIRST: u32 = 0x100000;

pub(super) fn stands_for(c: char) -> Option<usize> {
    (FIRST..FIRST + 0xFFFE).contains(&(c as u32)).then(|| (c as u32 - FIRST) as usize)
}

impl FieldIn {
    fn is_check(&self) -> bool {
        matches!(self.kind.as_str(), "checkbox" | "radio")
    }

    fn text_size(&self) -> f64 {
        let fits = (self.h * if self.is_check() { 0.95 } else { 0.7 }).clamp(4.0, 12.0);
        if self.size > 1.0 && !self.is_check() {
            self.size.min(self.h.max(4.0))
        } else {
            fits
        }
    }
}

/// Puts a page's fields in its text.
pub(super) fn find(page: &mut PageIn, out: &mut Vec<FieldIn>) {
    for field in std::mem::take(&mut page.fields) {
        let sound = [field.x, field.y, field.w, field.h].iter().all(|v| v.is_finite()) && field.w > 1.0 && field.h > 1.0;
        let Some(c) = char::from_u32(FIRST + out.len() as u32).filter(|c| sound && stands_for(*c).is_some()) else { continue };
        let size = field.text_size();
        let baseline = if field.multiline { field.y + size } else { field.y + field.h * 0.5 + size * 0.34 };
        page.fragments.push(FragmentIn {
            x: field.x,
            y: baseline - size * 0.8,
            w: field.w,
            h: size,
            baseline,
            size,
            rtl: false,
            ocr: false,
            angle: 0.0,
            spans: vec![SpanIn {
                text: c.to_string(),
                baseline: Some(baseline),
                size,
                x: Some(field.x),
                w: Some(field.w),
                ..Default::default()
            }],
        });
        out.push(field);
    }
}

fn control(field: &FieldIn, id: usize, run: &Run) -> Element {
    let mut pr = Element::new(ns::W, "sdtPr");
    let name: String = xml_text(&field.name).chars().take(64).collect();
    if !name.trim().is_empty() {
        pr.push(Element::new(ns::W, "alias").with_attr(ns::W, "val", name.clone()));
        pr.push(Element::new(ns::W, "tag").with_attr(ns::W, "val", name));
    }
    pr.push(Element::new(ns::W, "id").with_attr(ns::W, "val", (700_000 + id).to_string()));
    let value = xml_text(&field.value);
    let empty = value.trim().is_empty() && !field.is_check();
    if empty {
        pr.push(Element::new(ns::W, "showingPlcHdr"));
    }
    let size = field.text_size();
    let text = match field.kind.as_str() {
        "checkbox" | "radio" => {
            let state = |name: &str, code: &str| {
                Element::new(ns::W14, name).with_attr(ns::W14, "val", code).with_attr(ns::W14, "font", "MS Gothic")
            };
            pr.push(
                Element::new(ns::W14, "checkbox")
                    .with_child(Element::new(ns::W14, "checked").with_attr(ns::W14, "val", if field.checked { "1" } else { "0" }))
                    .with_child(state("checkedState", "2612"))
                    .with_child(state("uncheckedState", "2610")),
            );
            if field.checked { "☒" } else { "☐" }.to_string()
        }
        // (Several of a list's options at once are text: Word's lists hold one.)
        "list" if !empty && !field.options.contains(&field.value) => {
            pr.push(Element::new(ns::W, "text"));
            value
        }
        "combo" | "list" => {
            // One filled in with something else is a box to type in, too.
            let typed = !empty && !field.options.contains(&field.value);
            let mut list = Element::new(ns::W, if typed { "comboBox" } else { "dropDownList" });
            // Word can't open a list that has the same option twice, or an empty one.
            let mut seen = std::collections::HashSet::new();
            for option in field.options.iter().map(|o| xml_text(o)).filter(|o| !o.trim().is_empty()) {
                if !seen.insert(option.clone()) {
                    continue;
                }
                list.push(Element::new(ns::W, "listItem").with_attr(ns::W, "displayText", option.clone()).with_attr(
                    ns::W,
                    "value",
                    option,
                ));
            }
            pr.push(list);
            value
        }
        _ => {
            let mut text = Element::new(ns::W, "text");
            if field.multiline {
                text.set_attr(ns::W, "multiLine", "1");
            }
            pr.push(text);
            value
        }
    };
    // An empty one is as wide as the field, so there's somewhere to click.
    let text = if empty { "\u{2002}".repeat(((field.w * 0.9 / (size * 0.5)) as usize).clamp(1, 60)) } else { text };
    let mut props = Element::new(ns::W, "rPr");
    if field.is_check() {
        let mut fonts = Element::new(ns::W, "rFonts");
        for kind in ["ascii", "eastAsia", "hAnsi"] {
            fonts.set_attr(ns::W, kind, "MS Gothic");
        }
        props.push(fonts);
    } else if let Some(font) = &run.props.font {
        props.push(Element::new(ns::W, "rFonts").with_attr(ns::W, "ascii", font.clone()).with_attr(ns::W, "hAnsi", font.clone()));
    }
    props.push(Element::new(ns::W, "sz").with_attr(ns::W, "val", ((size * 2.0).round() as i64).to_string()));
    let mut content = Element::new(ns::W, "r").with_child(props);
    for (i, line) in text.split(['\r', '\n']).enumerate() {
        if i > 0 {
            content.push(Element::new(ns::W, "br"));
        }
        let mut t = Element::new(ns::W, "t").with_text(line);
        t.set_attr(ns::XML, "space", "preserve");
        content.push(t);
    }
    Element::new(ns::W, "sdt").with_child(pr).with_child(Element::new(ns::W, "sdtContent").with_child(content))
}

/// Puts the fields' controls where their characters are.
pub(super) fn place(content: &mut Vec<Inline>, fields: &[FieldIn]) {
    if !content.iter().any(|i| matches!(i, Inline::Text(r) if r.text.chars().any(|c| stands_for(c).is_some()))) {
        return;
    }
    for inline in std::mem::take(content) {
        let Inline::Text(run) = inline else {
            content.push(inline);
            continue;
        };
        let mut rest = String::new();
        for c in run.text.chars() {
            let Some((id, field)) = stands_for(c).and_then(|i| Some((i, fields.get(i)?))) else {
                rest.push(c);
                continue;
            };
            if !rest.is_empty() {
                content.push(Inline::Text(Run { text: std::mem::take(&mut rest), ..run.clone() }));
            }
            content.push(Inline::Raw { xml: control(field, id, &run) });
        }
        if !rest.is_empty() {
            content.push(Inline::Text(Run { text: rest, ..run }));
        }
    }
}

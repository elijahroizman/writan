//! The placeholders of content controls. Word keeps the text of each as a building block in a document of its own in
//! the package, the glossary, and puts it back when a control is emptied.

use std::hash::{Hash, Hasher};

use office_core::formats::docx::{controls, val};
use office_core::model::{Block, Body, Document, Inline};
use office_core::opc::Package;
use office_core::xml::{ns, Element, XmlDoc};
use office_core::Result;

use crate::view::own_prompt;
use crate::word;

const GLOSSARY: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/glossaryDocument";
const GLOSSARY_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.glossary+xml";

fn part(pkg: &Package) -> Option<String> {
    pkg.related(&pkg.main_part().ok()?, GLOSSARY).ok()?.into_iter().next().map(|(_, p)| p).filter(|p| pkg.has(p))
}

pub(crate) fn read(doc: &Document) -> Option<std::sync::Arc<XmlDoc>> {
    let pkg = doc.package.as_ref()?;
    pkg.xml_shared(&part(pkg)?).ok()
}

/// What the building block `name` says.
pub(crate) fn text(glossary: &XmlDoc, name: &str) -> Option<String> {
    let named = |p: &&Element| p.path(ns::W, &["docPartPr", "name"]).and_then(val) == Some(name);
    let body = glossary.root.child(ns::W, "docParts")?.children_named(ns::W, "docPart").find(named)?.child(ns::W, "docPartBody")?;
    fn runs(el: &Element, out: &mut String) {
        for e in el.elements() {
            if e.is(ns::W, "t") {
                out.push_str(&e.text())
            } else {
                runs(e, out)
            }
        }
    }
    let mut out = String::new();
    runs(body, &mut out);
    Some(out)
}

/// What a placeholder's building block is called: one for all the controls that say the same.
pub(crate) fn name_of(prompt: &str) -> String {
    let hash = |salt: u8| {
        let mut h = crate::view::Fnv::default();
        (salt, prompt).hash(&mut h);
        h.finish()
    };
    format!("{:016X}{:016X}", hash(1), hash(2))
}

/// The placeholders made for controls here.
fn prompts(blocks: &[Block], out: &mut Vec<String>) {
    let mut add = |c: &Element| {
        if let Some(p) = own_prompt(c).filter(|p| !out.iter().any(|o| o == p)) {
            out.push(p.to_string());
        }
    };
    let mut cells = Vec::new();
    for b in blocks {
        controls::held(b).for_each(&mut add);
        match b {
            Block::Paragraph(p) => {
                p.content.iter().filter(|i| matches!(i, Inline::Raw { .. })).filter_map(controls::starts).for_each(&mut add)
            }
            Block::Table(t) => {
                for cell in t.rows.iter().flat_map(|r| &r.cells) {
                    controls::around(cell).for_each(&mut add);
                    cells.push(&cell.blocks);
                }
            }
            Block::Raw { .. } => {}
        }
    }
    cells.into_iter().for_each(|c| prompts(c, out));
}

/// Puts those in the package.
pub(crate) fn write(doc: &Document, pkg: &mut Package) -> Result<()> {
    let mut own = Vec::new();
    if let Body::Flow { blocks } = &doc.body {
        prompts(blocks, &mut own);
    }
    for story in word(doc).into_iter().flat_map(|w| w.headers.iter().map(|h| &h.blocks).chain(w.notes.iter().map(|n| &n.blocks))) {
        prompts(story, &mut own);
    }
    if own.is_empty() {
        return Ok(());
    }
    let main = pkg.main_part()?;
    let there = part(pkg);
    let mut xml = match &there {
        Some(p) => pkg.xml(p)?,
        None => XmlDoc::new(Element::new(ns::W, "glossaryDocument")),
    };
    let el = |local: &str, value: &str| Element::new(ns::W, local).with_attr(ns::W, "val", value);
    let parts = xml.root.child_or_insert(ns::W, "docParts");
    for prompt in own {
        let name = name_of(&prompt);
        if parts.children_named(ns::W, "docPart").any(|p| p.path(ns::W, &["docPartPr", "name"]).and_then(val) == Some(&name)) {
            continue;
        }
        let run = Element::new(ns::W, "r")
            .with_child(Element::new(ns::W, "rPr").with_child(el("rStyle", "PlaceholderText")))
            .with_child(Element::new(ns::W, "t").with_attr(ns::XML, "space", "preserve").with_text(&prompt));
        let category = Element::new(ns::W, "category").with_child(el("name", "General")).with_child(el("gallery", "placeholder"));
        let pr = Element::new(ns::W, "docPartPr")
            .with_child(el("name", &name))
            .with_child(category)
            .with_child(Element::new(ns::W, "types").with_child(el("type", "bbPlcHdr")))
            .with_child(Element::new(ns::W, "behaviors").with_child(el("behavior", "content")));
        let body = Element::new(ns::W, "docPartBody").with_child(Element::new(ns::W, "p").with_child(run));
        parts.push(Element::new(ns::W, "docPart").with_child(pr).with_child(body));
    }
    let path = there.clone().unwrap_or_else(|| "word/glossary/document.xml".into());
    pkg.put_xml(&path, &xml, GLOSSARY_TYPE);
    if there.is_none() {
        pkg.relate(&main, GLOSSARY, &path)?;
        // The look of a placeholder.
        let mut sheet = office_core::formats::docx::default_styles();
        crate::styles::add_missing(&mut sheet, &["PlaceholderText".to_string()]);
        pkg.put_xml("word/glossary/styles.xml", &sheet, office_core::opc::content_types::types::DOCX_STYLES);
        pkg.relate(&path, office_core::opc::rels::kind::STYLES, "word/glossary/styles.xml")?;
    }
    Ok(())
}

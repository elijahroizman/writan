//! An XML part as a tree. Names have the prefix OpenDocument's own specification gives their
//! namespace, whatever the file calls it.

use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{QName, ResolveResult};
use quick_xml::NsReader;

/// How deep elements may nest.
const DEEPEST: usize = 256;
/// The most elements in one part.
const MOST: usize = 20_000_000;

#[derive(Clone, Debug, Default)]
pub struct Element {
    /// `text:p`, `table:table-cell`…
    pub name: String,
    attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug)]
pub enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn attrs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.attrs.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.elements().filter(move |e| e.name == name)
    }

    /// All the text in it, as it is in the file.
    pub fn text(&self) -> String {
        fn add(e: &Element, out: &mut String) {
            for n in &e.children {
                match n {
                    Node::Element(e) => add(e, out),
                    Node::Text(t) => out.push_str(t),
                }
            }
        }
        let mut out = String::new();
        add(self, &mut out);
        out
    }
}

/// The end of a namespace's address after `urn:oasis:names:tc:opendocument:xmlns:`, or all of it, and its prefix.
const NAMESPACES: &[(&str, &str)] = &[
    ("office:1.0", "office"),
    ("style:1.0", "style"),
    ("text:1.0", "text"),
    ("table:1.0", "table"),
    ("drawing:1.0", "draw"),
    ("xsl-fo-compatible:1.0", "fo"),
    ("meta:1.0", "meta"),
    ("datastyle:1.0", "number"),
    ("presentation:1.0", "presentation"),
    ("svg-compatible:1.0", "svg"),
    ("chart:1.0", "chart"),
    ("dr3d:1.0", "dr3d"),
    ("form:1.0", "form"),
    ("script:1.0", "script"),
    ("config:1.0", "config"),
    ("animation:1.0", "anim"),
    ("smil-compatible:1.0", "smil"),
    ("database:1.0", "db"),
    ("manifest:1.0", "manifest"),
    ("of:1.2", "of"),
    ("http://www.w3.org/1999/xlink", "xlink"),
    ("http://purl.org/dc/elements/1.1/", "dc"),
    ("http://www.w3.org/1998/Math/MathML", "math"),
    ("http://www.w3.org/XML/1998/namespace", "xml"),
    ("urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0", "loext"),
    ("urn:org:documentfoundation:names:experimental:calc:xmlns:calcext:1.0", "calcext"),
    ("urn:org:documentfoundation:names:experimental:ooo-ms-interop:xmlns:field:1.0", "field"),
    ("http://openoffice.org/2009/office", "officeooo"),
    ("http://openoffice.org/2004/office", "ooo"),
    ("http://openoffice.org/2004/writer", "ooow"),
    ("http://openoffice.org/2004/calc", "oooc"),
    ("http://openoffice.org/2010/draw", "drawooo"),
    ("http://openoffice.org/2009/table", "tableooo"),
];

/// The prefix for a namespace; `None` keeps the file's own.
fn prefix(namespace: &str) -> Option<&'static str> {
    let short = namespace.strip_prefix("urn:oasis:names:tc:opendocument:xmlns:").unwrap_or(namespace);
    NAMESPACES.iter().find(|(n, _)| *n == short).map(|(_, p)| *p)
}

fn named(namespace: ResolveResult, name: QName) -> String {
    let known = match namespace {
        ResolveResult::Bound(n) => prefix(n.into_inner()),
        _ => None,
    };
    match known {
        Some(p) => format!("{p}:{}", name.local_name().into_inner()),
        None => name.into_inner().to_string(),
    }
}

fn start(reader: &NsReader<&[u8]>, e: &BytesStart) -> Element {
    let (namespace, _) = reader.resolver().resolve_element(e.name());
    let mut out = Element { name: named(namespace, e.name()), ..Element::default() };
    for a in e.attributes().with_checks(false).flatten() {
        if a.key.as_namespace_binding().is_some() {
            continue;
        }
        let (namespace, _) = reader.resolver().resolve_attribute(a.key);
        let value = quick_xml::escape::unescape(&a.value).map(|v| v.into_owned()).unwrap_or_else(|_| a.value.to_string());
        out.attrs.push((named(namespace, a.key), value));
    }
    out
}

/// The part's root element. Damaged XML is read as far as it makes sense.
pub fn parse(bytes: &[u8]) -> Result<Element, String> {
    let mut reader = NsReader::from_reader(bytes);
    reader.config_mut().check_end_names = false;
    let mut open: Vec<Element> = Vec::new();
    let mut count = 0usize;
    // Elements deeper than the limit, left out.
    let mut skipped = 0usize;
    let mut buffer = Vec::new();
    let text = |open: &mut Vec<Element>, t: &str| {
        let Some(e) = open.last_mut() else { return };
        match e.children.last_mut() {
            Some(Node::Text(last)) => last.push_str(t),
            _ => e.children.push(Node::Text(t.to_string())),
        }
    };
    loop {
        buffer.clear();
        let event = match reader.read_event_into(&mut buffer) {
            Ok(event) => event,
            Err(e) if open.is_empty() => return Err(e.to_string()),
            Err(_) => break,
        };
        match event {
            Event::Start(_) if open.len() >= DEEPEST => skipped += 1,
            Event::End(_) if skipped > 0 => skipped -= 1,
            Event::Empty(_) if skipped > 0 || open.len() >= DEEPEST => {}
            Event::Start(e) => {
                count += 1;
                open.push(start(&reader, &e));
            }
            Event::Empty(e) => {
                count += 1;
                let e = start(&reader, &e);
                match open.last_mut() {
                    Some(parent) => parent.children.push(Node::Element(e)),
                    None => return Ok(e),
                }
            }
            Event::End(_) => {
                let Some(done) = open.pop() else { break };
                match open.last_mut() {
                    Some(parent) => parent.children.push(Node::Element(done)),
                    None => return Ok(done),
                }
            }
            Event::Text(t) if skipped == 0 => text(&mut open, &t),
            Event::CData(t) if skipped == 0 => text(&mut open, &t),
            Event::GeneralRef(r) if skipped == 0 => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    text(&mut open, c.encode_utf8(&mut [0; 4]));
                } else if let Some(t) = resolve_predefined_entity(&r) {
                    text(&mut open, t);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        if count > MOST {
            return Err("it's too large".into());
        }
    }
    // Cut short: close what's open.
    while let Some(done) = open.pop() {
        match open.last_mut() {
            Some(parent) => parent.children.push(Node::Element(done)),
            None => return Ok(done),
        }
    }
    Err("it has no XML in it".into())
}

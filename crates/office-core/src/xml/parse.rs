use std::sync::Arc;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::fx::{FxHashMap, FxHashSet};

use super::{ns, Attr, Declaration, Element, Name, Node, XmlDoc};

/// Parses a part. Accepts UTF-8 (with or without a byte order mark) and UTF-16, which some
/// producers write. Custom entities are never expanded, so a part can't reach outside itself.
/// How deep elements may nest. Office markup stays far below this; a part nested deeper is
/// rejected, because walking (and dropping) the tree is recursive.
pub const MAX_DEPTH: usize = 256;

pub fn parse(bytes: &[u8]) -> Result<XmlDoc, String> {
    let text = decode(bytes)?;
    let mut reader = Reader::from_str(&text);
    let config = reader.config_mut();
    config.trim_text(false);
    config.expand_empty_elements = false;
    config.check_end_names = true;

    let mut parser = Parser::new();
    let mut declaration = None;
    // The element being built at each depth; the document's top level is collected separately.
    let mut stack: Vec<Element> = Vec::new();
    let mut top: Vec<Node> = Vec::new();

    loop {
        let event = reader.read_event().map_err(|e| format!("{e} at byte {}", reader.error_position()))?;
        let node = match event {
            Event::Start(start) => {
                if stack.len() >= MAX_DEPTH {
                    return Err(format!("elements nested more than {MAX_DEPTH} deep"));
                }
                stack.push(parser.open(&start)?);
                continue;
            }
            Event::Empty(start) => {
                if stack.len() >= MAX_DEPTH {
                    return Err(format!("elements nested more than {MAX_DEPTH} deep"));
                }
                let el = parser.open(&start)?;
                parser.close();
                Node::Element(el)
            }
            Event::End(_) => {
                let el = stack.pop().ok_or("closing tag without an opening one")?;
                parser.close();
                Node::Element(el)
            }
            Event::Text(t) => Node::Text(t.xml10_content().into_owned()),
            Event::GeneralRef(r) => {
                let ch = match r.resolve_char_ref().map_err(|e| e.to_string())? {
                    Some(c) => c.to_string(),
                    None => predefined(&r).map(str::to_string).unwrap_or_else(|| format!("&{};", &*r)),
                };
                Node::Text(ch)
            }
            Event::CData(c) => Node::CData(c.to_string()),
            Event::Comment(c) => Node::Comment(c.to_string()),
            Event::PI(pi) => Node::Pi(pi.target().to_string(), pi.content().trim_start().to_string()),
            Event::DocType(d) => Node::DocType(d.to_string()),
            Event::Decl(d) => {
                let version = d.version().map_err(|e| e.to_string())?.into_owned();
                let standalone = d.standalone().transpose().map_err(|e| e.to_string())?.map(|s| s.into_owned());
                declaration = Some(Declaration { version, standalone });
                continue;
            }
            Event::Eof => break,
        };
        let siblings = match stack.last_mut() {
            Some(parent) => &mut parent.children,
            None => &mut top,
        };
        // Text arrives in pieces around entity references; keep it as one node.
        match (siblings.last_mut(), node) {
            (Some(Node::Text(prev)), Node::Text(more)) => prev.push_str(&more),
            (_, node) => siblings.push(node),
        }
    }
    if !stack.is_empty() {
        return Err("the part ends before its root element closes".into());
    }

    let root_at = top.iter().position(|n| matches!(n, Node::Element(_))).ok_or("the part has no root element")?;
    let after = top.split_off(root_at + 1);
    let Some(Node::Element(root)) = top.pop() else { unreachable!() };
    if after.iter().any(|n| matches!(n, Node::Element(_))) {
        return Err("the part has more than one root element".into());
    }
    Ok(XmlDoc { declaration, before: top, root, after })
}

/// The part as text: borrowed when it's UTF-8 already, which nearly every part is, so a big
/// part isn't copied before it's parsed.
pub(super) fn decode(bytes: &[u8]) -> Result<std::borrow::Cow<'_, str>, String> {
    let utf16 = |bytes: &[u8], from: fn([u8; 2]) -> u16| {
        let (chunks, rem) = bytes.as_chunks::<2>();
        if !rem.is_empty() {
            return Err("truncated UTF-16 XML".into());
        }
        let units: Vec<u16> = chunks.iter().map(|c| from(*c)).collect();
        String::from_utf16(&units).map(std::borrow::Cow::Owned).map_err(|e| e.to_string())
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] | rest => std::str::from_utf8(rest).map(std::borrow::Cow::Borrowed).map_err(|e| e.to_string()),
    }
}

fn predefined(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => return None,
    })
}

enum ScopeUndo {
    Default(Option<Arc<str>>),
    Prefix(Name, Option<Option<Arc<str>>>),
}

/// Resolves prefixes to namespaces in O(1) and interns URIs, prefixes, and local names.
struct Parser {
    /// Active default namespace URI (`xmlns="..."`).
    default_ns: Option<Arc<str>>,
    /// Active prefix -> URI bindings (None means explicitly unbound).
    prefixes: FxHashMap<Name, Option<Arc<str>>>,
    /// Undo log of shadowed bindings.
    undo: Vec<ScopeUndo>,
    /// How many bindings each open element added.
    pushed: Vec<usize>,
    /// One shared copy of each namespace URI.
    interned: FxHashSet<Arc<str>>,
    /// One shared copy of each element/attribute local name and prefix.
    names: FxHashSet<Name>,
    xml_ns: Arc<str>,
    xmlns_ns: Arc<str>,
    xmlns_name: Name,
}

impl Parser {
    fn new() -> Self {
        let xmlns_name = Name::from("xmlns");
        let mut names = FxHashSet::default();
        names.insert(xmlns_name.clone());
        Self {
            default_ns: None,
            prefixes: FxHashMap::default(),
            undo: Vec::new(),
            pushed: Vec::new(),
            interned: FxHashSet::default(),
            names,
            xml_ns: Arc::from(ns::XML),
            xmlns_ns: Arc::from(ns::XMLNS),
            xmlns_name,
        }
    }

    #[inline]
    fn intern(&mut self, uri: &str) -> Arc<str> {
        if let Some(a) = self.interned.get(uri) {
            return a.clone();
        }
        let a: Arc<str> = Arc::from(uri);
        self.interned.insert(a.clone());
        a
    }

    #[inline]
    fn intern_name(&mut self, s: &str) -> Name {
        if let Some(n) = self.names.get(s) {
            return n.clone();
        }
        let n = Name::from(s);
        self.names.insert(n.clone());
        n
    }

    #[inline]
    fn split(&mut self, qname: &str) -> (Option<Name>, Name) {
        match qname.split_once(':') {
            Some((p, l)) => (Some(self.intern_name(p)), self.intern_name(l)),
            None => (None, self.intern_name(qname)),
        }
    }

    #[inline]
    fn lookup(&self, prefix: Option<&str>) -> Option<Arc<str>> {
        match prefix {
            None => self.default_ns.clone(),
            Some("xml") => Some(self.xml_ns.clone()),
            Some(p) => self.prefixes.get(p).and_then(|u| u.clone()),
        }
    }

    fn open(&mut self, start: &BytesStart) -> Result<Element, String> {
        let mut attrs = Vec::new();
        let mut pushed = 0;
        for a in start.attributes().with_checks(false) {
            let a = a.map_err(|e| e.to_string())?;
            let (prefix, local) = self.split(a.key.0);
            let value = unescape_attr(&a.value);
            let attr = Attr { prefix, local, ns: None, value };
            if attr.is_ns_decl() {
                let uri = (!attr.value.is_empty()).then(|| self.intern(&attr.value));
                if attr.prefix.is_some() {
                    let prev = self.prefixes.insert(attr.local.clone(), uri);
                    self.undo.push(ScopeUndo::Prefix(attr.local.clone(), prev));
                } else {
                    let prev = std::mem::replace(&mut self.default_ns, uri);
                    self.undo.push(ScopeUndo::Default(prev));
                }
                pushed += 1;
            }
            attrs.push(attr);
        }
        self.pushed.push(pushed);

        for a in &mut attrs {
            a.ns = if a.is_ns_decl() {
                Some(self.xmlns_ns.clone())
            } else {
                // Unprefixed attributes are in no namespace, whatever the default is.
                a.prefix.as_deref().and_then(|p| self.lookup(Some(p)))
            };
        }
        let (prefix, local) = self.split(start.name().0);
        let ns = self.lookup(prefix.as_deref());
        // QName values and markup-compatibility prefix lists need their bindings even when
        // this element is later written apart from its ancestors.
        let mut needed = Vec::new();
        for a in attrs.iter().filter(|a| !a.is_ns_decl()) {
            let prefix_list = (ns.as_deref().is_some_and(|n| n == super::ns::MC) && a.local == "Requires")
                || (a.ns.as_deref().is_some_and(|n| n == super::ns::MC) && matches!(a.local.as_str(), "Ignorable" | "MustUnderstand"));
            if !prefix_list && !a.value.as_bytes().contains(&b':') {
                continue;
            }
            for token in a.value.split_whitespace() {
                let p = match token.split_once(':') {
                    Some((p, _)) => p,
                    None if prefix_list => token,
                    None => continue,
                };
                if p == "xml"
                    || attrs.iter().any(|a| a.is_ns_decl() && a.prefix.is_some() && a.local == p)
                    || needed.iter().any(|a: &Attr| a.local == p)
                {
                    continue;
                }
                if let Some(uri) = self.lookup(Some(p)) {
                    let local_p = self.intern_name(p);
                    needed.push(Attr {
                        prefix: Some(self.xmlns_name.clone()),
                        local: local_p,
                        ns: Some(self.xmlns_ns.clone()),
                        value: uri.to_string(),
                    });
                }
            }
        }
        attrs.extend(needed);
        Ok(Element { prefix, local, ns, attrs, children: Vec::new() })
    }

    fn close(&mut self) {
        let n = self.pushed.pop().unwrap_or(0);
        for _ in 0..n {
            if let Some(entry) = self.undo.pop() {
                match entry {
                    ScopeUndo::Default(prev) => self.default_ns = prev,
                    ScopeUndo::Prefix(k, Some(old)) => {
                        self.prefixes.insert(k, old);
                    }
                    ScopeUndo::Prefix(k, None) => {
                        self.prefixes.remove(&k);
                    }
                }
            }
        }
    }
}

/// Undoes escaping in an attribute value and normalizes literal whitespace to spaces, as an XML
/// processor must (escaped `&#10;` stays a newline).
fn unescape_attr(raw: &str) -> String {
    if !raw.as_bytes().iter().any(|&b| matches!(b, b'&' | b'\t' | b'\n' | b'\r')) {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find(['&', '\t', '\n', '\r']) {
        out.push_str(&rest[..i]);
        let c = rest.as_bytes()[i];
        rest = &rest[i + 1..];
        if c != b'&' {
            // A CR LF pair is one line break, so one space.
            if c == b'\r' && rest.starts_with('\n') {
                rest = &rest[1..];
            }
            out.push(' ');
            continue;
        }
        let Some(end) = rest.find(';') else {
            out.push('&');
            continue;
        };
        let name = &rest[..end];
        let resolved = if let Some(num) = name.strip_prefix('#') {
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => num.parse().ok(),
            };
            code.and_then(char::from_u32).map(String::from)
        } else {
            predefined(name).map(str::to_string)
        };
        match resolved {
            Some(s) => {
                out.push_str(&s);
                rest = &rest[end + 1..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

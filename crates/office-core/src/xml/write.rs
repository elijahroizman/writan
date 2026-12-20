use std::borrow::Cow;

use crate::fx::FxHashMap;

use super::{ns, Attr, Element, Node, XmlDoc};

pub fn doc_to_bytes(doc: &XmlDoc) -> Vec<u8> {
    let mut out = String::with_capacity(256 + 32 * doc.root.children.len().min(1024));
    if let Some(d) = &doc.declaration {
        out.push_str("<?xml version=\"");
        out.push_str(&d.version);
        out.push_str("\" encoding=\"UTF-8\"");
        if let Some(s) = &d.standalone {
            out.push_str(" standalone=\"");
            out.push_str(s);
            out.push('"');
        }
        out.push_str("?>");
    }
    let mut w = Writer { out, strict: is_strict(&doc.root), ..Writer::default() };
    for n in &doc.before {
        w.node(n);
    }
    w.element(&doc.root);
    for n in &doc.after {
        w.node(n);
    }
    w.out.into_bytes()
}

pub fn element_to_string(el: &Element) -> String {
    element_to_string_in(el, &[])
}

/// One element as XML where `scope`'s namespace declarations are already in force, so it
/// declares only what they don't.
pub fn element_to_string_in(el: &Element, scope: &[Attr]) -> String {
    let strict = is_strict(el) || scope.iter().any(|a| a.is_ns_decl() && ns::canonical(&a.value) != a.value);
    let mut w = Writer { strict, ..Writer::default() };
    w.declare(scope);
    w.element(el);
    w.out
}

fn is_strict(el: &Element) -> bool {
    el.ns.as_deref().is_some_and(|uri| ns::canonical(uri) != uri)
}

// Borrow names from the tree. Only generated ns0, ns1, ... prefixes need storage.
type Prefix<'a> = Cow<'a, str>;

struct Binding<'a> {
    prefix: Prefix<'a>,
    uri: &'a str,
    previous_prefix: Option<usize>,
    previous_uri: Option<usize>,
}

#[derive(Default)]
struct Writer<'a> {
    strict: bool,
    out: String,
    // Both indexes point into the same declaration log. The empty prefix is the default.
    prefixes: FxHashMap<Prefix<'a>, usize>,
    uris: FxHashMap<&'a str, usize>,
    bindings: Vec<Binding<'a>>,
    // Reuse the space for prefixes already written on the current start tag.
    used: Vec<Prefix<'a>>,
}

impl<'a> Writer<'a> {
    fn declare(&mut self, attrs: &'a [Attr]) {
        for a in attrs.iter().filter(|a| a.is_ns_decl()) {
            let prefix = if a.prefix.is_some() { a.local.as_str() } else { "" };
            self.bind(Cow::Borrowed(prefix), &a.value);
        }
    }

    fn bind(&mut self, prefix: Prefix<'a>, uri: &'a str) {
        let i = self.bindings.len();
        let previous_prefix = self.prefixes.insert(prefix.clone(), i);
        let previous_uri = self.uris.insert(uri, i);
        self.bindings.push(Binding { prefix, uri, previous_prefix, previous_uri });
    }

    fn restore(&mut self, mark: usize) {
        while self.bindings.len() > mark {
            let b = self.bindings.pop().unwrap();
            if let Some(i) = b.previous_prefix {
                self.prefixes.insert(b.prefix, i);
            } else {
                self.prefixes.remove(&b.prefix);
            }
            if let Some(i) = b.previous_uri {
                self.uris.insert(b.uri, i);
            } else {
                self.uris.remove(b.uri);
            }
        }
    }

    fn bound(&self, prefix: &str) -> Option<&'a str> {
        if prefix == "xml" {
            return Some(ns::XML);
        }
        self.prefixes.get(prefix).map(|&i| self.bindings[i].uri).filter(|u| !u.is_empty())
    }

    // Walk only aliases of this URI, newest first. A later declaration may hide an alias.
    fn prefix_of(&self, uri: &str, attr: bool) -> Option<Prefix<'a>> {
        let mut next = self.uris.get(uri).copied();
        while let Some(i) = next {
            let b = &self.bindings[i];
            if !(attr && b.prefix.is_empty()) && self.prefixes.get(&b.prefix) == Some(&i) {
                return Some(b.prefix.clone());
            }
            next = b.previous_uri;
        }
        None
    }

    fn node(&mut self, n: &'a Node) {
        match n {
            Node::Element(e) => self.element(e),
            Node::Text(t) => escape_text(t, &mut self.out),
            Node::CData(t) => {
                // "]]>" can't appear inside CDATA; split it across two sections.
                self.out.push_str("<![CDATA[");
                self.out.push_str(&t.replace("]]>", "]]]]><![CDATA[>"));
                self.out.push_str("]]>");
            }
            Node::Comment(t) => {
                self.out.push_str("<!--");
                self.out.push_str(&t.replace("--", "- -"));
                self.out.push_str("-->");
            }
            Node::Pi(target, content) => {
                self.out.push_str("<?");
                self.out.push_str(target);
                if !content.is_empty() {
                    self.out.push(' ');
                    self.out.push_str(content);
                }
                self.out.push_str("?>");
            }
            Node::DocType(t) => {
                self.out.push_str("<!DOCTYPE ");
                self.out.push_str(t.trim_start());
                self.out.push('>');
            }
        }
    }

    fn element(&mut self, el: &'a Element) {
        let mark = self.bindings.len();
        self.declare(&el.attrs);
        let extra = self.bindings.len();

        let prefix = self.resolve(el.prefix.as_deref(), el.ns.as_deref(), false, mark);
        self.out.push('<');
        name(&mut self.out, &prefix, &el.local);
        if !el.attrs.is_empty() && !prefix.is_empty() {
            self.used.push(prefix.clone());
        }
        for a in &el.attrs {
            let p = if a.is_ns_decl() || a.ns.is_none() {
                Cow::Borrowed(a.prefix.as_deref().unwrap_or_default())
            } else {
                self.resolve(a.prefix.as_deref(), a.ns.as_deref(), true, mark)
            };
            self.out.push(' ');
            name(&mut self.out, &p, &a.local);
            if !p.is_empty() {
                self.used.push(p);
            }
            self.out.push_str("=\"");
            escape_attr(&a.value, &mut self.out);
            self.out.push('"');
        }
        self.used.clear();
        // Implicit bindings follow the original attributes in first-use order.
        for b in &self.bindings[extra..] {
            self.out.push_str(" xmlns");
            if !b.prefix.is_empty() {
                self.out.push(':');
                self.out.push_str(&b.prefix);
            }
            self.out.push_str("=\"");
            escape_attr(b.uri, &mut self.out);
            self.out.push('"');
        }
        if el.children.is_empty() {
            self.out.push_str("/>");
        } else {
            self.out.push('>');
            for c in &el.children {
                self.node(c);
            }
            self.out.push_str("</");
            name(&mut self.out, &prefix, &el.local);
            self.out.push('>');
        }
        self.restore(mark);
    }

    fn resolve(&mut self, prefix: Option<&'a str>, uri: Option<&'a str>, attr: bool, mark: usize) -> Prefix<'a> {
        let Some(uri) = uri else {
            // Preserve undeclared prefixes. A bare element must cancel an inherited default.
            if prefix.is_none() && self.bound("").is_some() {
                self.bind(Cow::Borrowed(""), "");
            }
            return Cow::Borrowed(prefix.unwrap_or_default());
        };
        let uri = if self.strict { ns::strict(uri) } else { uri };
        let preferred = if attr { prefix.or_else(|| ns::prefix_for(uri)) } else { prefix }.unwrap_or_default();
        if !(attr && preferred.is_empty()) && self.bound(preferred) == Some(uri) {
            return Cow::Borrowed(preferred);
        }
        if let Some(p) = self.prefix_of(uri, attr) {
            return p;
        }
        // A declaration on this tag or a name already written with an inherited binding
        // prevents rebinding that prefix. Attributes cannot use the default namespace.
        let reserved = self.prefixes.get(preferred).is_some_and(|&i| i >= mark && self.bindings[i].uri != uri);
        let p = if reserved || (attr && (preferred.is_empty() || self.used.iter().any(|p| p == preferred))) {
            Cow::Owned(self.fresh_prefix())
        } else {
            Cow::Borrowed(preferred)
        };
        self.bind(p.clone(), uri);
        p
    }

    fn fresh_prefix(&self) -> String {
        (0..).map(|i| format!("ns{i}")).find(|p| self.bound(p).is_none()).unwrap()
    }
}

fn name(out: &mut String, prefix: &str, local: &str) {
    if !prefix.is_empty() {
        out.push_str(prefix);
        out.push(':');
    }
    out.push_str(local);
}

/// Characters XML 1.0 can't hold at all, not even escaped: control characters other than tab
/// and line breaks, and U+FFFE and U+FFFF. Writing one would make the part unreadable, so
/// they're left out. (Excel has its own escape for them; see `formats::xlsx::escape`.)
pub(crate) fn escape_text(t: &str, out: &mut String) {
    let bytes = t.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let rep = match b {
            b'&' => Some("&amp;"),
            b'<' => Some("&lt;"),
            b'>' => Some("&gt;"),
            b'\r' => Some("&#13;"),
            0..=8 | 11 | 12 | 14..=31 => Some(""),
            0xef if bytes.get(i + 1..i + 3).is_some_and(|s| s == [0xbf, 0xbe] || s == [0xbf, 0xbf]) => Some(""),
            _ => None,
        };
        if let Some(rep) = rep {
            out.push_str(&t[start..i]);
            out.push_str(rep);
            start = if b == 0xef { i + 3 } else { i + 1 };
        }
    }
    if start < t.len() {
        out.push_str(&t[start..]);
    }
}

pub(crate) fn escape_attr(t: &str, out: &mut String) {
    let bytes = t.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let rep = match b {
            b'&' => Some("&amp;"),
            b'<' => Some("&lt;"),
            b'"' => Some("&quot;"),
            b'\t' => Some("&#9;"),
            b'\n' => Some("&#10;"),
            b'\r' => Some("&#13;"),
            0..=8 | 11 | 12 | 14..=31 => Some(""),
            0xef if bytes.get(i + 1..i + 3).is_some_and(|s| s == [0xbf, 0xbe] || s == [0xbf, 0xbf]) => Some(""),
            _ => None,
        };
        if let Some(rep) = rep {
            out.push_str(&t[start..i]);
            out.push_str(rep);
            start = if b == 0xef { i + 3 } else { i + 1 };
        }
    }
    if start < t.len() {
        out.push_str(&t[start..]);
    }
}

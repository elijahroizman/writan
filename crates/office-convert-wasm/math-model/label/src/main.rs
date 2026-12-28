//! LaTeX formulas in (one a line), out: the same formulas with each symbol in a color of its own, and
//! what a reader of those symbols should write. A line out is `tex<TAB>target<TAB>symbols<TAB>display`.
use office_math::{node::*, omml::to_tex, tex, Math};
use std::io::{BufRead, Write};

struct W {
    tex: String,
    out: Vec<String>,
    syms: Vec<String>,
    bad: Option<&'static str>,
}
type R = Result<(), &'static str>;

fn leaf(n: Node) -> String {
    to_tex(&Math { root: n, display: false, tag: None })
}
fn is_empty(n: &Node) -> bool {
    match n {
        Node::Row(v) => v.iter().all(is_empty),
        Node::Space(_) => true,
        Node::Style { body, .. } => is_empty(body),
        _ => false,
    }
}
/// How many things in a row a node writes.
fn width(n: &Node) -> usize {
    match n {
        Node::Row(v) => v.iter().map(width).sum(),
        Node::Space(_) => 0,
        Node::Tok(t) => t.text.chars().filter(|c| !c.is_whitespace()).count(),
        Node::Style { body, .. } | Node::Class { body, .. } => width(body),
        Node::Fenced { .. } => 3,
        _ => 1,
    }
}

impl W {
    fn color(&mut self, k: usize) {
        self.tex.push_str(&format!("\\C{{{k}}}"));
    }
    fn sym(&mut self, what: String) -> usize {
        let k = self.syms.len();
        self.syms.push(what);
        k
    }
    fn say(&mut self, s: &str) {
        self.out.push(s.into());
    }
    fn point(&mut self, k: usize) {
        self.out.push(k.to_string());
    }
    fn put(&mut self, s: &str) {
        self.tex.push_str(s);
    }

    fn token(&mut self, t: &Token) -> R {
        if t.kind == TokKind::Text {
            self.put("\\text{");
            for c in t.text.chars() {
                if c.is_whitespace() {
                    self.put(" ");
                    continue;
                }
                if !c.is_ascii_alphanumeric() && !",.;:()-'".contains(c) {
                    return Err("text");
                }
                let k = self.sym(c.to_string());
                self.color(k);
                self.point(k);
                self.tex.push(c);
            }
            self.put("}");
            return Ok(());
        }
        let chars: Vec<char> = t.text.chars().filter(|c| !c.is_whitespace()).collect();
        // A name TeX sets as one operator.
        let word = chars.len() > 1 && chars.iter().all(|c| c.is_ascii_alphabetic());
        if word && t.variant == Variant::Normal {
            self.put(if t.class == Class::Op { "\\operatorname{" } else { "\\mathrm{" });
        }
        for c in &chars {
            let one = Node::Tok(Token {
                text: c.to_string(),
                large: t.large,
                class: if word { Class::Ord } else { t.class },
                kind: t.kind,
                variant: t.variant,
            });
            let s = if word && t.variant == Variant::Normal { c.to_string() } else { leaf(one) };
            if s.trim().is_empty() || s.contains("unicode") || s.contains("\\text") || !s.is_ascii() {
                return Err("symbol");
            }
            // Two signs drawn as one, or one drawn as several.
            let k = self.sym(format!("{c}{}", variant(t.variant)));
            self.color(k);
            self.point(k);
            self.put(&s);
            self.put(" ");
        }
        if word && t.variant == Variant::Normal {
            self.put("}");
        }
        Ok(())
    }

    fn group(&mut self, n: &Node) -> R {
        self.put("{");
        self.node(n)?;
        self.put("}");
        Ok(())
    }

    fn delim(&mut self, cmd: &str, c: Option<char>) -> R {
        match c {
            None => {
                self.put(cmd);
                self.put(".")
            }
            Some(c) => {
                let s = leaf(Node::Fenced { open: Some(c), close: None, parts: vec![], seps: vec![] });
                let s = s.trim_start_matches("\\left").trim_end_matches("\\right.").trim().to_string();
                if s.is_empty() || !s.is_ascii() || s.contains("unicode") {
                    return Err("fence");
                }
                let k = self.sym(c.to_string());
                self.color(k);
                self.point(k);
                self.put(cmd);
                self.put(&s);
                self.put(" ");
            }
        }
        Ok(())
    }

    /// Scripts after what they belong to. `last` is what the color goes back to for the base, which TeX may draw later.
    fn scripts(&mut self, base: &Node, sub: Option<&Node>, sup: Option<&Node>, over: bool) -> R {
        let from = self.syms.len();
        self.base(base)?;
        let mine = if self.syms.len() == from + 1 { Some(from) } else { None };
        let (a, b) = if over { ("UNDER", "OVER") } else { ("SUB", "SUP") };
        if let Some(s) = sub.filter(|s| !is_empty(s)) {
            self.put("_{");
            self.say(a);
            self.node(s)?;
            if let Some(k) = mine {
                self.color(k)
            }
            self.say("END");
            self.put("}");
        }
        if let Some(s) = sup.filter(|s| !is_empty(s)) {
            self.put("^{");
            self.say(b);
            self.node(s)?;
            if let Some(k) = mine {
                self.color(k)
            }
            self.say("END");
            self.put("}");
        }
        Ok(())
    }

    /// Something scripts hang on: a group of its own if it's more than one thing.
    fn base(&mut self, n: &Node) -> R {
        if width(n) == 0 {
            return Err("no base");
        }
        if width(n) == 1
            || matches!(n, Node::Tok(t) if t.kind == TokKind::Ident || t.kind == TokKind::Number || t.class == Class::Op)
            || matches!(n, Node::Class { .. } | Node::Fenced { .. })
        {
            return self.node(n);
        }
        self.put("{");
        self.node(n)?;
        self.put("}");
        Ok(())
    }

    fn cover(&mut self, cmd: &str, over: bool, body: &Node, what: String) -> R {
        if width(body) == 0 {
            return Err("nothing under");
        }
        let k = self.sym(what);
        self.say("COVER");
        self.point(k);
        self.color(k);
        self.put(cmd);
        self.put("{");
        self.node(body)?;
        if !over {
            self.color(k)
        }
        self.put("}");
        self.say("END");
        Ok(())
    }

    fn node(&mut self, n: &Node) -> R {
        match n {
            Node::Row(v) => v.iter().try_for_each(|c| self.node(c)),
            Node::Tok(t) => self.token(t),
            Node::Space(w) => {
                let s = leaf(Node::Space(w.clamp(-0.17, 2.0)));
                self.put(&s);
                self.put(" ");
                Ok(())
            }
            Node::Frac { num, den, rule, open, close, style } => {
                if width(num) == 0 || width(den) == 0 {
                    return Err("empty fraction");
                }
                let bare = matches!(rule, Some(r) if *r == 0.0);
                if open.is_some() || close.is_some() {
                    self.delim("\\left", *open)?;
                }
                if bare {
                    self.say("STACK");
                    self.put("\\genfrac{}{}{0pt}{}{");
                    self.node(num)?;
                    self.say("SEP");
                    self.put("}{");
                    self.node(den)?;
                    self.put("}");
                    self.say("END");
                } else {
                    let k = self.sym("—".into());
                    self.say("FRAC");
                    self.point(k);
                    self.put(match style {
                        Some(MathStyle::Display) => "\\dfrac{",
                        Some(MathStyle::Text) => "\\tfrac{",
                        _ => "\\frac{",
                    });
                    self.node(num)?;
                    self.color(k);
                    self.say("SEP");
                    self.put("}{");
                    self.node(den)?;
                    self.put("}");
                    self.say("END");
                }
                if open.is_some() || close.is_some() {
                    self.delim("\\right", *close)?;
                }
                Ok(())
            }
            Node::Root { body, index } => {
                if width(body) == 0 {
                    return Err("empty root");
                }
                let k = self.sym("√".into());
                self.say("ROOT");
                self.point(k);
                self.put("\\sqrt");
                if let Some(i) = index.as_ref().filter(|i| width(i) > 0) {
                    self.put("[{");
                    self.node(i)?;
                    self.color(k);
                    self.put("}]");
                } else {
                    let at = self.tex.len() - 5;
                    self.tex.insert_str(at, &format!("\\C{{{k}}}"));
                }
                self.say("SEP");
                self.group(body)?;
                self.say("END");
                Ok(())
            }
            Node::Scripts { base, sub, sup, limits } => {
                let _ = limits;
                self.scripts(base, sub.as_deref(), sup.as_deref(), false)
            }
            Node::UnderOver { base, under, over } => {
                if base.class() == Class::Op {
                    return self.scripts(base, under.as_deref(), over.as_deref(), false);
                }
                let multi = width(base) > 1;
                // Drawn from the top down, and the base is set first in the answer.
                let at = self.tex.len();
                if multi {
                    self.say("GROUP")
                }
                self.node(base)?;
                if multi {
                    self.say("END")
                }
                let mut s = self.tex.split_off(at);
                for (n, name, cmd) in [(over, "OVER", "\\overset"), (under, "UNDER", "\\underset")] {
                    let Some(n) = n.as_ref().filter(|n| width(n) > 0) else { continue };
                    self.say(name);
                    self.node(n)?;
                    self.say("END");
                    let part = self.tex.split_off(at);
                    s = format!("{cmd}{{{part}}}{{{s}}}");
                }
                self.put(&s);
                Ok(())
            }
            Node::Accent { base, accent, over, stretchy } => {
                let probe = leaf(Node::Accent {
                    base: Box::new(Node::Tok(Token::new("x", TokKind::Ident, Variant::Italic, Class::Ord))),
                    accent: *accent,
                    over: *over,
                    stretchy: *stretchy,
                });
                let Some(cmd) = probe.strip_suffix("{x}").filter(|c| c.starts_with('\\') && !c.contains("set")) else {
                    return Err("accent");
                };
                let cmd = cmd.to_string();
                self.cover(&cmd, *over, base, format!("{accent}@"))
            }
            Node::Bar { base, over } => self.cover(if *over { "\\overline" } else { "\\underline" }, *over, base, "—".into()),
            Node::Fenced { open, close, parts, seps } => {
                self.delim("\\left", *open)?;
                for (i, p) in parts.iter().enumerate() {
                    if i > 0 {
                        let sep = seps.get(i - 1).or(seps.last()).copied();
                        self.delim("\\middle", sep)?
                    }
                    self.node(p)?;
                }
                self.delim("\\right", *close)
            }
            Node::BigDelim { delim, size, class } => {
                let name = ["big", "Big", "bigg", "Bigg"][(*size).clamp(1, 4) as usize - 1];
                let side = match class {
                    Class::Open => "l",
                    Class::Close => "r",
                    Class::Rel => "m",
                    _ => "",
                };
                self.delim(&format!("\\{name}{side}"), Some(*delim))
            }
            Node::XArrow { arrow, over, under } => {
                let probe = leaf(Node::XArrow { arrow: *arrow, over: None, under: None });
                let Some(cmd) = probe.strip_suffix("{}").filter(|c| c.starts_with("\\x")) else { return Err("arrow") };
                let cmd = cmd.to_string();
                let k = self.sym(arrow.to_string());
                self.point(k);
                let at = self.tex.len();
                let mut s = [String::new(), String::new()];
                for (i, (n, name)) in [(over, "OVER"), (under, "UNDER")].into_iter().enumerate() {
                    let Some(n) = n.as_ref().filter(|n| width(n) > 0) else { continue };
                    self.say(name);
                    self.node(n)?;
                    self.say("END");
                    s[i] = self.tex.split_off(at);
                }
                // The arrow is drawn first or last: color it both ways.
                self.put(&format!("\\C{{{k}}}{cmd}[{{{}\\C{{{k}}}}}]{{{}\\C{{{k}}}}}", s[1], s[0]));
                Ok(())
            }
            Node::Class { class, body, limits } => {
                let word = width(body) > 1 && *class == Class::Op;
                self.put(match (class, limits) {
                    (Class::Op, true) if word => "\\operatorname*{",
                    (Class::Op, false) if word => "\\operatorname{",
                    (Class::Op, _) => "\\mathop{",
                    (Class::Bin, _) => "\\mathbin{",
                    (Class::Rel, _) => "\\mathrel{",
                    (Class::Open, _) => "\\mathopen{",
                    (Class::Close, _) => "\\mathclose{",
                    (Class::Punct, _) => "\\mathpunct{",
                    (Class::Inner, _) => "\\mathinner{",
                    _ => "\\mathord{",
                });
                self.node(body)?;
                self.put("}");
                Ok(())
            }
            Node::Style { style, body, color, scale } => {
                if color.is_some() || scale.is_some() {
                    return self.group(body);
                }
                self.put("{");
                if let Some(s) = style {
                    self.put(match s {
                        MathStyle::Display => "\\displaystyle ",
                        MathStyle::Text => "\\textstyle ",
                        MathStyle::Script => "\\scriptstyle ",
                        MathStyle::ScriptScript => "\\scriptscriptstyle ",
                    })
                }
                self.node(body)?;
                self.put("}");
                Ok(())
            }
            Node::Table { rows, kind, align, col_lines, row_lines, open, close, .. } => {
                if matches!(kind, TableKind::Diagram) || col_lines.iter().chain(row_lines).any(|l| *l != Line::None) {
                    return Err("table");
                }
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                if cols == 0 || rows.iter().all(|r| r.iter().all(|c| width(c) == 0)) {
                    return Err("empty table");
                }
                // Lines under each other: where they're aligned can't be seen, nor that there's only one.
                let plain = matches!(kind, TableKind::Align | TableKind::Gather);
                let live = rows.iter().filter(|r| r.iter().any(|c| width(c) > 0)).count();
                if live == 1 && open.is_none() && close.is_none() {
                    return rows.iter().flatten().try_for_each(|c| self.node(c));
                }
                if plain && live != rows.len() {
                    return Err("empty line");
                }
                if open.is_some() || close.is_some() {
                    self.delim("\\left", *open)?;
                }
                self.say("TABLE");
                let (env, spec) = match kind {
                    TableKind::Align => ("aligned", String::new()),
                    TableKind::Gather => ("gathered", String::new()),
                    TableKind::Small => ("smallmatrix", String::new()),
                    _ => (
                        "array",
                        format!(
                            "{{{}}}",
                            (0..cols)
                                .map(|c| match align.get(c).or(align.last()) {
                                    Some(ColAlign::Left) => 'l',
                                    Some(ColAlign::Right) => 'r',
                                    _ => 'c',
                                })
                                .collect::<String>()
                        ),
                    ),
                };
                self.put(&format!("\\begin{{{env}}}{spec}"));
                for (i, r) in rows.iter().enumerate() {
                    if i > 0 {
                        self.put("\\\\");
                        self.say("ROW")
                    }
                    for (j, c) in r.iter().enumerate() {
                        if j > 0 {
                            self.put("&");
                            if !plain {
                                self.say("CELL")
                            }
                        }
                        self.node(c)?;
                    }
                }
                self.put(&format!("\\end{{{env}}}"));
                self.say("END");
                if open.is_some() || close.is_some() {
                    self.delim("\\right", *close)?;
                }
                Ok(())
            }
            _ => Err("unsupported"),
        }
    }
}
fn variant(v: Variant) -> &'static str {
    match v {
        Variant::Normal => "",
        Variant::Italic => "i",
        Variant::Bold => "b",
        Variant::BoldItalic => "bi",
        Variant::DoubleStruck => "bb",
        Variant::Script => "cal",
        Variant::BoldScript => "bcal",
        Variant::Fraktur => "frak",
        Variant::BoldFraktur => "bfrak",
        Variant::SansSerif => "sf",
        Variant::SansBold => "sfb",
        Variant::SansItalic => "sfi",
        Variant::SansBoldItalic => "sfbi",
        Variant::Monospace => "tt",
    }
}
fn main() {
    let show = std::env::args().any(|a| a == "-v");
    let mut why = std::collections::BTreeMap::<String, usize>::new();
    let (mut n, mut ok) = (0, 0);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let display = !line.starts_with('$');
        let src = line.trim_start_matches('$');
        n += 1;
        let got = std::panic::catch_unwind(|| {
            let m = tex::parse(src, display).map_err(|_| "parse")?;
            let mut w = W { tex: String::new(), out: vec![], syms: vec![], bad: None };
            let _ = w.bad;
            w.node(&m.root)?;
            if w.syms.is_empty() {
                return Err("empty");
            }
            if w.syms.len() > 250 {
                return Err("long");
            }
            Ok(w)
        })
        .unwrap_or(Err("panic"));
        match got {
            Ok(w) => {
                ok += 1;
                writeln!(out, "{}\t{}\t{}\t{}", w.tex, w.out.join(" "), w.syms.join(" "), display as u8).unwrap()
            }
            Err(e) => {
                *why.entry(e.into()).or_default() += 1;
                if show {
                    eprintln!("{e}: {src}")
                }
            }
        }
    }
    eprintln!("{ok} of {n}; left out {why:?}");
}

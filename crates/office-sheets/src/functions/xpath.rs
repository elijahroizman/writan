//! XPath 1.0 over a small XML text, for FILTERXML: location paths with their axes, predicates,
//! operators and core functions.

use office_core::xml::{Element, Node};

/// A node of the document, by its place in [`Tree`], which is in document order.
type Id = usize;

enum Kind {
    Root,
    Element(String),
    Attribute(String, String),
    Text(String),
}

struct Item {
    kind: Kind,
    parent: Id,
    children: Vec<Id>,
    attributes: Vec<Id>,
}

struct Tree(Vec<Item>);

impl Tree {
    fn new(root: &Element) -> Tree {
        let mut tree = Tree(vec![Item { kind: Kind::Root, parent: 0, children: Vec::new(), attributes: Vec::new() }]);
        tree.element(root, 0);
        tree
    }

    /// Adds an element and what's in it, in document order. The reader takes only so many levels.
    fn element(&mut self, e: &Element, parent: Id) {
        let id = self.add(Kind::Element(e.qname()), parent);
        self.0[parent].children.push(id);
        for a in e.attrs.iter().filter(|a| !a.is_ns_decl()) {
            let at = self.add(Kind::Attribute(a.qname(), a.value.clone()), id);
            self.0[id].attributes.push(at);
        }
        for n in &e.children {
            match n {
                Node::Element(e) => self.element(e, id),
                Node::Text(t) | Node::CData(t) => {
                    let at = self.add(Kind::Text(t.clone()), id);
                    self.0[id].children.push(at);
                }
                _ => {}
            }
        }
    }

    fn add(&mut self, kind: Kind, parent: Id) -> Id {
        self.0.push(Item { kind, parent, children: Vec::new(), attributes: Vec::new() });
        self.0.len() - 1
    }

    fn text(&self, id: Id) -> String {
        let mut out = String::new();
        let mut waiting = vec![id];
        while let Some(id) = waiting.pop() {
            match &self.0[id].kind {
                Kind::Text(t) | Kind::Attribute(_, t) => out.push_str(t),
                _ => waiting.extend(self.0[id].children.iter().rev()),
            }
        }
        out
    }

    fn name(&self, id: Id) -> &str {
        match &self.0[id].kind {
            Kind::Element(n) | Kind::Attribute(n, _) => n,
            _ => "",
        }
    }

    /// A node and everything under it, in document order.
    fn under(&self, id: Id) -> Vec<Id> {
        let (mut out, mut waiting) = (Vec::new(), vec![id]);
        while let Some(id) = waiting.pop() {
            out.push(id);
            waiting.extend(self.0[id].children.iter().rev());
        }
        out
    }
}

/// In document order, which nodes are numbered in, each once.
fn ordered(mut nodes: Vec<Id>) -> Vec<Id> {
    nodes.sort_unstable();
    nodes.dedup();
    nodes
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Name(String),
    Text(String),
    Number(f64),
    Mark(&'static str),
}

fn tokens(src: &str) -> Result<Vec<Tok>, ()> {
    const MARKS: [&str; 22] =
        ["//", "::", "..", "<=", ">=", "!=", "/", "[", "]", "(", ")", "@", ",", "|", "+", "-", "=", "<", ">", "*", ".", ":"];
    let mut out = Vec::new();
    let mut rest = src.trim_start();
    while let Some(c) = rest.chars().next() {
        let len = if c == '"' || c == '\'' {
            let end = rest[1..].find(c).ok_or(())?;
            out.push(Tok::Text(rest[1..=end].to_string()));
            end + 2
        } else if c.is_ascii_digit() || c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit()) {
            let len = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
            out.push(Tok::Number(rest[..len].parse().map_err(|_| ())?));
            len
        } else if c.is_alphabetic() || c == '_' {
            let in_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
            let mut len = rest.find(|c| !in_name(c)).unwrap_or(rest.len());
            // `prefix:name`, but not an axis (`child::`).
            if rest[len..].starts_with(':') && rest[len + 1..].starts_with(|c: char| c.is_alphabetic() || c == '_') {
                len += 1 + rest[len + 1..].find(|c| !in_name(c)).unwrap_or(rest.len() - len - 1);
            }
            out.push(Tok::Name(rest[..len].to_string()));
            len
        } else {
            let mark = MARKS.into_iter().find(|m| rest.starts_with(m)).ok_or(())?;
            out.push(Tok::Mark(mark));
            mark.len()
        };
        rest = rest[len..].trim_start();
    }
    Ok(out)
}

#[derive(Debug)]
enum Expr {
    Text(String),
    Number(f64),
    Call(String, Vec<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Negative(Box<Expr>),
    /// Where it starts (`None` for the node it's worked out at), and its steps.
    Path(Option<Box<Expr>>, bool, Vec<Step>),
}

#[derive(Debug)]
struct Step {
    axis: String,
    test: Test,
    filters: Vec<Expr>,
}

#[derive(Debug)]
enum Test {
    Name(String),
    Any,
    Text,
    Node,
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
    depth: usize,
}

/// Operators, loosest first.
const TIERS: [&[&str]; 6] = [&["or"], &["and"], &["=", "!="], &["<=", ">=", "<", ">"], &["+", "-"], &["*", "div", "mod"]];

impl Parser {
    fn mark(&mut self, m: &str) -> bool {
        let is = matches!(self.toks.get(self.at), Some(Tok::Mark(x)) if *x == m);
        self.at += usize::from(is);
        is
    }

    fn need(&mut self, m: &str) -> Result<(), ()> {
        if self.mark(m) {
            Ok(())
        } else {
            Err(())
        }
    }

    fn expr(&mut self, tier: usize) -> Result<Expr, ()> {
        let Some(ops) = TIERS.get(tier) else { return self.unary() };
        let mut left = self.expr(tier + 1)?;
        loop {
            let op = match self.toks.get(self.at) {
                Some(Tok::Mark(m)) => ops.iter().find(|o| *o == m),
                Some(Tok::Name(n)) => ops.iter().find(|o| *o == n),
                _ => None,
            };
            let Some(op) = op else { return Ok(left) };
            self.at += 1;
            left = Expr::Binary(op, Box::new(left), Box::new(self.expr(tier + 1)?));
        }
    }

    fn unary(&mut self) -> Result<Expr, ()> {
        self.depth += 1;
        if self.depth > 100 {
            return Err(());
        }
        let out = if self.mark("-") {
            Expr::Negative(Box::new(self.unary()?))
        } else {
            let mut left = self.path()?;
            while self.mark("|") {
                left = Expr::Binary("|", Box::new(left), Box::new(self.path()?));
            }
            left
        };
        self.depth -= 1;
        Ok(out)
    }

    fn path(&mut self) -> Result<Expr, ()> {
        let next = self.toks.get(self.at + 1);
        let start = match self.toks.get(self.at).ok_or(())? {
            Tok::Text(t) => Some(Expr::Text(t.clone())),
            Tok::Number(n) => Some(Expr::Number(*n)),
            Tok::Name(n) if next == Some(&Tok::Mark("(")) && !matches!(n.as_str(), "text" | "node") => {
                let name = n.clone();
                self.at += 2;
                let mut args = Vec::new();
                while !self.mark(")") {
                    if !args.is_empty() {
                        self.need(",")?;
                    }
                    args.push(self.expr(0)?);
                }
                self.at -= 1;
                Some(Expr::Call(name, args))
            }
            Tok::Mark("(") => {
                self.at += 1;
                let inner = self.expr(0)?;
                if !matches!(self.toks.get(self.at), Some(Tok::Mark(")"))) {
                    return Err(());
                }
                Some(inner)
            }
            _ => None,
        };
        let mut steps = Vec::new();
        let mut absolute = false;
        if let Some(start) = start {
            self.at += 1;
            let filters = self.filters()?;
            if !filters.is_empty() {
                steps.push(Step { axis: "self".into(), test: Test::Node, filters });
            }
            if !matches!(self.toks.get(self.at), Some(Tok::Mark("/" | "//"))) {
                return Ok(if steps.is_empty() { start } else { Expr::Path(Some(Box::new(start)), false, steps) });
            }
            self.steps(&mut steps)?;
            return Ok(Expr::Path(Some(Box::new(start)), false, steps));
        }
        if self.mark("//") {
            absolute = true;
            steps.push(Step { axis: "descendant-or-self".into(), test: Test::Node, filters: Vec::new() });
        } else if self.mark("/") {
            absolute = true;
            // `/` alone is the document.
            if !matches!(self.toks.get(self.at), Some(Tok::Name(_) | Tok::Mark("@" | "*" | "." | ".."))) {
                return Ok(Expr::Path(None, true, steps));
            }
        }
        steps.push(self.step()?);
        self.steps(&mut steps)?;
        Ok(Expr::Path(None, absolute, steps))
    }

    fn steps(&mut self, steps: &mut Vec<Step>) -> Result<(), ()> {
        loop {
            if self.mark("//") {
                steps.push(Step { axis: "descendant-or-self".into(), test: Test::Node, filters: Vec::new() });
            } else if !self.mark("/") {
                return Ok(());
            }
            steps.push(self.step()?);
        }
    }

    fn step(&mut self) -> Result<Step, ()> {
        let of = |axis: &str| Step { axis: axis.into(), test: Test::Node, filters: Vec::new() };
        if self.mark("..") {
            return Ok(of("parent"));
        }
        if self.mark(".") {
            return Ok(Step { filters: self.filters()?, ..of("self") });
        }
        let axis = if self.mark("@") {
            "attribute".into()
        } else if let (Some(Tok::Name(n)), Some(Tok::Mark("::"))) = (self.toks.get(self.at), self.toks.get(self.at + 1)) {
            let name = n.clone();
            self.at += 2;
            name
        } else {
            "child".to_string()
        };
        let test = if self.mark("*") {
            Test::Any
        } else {
            let Some(Tok::Name(n)) = self.toks.get(self.at).cloned() else { return Err(()) };
            self.at += 1;
            match n.as_str() {
                "text" | "node" if self.mark("(") => {
                    self.need(")")?;
                    if n == "text" {
                        Test::Text
                    } else {
                        Test::Node
                    }
                }
                _ if self.mark(":") => {
                    self.need("*")?;
                    Test::Name(format!("{n}:*"))
                }
                _ => Test::Name(n),
            }
        };
        Ok(Step { axis, test, filters: self.filters()? })
    }

    fn filters(&mut self) -> Result<Vec<Expr>, ()> {
        let mut out = Vec::new();
        while self.mark("[") {
            out.push(self.expr(0)?);
            self.need("]")?;
        }
        Ok(out)
    }
}

#[derive(Clone)]
pub(crate) enum Found {
    Nodes(Vec<Id>),
    Text(String),
    Number(f64),
    Bool(bool),
}

/// The node an expression is worked out at, its place among the others, and how many they are.
#[derive(Clone, Copy)]
struct At(Id, usize, usize);

impl Tree {
    fn string(&self, v: &Found) -> String {
        match v {
            Found::Nodes(n) => n.first().map(|&i| self.text(i)).unwrap_or_default(),
            Found::Text(t) => t.clone(),
            Found::Number(n) if n.is_nan() => "NaN".into(),
            Found::Number(n) => crate::eval::number_text(*n),
            Found::Bool(b) => b.to_string(),
        }
    }

    fn number(&self, v: &Found) -> f64 {
        match v {
            Found::Number(n) => *n,
            Found::Bool(b) => f64::from(u8::from(*b)),
            v => self.string(v).trim().parse().unwrap_or(f64::NAN),
        }
    }

    fn truth(&self, v: &Found) -> bool {
        match v {
            Found::Nodes(n) => !n.is_empty(),
            Found::Text(t) => !t.is_empty(),
            Found::Number(n) => *n != 0.0 && !n.is_nan(),
            Found::Bool(b) => *b,
        }
    }

    fn compare(&self, op: &str, a: &Found, b: &Found) -> bool {
        // Nodes compare if any of them does.
        let each = |v: &Found| match v {
            Found::Nodes(n) => n.iter().map(|&i| Found::Text(self.text(i))).collect(),
            v => vec![v.clone()],
        };
        if matches!((a, b), (Found::Nodes(_), Found::Bool(_)) | (Found::Bool(_), Found::Nodes(_))) {
            return self.compare(op, &Found::Bool(self.truth(a)), &Found::Bool(self.truth(b)));
        }
        let (left, right) = (each(a), each(b));
        left.iter().any(|x| {
            right.iter().any(|y| {
                if op == "=" || op == "!=" {
                    let same = match (x, y) {
                        (Found::Bool(_), _) | (_, Found::Bool(_)) => self.truth(x) == self.truth(y),
                        (Found::Number(_), _) | (_, Found::Number(_)) => self.number(x) == self.number(y),
                        _ => self.string(x) == self.string(y),
                    };
                    return same == (op == "=");
                }
                let (x, y) = (self.number(x), self.number(y));
                match op {
                    "<" => x < y,
                    "<=" => x <= y,
                    ">" => x > y,
                    _ => x >= y,
                }
            })
        })
    }

    fn eval(&self, e: &Expr, at: At) -> Result<Found, ()> {
        Ok(match e {
            Expr::Text(t) => Found::Text(t.clone()),
            Expr::Number(n) => Found::Number(*n),
            Expr::Negative(e) => Found::Number(-self.number(&self.eval(e, at)?)),
            Expr::Binary("or", a, b) => Found::Bool(self.truth(&self.eval(a, at)?) || self.truth(&self.eval(b, at)?)),
            Expr::Binary("and", a, b) => Found::Bool(self.truth(&self.eval(a, at)?) && self.truth(&self.eval(b, at)?)),
            Expr::Binary(op, a, b) => {
                let (a, b) = (self.eval(a, at)?, self.eval(b, at)?);
                match *op {
                    "|" => {
                        let (Found::Nodes(mut x), Found::Nodes(y)) = (a, b) else { return Err(()) };
                        x.extend(y);
                        Found::Nodes(ordered(x))
                    }
                    "+" => Found::Number(self.number(&a) + self.number(&b)),
                    "-" => Found::Number(self.number(&a) - self.number(&b)),
                    "*" => Found::Number(self.number(&a) * self.number(&b)),
                    "div" => Found::Number(self.number(&a) / self.number(&b)),
                    "mod" => Found::Number(self.number(&a) % self.number(&b)),
                    op => Found::Bool(self.compare(op, &a, &b)),
                }
            }
            Expr::Path(start, absolute, steps) => {
                let mut nodes = match start {
                    Some(start) => match self.eval(start, at)? {
                        Found::Nodes(n) => n,
                        _ => return Err(()),
                    },
                    None if *absolute => vec![0],
                    None => vec![at.0],
                };
                for step in steps {
                    let mut out = Vec::new();
                    // Filters after brackets count through all of the nodes, not one at a time.
                    if step.axis == "self" && matches!(step.test, Test::Node) {
                        out = self.filtered(nodes, &step.filters)?;
                    } else {
                        for n in nodes {
                            out.extend(self.filtered(self.along(n, step)?, &step.filters)?);
                        }
                    }
                    nodes = ordered(out);
                }
                Found::Nodes(nodes)
            }
            Expr::Call(name, args) => self.call(name, args, at)?,
        })
    }

    fn filtered(&self, mut nodes: Vec<Id>, filters: &[Expr]) -> Result<Vec<Id>, ()> {
        for f in filters {
            let count = nodes.len();
            let mut kept = Vec::new();
            for (i, n) in nodes.into_iter().enumerate() {
                let keep = match self.eval(f, At(n, i + 1, count))? {
                    Found::Number(n) => n == (i + 1) as f64,
                    v => self.truth(&v),
                };
                if keep {
                    kept.push(n);
                }
            }
            nodes = kept;
        }
        Ok(nodes)
    }

    fn along(&self, id: Id, step: &Step) -> Result<Vec<Id>, ()> {
        let item = &self.0[id];
        let parents = || std::iter::successors((id != 0).then_some(item.parent), |&p| (p != 0).then(|| self.0[p].parent));
        let siblings = || &self.0[item.parent].children;
        let place = || siblings().iter().position(|&s| s == id).filter(|_| id != 0);
        let all: Vec<Id> = match step.axis.as_str() {
            "child" => item.children.clone(),
            "attribute" => item.attributes.clone(),
            "self" => vec![id],
            "parent" => parents().take(1).collect(),
            "ancestor" => parents().collect(),
            "ancestor-or-self" => std::iter::once(id).chain(parents()).collect(),
            "descendant" => self.under(id)[1..].to_vec(),
            "descendant-or-self" => self.under(id),
            "following-sibling" => place().map(|i| siblings()[i + 1..].to_vec()).unwrap_or_default(),
            // Nearest first, as positions count.
            "preceding-sibling" => place().map(|i| siblings()[..i].iter().rev().copied().collect()).unwrap_or_default(),
            _ => return Err(()),
        };
        let fits = |i: &Id| match (&step.test, &self.0[*i].kind) {
            (Test::Node, _) | (Test::Text, Kind::Text(_)) | (Test::Any, Kind::Element(_) | Kind::Attribute(..)) => true,
            (Test::Name(name), Kind::Element(n) | Kind::Attribute(n, _)) => {
                n == name || name.strip_suffix('*').is_some_and(|prefix| n.starts_with(prefix))
            }
            _ => false,
        };
        Ok(all.into_iter().filter(fits).collect())
    }

    fn call(&self, name: &str, args: &[Expr], at: At) -> Result<Found, ()> {
        let v = args.iter().map(|a| self.eval(a, at)).collect::<Result<Vec<_>, ()>>()?;
        let s = |i: usize| v.get(i).map(|v| self.string(v)).ok_or(());
        let n = |i: usize| v.get(i).map(|v| self.number(v)).ok_or(());
        let own = || if v.is_empty() { self.text(at.0) } else { self.string(&v[0]) };
        let nodes = |i: usize| match v.get(i) {
            Some(Found::Nodes(n)) => Ok(n),
            _ => Err(()),
        };
        Ok(match name {
            "position" => Found::Number(at.1 as f64),
            "last" => Found::Number(at.2 as f64),
            "count" => Found::Number(nodes(0)?.len() as f64),
            "sum" => Found::Number(nodes(0)?.iter().map(|&i| self.number(&Found::Nodes(vec![i]))).sum()),
            "string" => Found::Text(own()),
            "number" => Found::Number(self.number(&Found::Text(own()))),
            "boolean" => Found::Bool(self.truth(v.first().ok_or(())?)),
            "not" => Found::Bool(!self.truth(v.first().ok_or(())?)),
            "true" => Found::Bool(true),
            "false" => Found::Bool(false),
            "contains" => Found::Bool(s(0)?.contains(&s(1)?)),
            "starts-with" => Found::Bool(s(0)?.starts_with(&s(1)?)),
            "concat" => Found::Text(v.iter().map(|v| self.string(v)).collect()),
            "string-length" => Found::Number(own().chars().count() as f64),
            "normalize-space" => Found::Text(own().split_whitespace().collect::<Vec<_>>().join(" ")),
            "substring-before" => Found::Text(s(0)?.split_once(s(1)?.as_str()).map(|p| p.0.to_string()).unwrap_or_default()),
            "substring-after" => Found::Text(s(0)?.split_once(s(1)?.as_str()).map(|p| p.1.to_string()).unwrap_or_default()),
            "substring" => {
                let from = n(1)?.round();
                let to = if v.len() > 2 { from + n(2)?.round() } else { f64::INFINITY };
                Found::Text(s(0)?.chars().enumerate().filter(|(i, _)| (from..to).contains(&((i + 1) as f64))).map(|x| x.1).collect())
            }
            "translate" => {
                let (from, to): (Vec<char>, Vec<char>) = (s(1)?.chars().collect(), s(2)?.chars().collect());
                let map = |c: char| from.iter().position(|f| *f == c).map_or(Some(c), |i| to.get(i).copied());
                Found::Text(s(0)?.chars().filter_map(map).collect())
            }
            "floor" => Found::Number(n(0)?.floor()),
            "ceiling" => Found::Number(n(0)?.ceil()),
            "round" => Found::Number((n(0)? + 0.5).floor()),
            "name" | "local-name" => {
                let id = match v.first() {
                    None => Some(at.0),
                    Some(_) => nodes(0)?.first().copied(),
                };
                let full = id.map(|i| self.name(i)).unwrap_or_default();
                Found::Text(if name == "name" { full } else { full.rsplit(':').next().unwrap_or_default() }.to_string())
            }
            _ => return Err(()),
        })
    }
}

/// What `path` finds in the document: each node's text, or a value it works out to.
pub(crate) enum Answer {
    Texts(Vec<String>),
    Text(String),
    Number(f64),
    Bool(bool),
}

pub(crate) fn find(root: &Element, path: &str) -> Option<Answer> {
    let mut p = Parser { toks: tokens(path).ok()?, at: 0, depth: 0 };
    let e = p.expr(0).ok().filter(|_| p.at == p.toks.len())?;
    let tree = Tree::new(root);
    Some(match tree.eval(&e, At(0, 1, 1)).ok()? {
        Found::Nodes(n) => Answer::Texts(n.into_iter().map(|i| tree.text(i)).collect()),
        Found::Text(t) => Answer::Text(t),
        Found::Number(n) => Answer::Number(n),
        Found::Bool(b) => Answer::Bool(b),
    })
}

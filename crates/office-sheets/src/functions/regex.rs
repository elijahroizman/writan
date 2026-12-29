//! Regular expressions for REGEXTEST, REGEXEXTRACT and REGEXREPLACE, in the PCRE2 syntax Excel
//! has: a backtracking matcher over characters. A library would add more to the module everyone
//! downloads than all the other text functions together.

/// How much work one match may take, so that a pattern like `(a+)+b` can't hang the app.
const MAX_STEPS: usize = 10_000_000;
const MAX_DEPTH: usize = 2_000;

#[derive(Debug, Clone)]
enum Node {
    Char(char),
    Any,
    Set(Box<Set>),
    Start,
    End,
    /// `\A`, `\z` and `\Z`.
    TextStart,
    TextEnd,
    LastLineEnd,
    Word(bool),
    Group(Box<Node>, Option<usize>),
    Sequence(Vec<Node>),
    Either(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: usize,
        how: Greed,
    },
    Back(usize),
    Look {
        node: Box<Node>,
        ahead: bool,
        is: bool,
    },
    Atomic(Box<Node>),
    /// `\K`: the match starts here.
    Keep,
    /// Turns case, multiline and dot-matches-newline on or off from here to the group's end.
    Flags(Flags),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Greed {
    Greedy,
    Lazy,
    Possessive,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Flags {
    ignore_case: bool,
    multiline: bool,
    dot_all: bool,
    extended: bool,
}

#[derive(Debug, Clone, Default)]
struct Set {
    not: bool,
    ranges: Vec<(char, char)>,
    classes: Vec<(Class, bool)>,
}

#[derive(Debug, Clone, Copy)]
enum Class {
    Digit,
    Word,
    Space,
    HorizontalSpace,
    LineEnd,
    Letter,
    Upper,
    Lower,
    Number,
    Punctuation,
    Symbol,
    Separator,
    Control,
    Alphanumeric,
    Hex,
    Blank,
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

impl Class {
    fn has(self, c: char) -> bool {
        match self {
            Class::Digit => c.is_ascii_digit(),
            Class::Word => is_word(c),
            Class::Space => matches!(c, ' ' | '\t'..='\r'),
            Class::HorizontalSpace | Class::Blank => matches!(c, ' ' | '\t' | '\u{a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{3000}'),
            Class::LineEnd => matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}'),
            Class::Letter => c.is_alphabetic(),
            Class::Upper => c.is_uppercase(),
            Class::Lower => c.is_lowercase(),
            Class::Number => c.is_numeric(),
            Class::Punctuation => {
                (c.is_ascii_punctuation() && !"$+<=>^`|~".contains(c))
                    || matches!(c, '¡' | '§' | '«' | '¶' | '·' | '»' | '¿' | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}' | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}')
            }
            Class::Symbol => {
                "$+<=>^`|~¢£¤¥¦¨©¬®¯°±´¸×÷".contains(c)
                    || matches!(c, '\u{20a0}'..='\u{20cf}' | '\u{2100}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}')
            }
            Class::Separator => c.is_whitespace() && !c.is_control(),
            Class::Control => c.is_control(),
            Class::Alphanumeric => c.is_ascii_alphanumeric(),
            Class::Hex => c.is_ascii_hexdigit(),
        }
    }
}

fn folded(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

impl Set {
    fn has(&self, c: char, ignore_case: bool) -> bool {
        let one =
            |c: char| self.ranges.iter().any(|&(a, b)| (a..=b).contains(&c)) || self.classes.iter().any(|&(class, is)| class.has(c) == is);
        let found = one(c) || ignore_case && (one(folded(c)) || c.to_uppercase().next().is_some_and(one));
        found != self.not
    }
}

struct Parser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    groups: usize,
    names: Vec<(String, usize)>,
    flags: Flags,
    depth: usize,
    /// How many lookaheads and lookbehinds it's in.
    looking: usize,
}

type Parsed<T> = Result<T, ()>;

impl Parser<'_> {
    fn eat(&mut self, c: char) -> bool {
        self.chars.next_if_eq(&c).is_some()
    }

    fn eat_all(&mut self, text: &str) -> bool {
        let rest: String = self.chars.clone().take(text.chars().count()).collect();
        if rest != text {
            return false;
        }
        text.chars().for_each(|_| {
            self.chars.next();
        });
        true
    }

    fn until(&mut self, end: char) -> Parsed<String> {
        let mut out = String::new();
        loop {
            match self.chars.next().ok_or(())? {
                c if c == end => return Ok(out),
                c => out.push(c),
            }
        }
    }

    fn either(&mut self) -> Parsed<Node> {
        self.depth += 1;
        if self.depth > 100 {
            return Err(());
        }
        let outer = self.flags;
        let mut arms = vec![self.sequence()?];
        while self.eat('|') {
            arms.push(self.sequence()?);
        }
        self.flags = outer;
        self.depth -= 1;
        Ok(if arms.len() == 1 { arms.pop().unwrap() } else { Node::Either(arms) })
    }

    fn sequence(&mut self) -> Parsed<Node> {
        let mut out = Vec::new();
        while let Some(&c) = self.chars.peek() {
            if c == '|' || c == ')' {
                break;
            }
            if self.flags.extended {
                if c.is_whitespace() {
                    self.chars.next();
                    continue;
                }
                if c == '#' {
                    while self.chars.next().is_some_and(|c| c != '\n') {}
                    continue;
                }
            }
            let Some(node) = self.atom()? else { continue };
            out.push(self.repeated(node)?);
        }
        Ok(Node::Sequence(out))
    }

    fn repeated(&mut self, mut node: Node) -> Parsed<Node> {
        loop {
            let (min, max) = match self.chars.peek() {
                Some('*') => (0, usize::MAX),
                Some('+') => (1, usize::MAX),
                Some('?') => (0, 1),
                Some('{') => {
                    let Some(bounds) = self.counted() else { return Ok(node) };
                    // Up to its bracket, which goes below as the other marks do.
                    while self.chars.next_if(|c| *c != '}').is_some() {}
                    bounds
                }
                _ => return Ok(node),
            };
            self.chars.next();
            if min > max || matches!(node, Node::Flags(_) | Node::Keep) {
                return Err(());
            }
            let how = if self.eat('?') {
                Greed::Lazy
            } else if self.eat('+') {
                Greed::Possessive
            } else {
                Greed::Greedy
            };
            node = Node::Repeat { node: Box::new(node), min, max, how };
        }
    }

    /// `{2}`, `{2,}`, `{2,5}` or `{,5}` ahead, or `None` when the bracket is only a character.
    fn counted(&self) -> Option<(usize, usize)> {
        let body: String = self.chars.clone().skip(1).take_while(|c| *c != '}').take(20).collect();
        if !self.chars.clone().nth(1 + body.chars().count()).is_some_and(|c| c == '}') {
            return None;
        }
        let number = |s: &str| s.parse::<usize>().ok().filter(|n| *n <= 65_535);
        match body.split_once(',') {
            None => number(&body).map(|n| (n, n)),
            Some(("", "")) => None,
            Some((a, "")) => Some((number(a)?, usize::MAX)),
            Some(("", b)) => Some((0, number(b)?)),
            Some((a, b)) => Some((number(a)?, number(b)?)),
        }
    }

    fn capture(&mut self, name: Option<String>) -> Parsed<Node> {
        self.groups += 1;
        let index = self.groups;
        if let Some(name) = name {
            if name.is_empty() || !name.chars().all(is_word) || self.names.iter().any(|(n, _)| *n == name) {
                return Err(());
            }
            self.names.push((name, index));
        }
        let body = self.either()?;
        self.close(Node::Group(Box::new(body), Some(index)))
    }

    fn close(&mut self, node: Node) -> Parsed<Node> {
        if self.eat(')') {
            Ok(node)
        } else {
            Err(())
        }
    }

    fn group(&mut self) -> Parsed<Option<Node>> {
        if !self.eat('?') {
            return self.capture(None).map(Some);
        }
        let look = |ahead, is| (ahead, is);
        let found = [("=", look(true, true)), ("!", look(true, false)), ("<=", look(false, true)), ("<!", look(false, false))]
            .into_iter()
            .find(|(mark, _)| self.eat_all(mark));
        if let Some((_, (ahead, is))) = found {
            self.looking += 1;
            let node = Box::new(self.either()?);
            self.looking -= 1;
            return self.close(Node::Look { node, ahead, is }).map(Some);
        }
        if self.eat(':') {
            let node = self.either()?;
            return self.close(Node::Group(Box::new(node), None)).map(Some);
        }
        if self.eat('>') {
            let node = self.either()?;
            return self.close(Node::Atomic(Box::new(node))).map(Some);
        }
        if self.eat('#') {
            self.until(')')?;
            return Ok(None);
        }
        if self.eat_all("P<") || self.eat('<') {
            let name = self.until('>')?;
            return self.capture(Some(name)).map(Some);
        }
        if self.eat('\'') {
            let name = self.until('\'')?;
            return self.capture(Some(name)).map(Some);
        }
        if self.eat_all("P=") {
            let name = self.until(')')?;
            return self.named(&name).map(Some);
        }
        // `(?i)`, `(?-i)`, `(?i:…)`
        let (mut flags, mut on) = (self.flags, true);
        loop {
            match self.chars.next().ok_or(())? {
                '-' => on = false,
                'i' => flags.ignore_case = on,
                'm' => flags.multiline = on,
                's' => flags.dot_all = on,
                'x' => flags.extended = on,
                ')' => {
                    self.flags = flags;
                    return Ok(Some(Node::Flags(flags)));
                }
                ':' => {
                    let outer = std::mem::replace(&mut self.flags, flags);
                    let node = self.either()?;
                    self.flags = outer;
                    let body = Node::Sequence(vec![Node::Flags(flags), node]);
                    return self.close(Node::Group(Box::new(body), None)).map(Some);
                }
                _ => return Err(()),
            }
        }
    }

    fn named(&self, name: &str) -> Parsed<Node> {
        self.names.iter().find(|(n, _)| n == name).map(|(_, i)| Node::Back(*i)).ok_or(())
    }

    fn atom(&mut self) -> Parsed<Option<Node>> {
        Ok(Some(match self.chars.next().ok_or(())? {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '(' => return self.group(),
            '[' => Node::Set(Box::new(self.set()?)),
            '\\' => return self.escape(),
            '*' | '+' | '?' => return Err(()),
            c => Node::Char(c),
        }))
    }

    fn escape(&mut self) -> Parsed<Option<Node>> {
        let class = |class, is| Node::Set(Box::new(Set { classes: vec![(class, is)], ..Set::default() }));
        let c = *self.chars.peek().ok_or(())?;
        if let Some((found, is)) = self.class()? {
            return Ok(Some(class(found, is)));
        }
        self.chars.next();
        Ok(Some(match c {
            'b' => Node::Word(true),
            'B' => Node::Word(false),
            'A' => Node::TextStart,
            'z' => Node::TextEnd,
            'Z' => Node::LastLineEnd,
            // As in PCRE2, not where it could put the start past the end, or before the match before it.
            'K' if self.looking > 0 => return Err(()),
            'K' => Node::Keep,
            'R' => Node::Either(vec![Node::Sequence(vec![Node::Char('\r'), Node::Char('\n')]), class(Class::LineEnd, true)]),
            'Q' => {
                let mut out = Vec::new();
                while self.chars.peek().is_some() && !self.eat_all("\\E") {
                    out.extend(self.chars.next().map(Node::Char));
                }
                Node::Group(Box::new(Node::Sequence(out)), None)
            }
            'E' => return Ok(None),
            '1'..='9' => {
                let mut n = c.to_digit(10).unwrap() as usize;
                while let Some(d) = self.chars.peek().and_then(|c| c.to_digit(10)).filter(|d| n * 10 + *d as usize <= self.groups) {
                    self.chars.next();
                    n = n * 10 + d as usize;
                }
                Node::Back(n)
            }
            'k' | 'g' => {
                let end = match self.chars.next().ok_or(())? {
                    '{' => '}',
                    '<' => '>',
                    '\'' => '\'',
                    d if c == 'g' && d.is_ascii_digit() => return Ok(Some(Node::Back(d.to_digit(10).unwrap() as usize))),
                    _ => return Err(()),
                };
                let name = self.until(end)?;
                match name.parse::<i64>() {
                    Ok(n) if n < 0 => Node::Back(usize::try_from(self.groups as i64 + 1 + n).map_err(|_| ())?),
                    Ok(n) => Node::Back(n as usize),
                    Err(_) => self.named(&name)?,
                }
            }
            _ => Node::Char(self.literal(c)?),
        }))
    }

    /// The character an escape stands for, its letter `c` already taken.
    fn literal(&mut self, c: char) -> Parsed<char> {
        let hex = |p: &mut Self, most: usize| {
            let mut n = 0;
            for _ in 0..most {
                let Some(d) = p.chars.peek().and_then(|c| c.to_digit(16)) else { break };
                p.chars.next();
                n = n * 16 + d;
            }
            char::from_u32(n).ok_or(())
        };
        Ok(match c {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'f' => '\u{c}',
            'e' => '\u{1b}',
            'a' => '\u{7}',
            '0' => '\0',
            'x' if self.eat('{') => u32::from_str_radix(&self.until('}')?, 16).ok().and_then(char::from_u32).ok_or(())?,
            'x' => hex(self, 2)?,
            c if c.is_ascii_alphanumeric() => return Err(()),
            c => c,
        })
    }

    /// A class such as `\d` or `\p{Lu}`, if that's what comes next.
    fn class(&mut self) -> Parsed<Option<(Class, bool)>> {
        let c = *self.chars.peek().ok_or(())?;
        let class = match c.to_ascii_lowercase() {
            'd' => Class::Digit,
            'w' => Class::Word,
            's' => Class::Space,
            'h' => Class::HorizontalSpace,
            'v' => Class::LineEnd,
            'p' => {
                self.chars.next();
                let name = if self.eat('{') { self.until('}')? } else { self.chars.next().ok_or(())?.to_string() };
                let (not, name) = name.strip_prefix('^').map_or((false, name.as_str()), |n| (true, n));
                let class = match name {
                    "L" | "Latin" => Class::Letter,
                    "Lu" => Class::Upper,
                    "Ll" => Class::Lower,
                    "N" | "Nd" => Class::Number,
                    "P" | "Po" | "Ps" | "Pe" | "Pd" => Class::Punctuation,
                    "S" | "Sm" | "Sc" | "Sk" | "So" => Class::Symbol,
                    "Z" | "Zs" => Class::Separator,
                    "C" | "Cc" => Class::Control,
                    _ => return Err(()),
                };
                return Ok(Some((class, (c == 'p') != not)));
            }
            _ => return Ok(None),
        };
        self.chars.next();
        Ok(Some((class, c.is_ascii_lowercase())))
    }

    fn set(&mut self) -> Parsed<Set> {
        let mut set = Set { not: self.eat('^'), ..Set::default() };
        let mut first = true;
        loop {
            let c = self.chars.next().ok_or(())?;
            if c == ']' && !first {
                return Ok(set);
            }
            first = false;
            if c == '[' && self.chars.peek() == Some(&':') {
                let rest: String = self.chars.clone().collect();
                if let Some(end) = rest.find(":]").filter(|end| *end > 0) {
                    let name = &rest[1..end];
                    let (is, name) = name.strip_prefix('^').map_or((true, name), |n| (false, n));
                    let class = match name {
                        "alpha" => Class::Letter,
                        "digit" => Class::Digit,
                        "alnum" => Class::Alphanumeric,
                        "upper" => Class::Upper,
                        "lower" => Class::Lower,
                        "space" => Class::Space,
                        "blank" => Class::Blank,
                        "punct" => Class::Punctuation,
                        "cntrl" => Class::Control,
                        "xdigit" => Class::Hex,
                        "word" => Class::Word,
                        _ => return Err(()),
                    };
                    set.classes.push((class, is));
                    (0..rest[..end + 2].chars().count()).for_each(|_| {
                        self.chars.next();
                    });
                    continue;
                }
            }
            let from = if c == '\\' {
                if let Some(class) = self.class()? {
                    set.classes.push(class);
                    continue;
                }
                match self.chars.next().ok_or(())? {
                    'b' => '\u{8}',
                    c => self.literal(c)?,
                }
            } else {
                c
            };
            let mut ahead = self.chars.clone();
            if ahead.next() == Some('-') && ahead.next().is_some_and(|c| c != ']') {
                self.chars.next();
                let to = match self.chars.next().ok_or(())? {
                    '\\' => {
                        let c = self.chars.next().ok_or(())?;
                        self.literal(c)?
                    }
                    c => c,
                };
                if from > to {
                    return Err(());
                }
                set.ranges.push((from, to));
            } else {
                set.ranges.push((from, from));
            }
        }
    }
}

pub(crate) struct Regex {
    node: Node,
    pub groups: usize,
    names: Vec<(String, usize)>,
    flags: Flags,
}

/// Where a match and its groups are, in characters.
pub(crate) type Match = Vec<Option<(usize, usize)>>;

struct Matcher<'t> {
    text: &'t [char],
    groups: Match,
    start: usize,
    flags: Flags,
    steps: usize,
    depth: usize,
    stop: Option<usize>,
}

/// What's left to match after a node (plain enum rather than `&mut dyn FnMut` so the matcher
/// doesn't enter the WebAssembly indirect call table and stays in the on-demand module).
enum Cont<'a> {
    Accept,
    At(usize),
    RecordStop,
    RestoreFlags { flags: Flags, next: &'a Cont<'a> },
    CloseGroup { index: usize, start: usize, flags: Flags, next: &'a Cont<'a> },
    Seq { rest: &'a [Node], next: &'a Cont<'a> },
    Again { node: &'a Node, min: usize, max: usize, lazy: bool, done: usize, prev: usize, next: &'a Cont<'a> },
}

impl<'t> Matcher<'t> {
    fn same(&self, a: char, b: char) -> bool {
        a == b || self.flags.ignore_case && folded(a) == folded(b)
    }

    fn one(&self, node: &Node, at: usize) -> bool {
        let Some(&c) = self.text.get(at) else { return false };
        match node {
            Node::Char(x) => self.same(*x, c),
            Node::Any => self.flags.dot_all || c != '\n',
            Node::Set(set) => set.has(c, self.flags.ignore_case),
            _ => false,
        }
    }

    fn step(&mut self) -> Result<(), ()> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(());
        }
        Ok(())
    }

    fn apply(&mut self, cont: &Cont<'_>, to: usize) -> Result<bool, ()> {
        match cont {
            Cont::Accept => Ok(true),
            Cont::At(expected) => Ok(to == *expected),
            Cont::RecordStop => {
                self.stop = Some(to);
                Ok(true)
            }
            Cont::RestoreFlags { flags, next } => {
                let inner = std::mem::replace(&mut self.flags, *flags);
                let found = self.apply(next, to)?;
                self.flags = inner;
                Ok(found)
            }
            Cont::CloseGroup { index, start, flags, next } => {
                let before = self.groups[*index].replace((*start, to));
                let inner = std::mem::replace(&mut self.flags, *flags);
                let found = self.apply(next, to)?;
                self.flags = inner;
                if !found {
                    self.groups[*index] = before;
                }
                Ok(found)
            }
            Cont::Seq { rest, next } => self.sequence(rest, to, next),
            Cont::Again { node, min, max, lazy, done, prev, next } => {
                if to == *prev && *done >= *min {
                    return Ok(false);
                }
                self.again(node, *min, *max, *lazy, *done + 1, to, next)
            }
        }
    }

    fn run(&mut self, node: &Node, at: usize, next: &Cont<'_>) -> Result<bool, ()> {
        self.step()?;
        if self.depth >= MAX_DEPTH || !crate::eval::has_room() {
            return Err(());
        }
        self.depth += 1;
        let out = self.run_inner(node, at, next);
        self.depth -= 1;
        out
    }

    fn run_inner(&mut self, node: &Node, at: usize, next: &Cont<'_>) -> Result<bool, ()> {
        let word = |i: Option<usize>| i.and_then(|i| self.text.get(i)).is_some_and(|c| is_word(*c));
        let end = self.text.len();
        let holds = match node {
            Node::Char(_) | Node::Any | Node::Set(_) => return Ok(self.one(node, at) && self.apply(next, at + 1)?),
            Node::Start => at == 0 || self.flags.multiline && self.text[at - 1] == '\n',
            Node::End => at == end || at + 1 == end && self.text[at] == '\n' || self.flags.multiline && self.text[at] == '\n',
            Node::TextStart => at == 0,
            Node::TextEnd => at == end,
            Node::LastLineEnd => at == end || at + 1 == end && self.text[at] == '\n',
            Node::Word(is) => (word(at.checked_sub(1)) != word(Some(at))) == *is,
            Node::Keep => {
                let was = std::mem::replace(&mut self.start, at);
                let found = self.apply(next, at)?;
                if !found {
                    self.start = was;
                }
                return Ok(found);
            }
            Node::Flags(flags) => {
                let was = std::mem::replace(&mut self.flags, *flags);
                let found = self.apply(next, at)?;
                self.flags = was;
                return Ok(found);
            }
            Node::Sequence(nodes) => return self.sequence(nodes, at, next),
            Node::Either(arms) => {
                for arm in arms {
                    if self.run(arm, at, next)? {
                        return Ok(true);
                    }
                }
                return Ok(false);
            }
            Node::Group(body, index) => {
                // Flags set inside end with it.
                let flags = self.flags;
                let Some(index) = *index else {
                    let cont = Cont::RestoreFlags { flags, next };
                    return self.run(body, at, &cont);
                };
                let was = self.groups[index];
                let cont = Cont::CloseGroup { index, start: at, flags, next };
                let found = self.run(body, at, &cont)?;
                if !found {
                    self.groups[index] = was;
                }
                return Ok(found);
            }
            Node::Back(index) => {
                let Some(&Some((a, b))) = self.groups.get(*index) else { return Ok(false) };
                let len = b - a;
                if at + len > end || (0..len).any(|i| !self.same(self.text[a + i], self.text[at + i])) {
                    return Ok(false);
                }
                return self.apply(next, at + len);
            }
            Node::Look { node, ahead, is } => {
                let was = self.groups.clone();
                let found = if *ahead {
                    self.run(node, at, &Cont::Accept)?
                } else {
                    let mut found = false;
                    for from in (0..=at).rev() {
                        if self.run(node, from, &Cont::At(at))? {
                            found = true;
                            break;
                        }
                    }
                    found
                };
                if found != *is {
                    self.groups = was;
                    return Ok(false);
                }
                if !is {
                    self.groups = was;
                }
                true
            }
            Node::Atomic(node) => {
                let was = self.groups.clone();
                let prev_stop = self.stop.take();
                self.run(node, at, &Cont::RecordStop)?;
                let stop = self.stop;
                self.stop = prev_stop;
                let Some(to) = stop else { return Ok(false) };
                if self.apply(next, to)? {
                    return Ok(true);
                }
                self.groups = was;
                return Ok(false);
            }
            Node::Repeat { node, min, max, how } => return self.repeat(node, *min, *max, *how, at, next),
        };
        Ok(holds && self.apply(next, at)?)
    }

    fn sequence(&mut self, nodes: &[Node], at: usize, next: &Cont<'_>) -> Result<bool, ()> {
        // Characters in a row need no calls of their own.
        let mut at = at;
        let mut rest = nodes;
        while let Some((node @ (Node::Char(_) | Node::Any | Node::Set(_)), left)) = rest.split_first() {
            if !self.one(node, at) {
                return Ok(false);
            }
            at += 1;
            rest = left;
        }
        match rest.split_first() {
            None => self.apply(next, at),
            Some((node, rest)) => {
                let cont = Cont::Seq { rest, next };
                self.run(node, at, &cont)
            }
        }
    }

    fn repeat(&mut self, node: &Node, min: usize, max: usize, how: Greed, at: usize, next: &Cont<'_>) -> Result<bool, ()> {
        // One character over and over: count them, then give back one at a time.
        if matches!(node, Node::Char(_) | Node::Any | Node::Set(_)) {
            let most = max.min(self.text.len() - at.min(self.text.len()));
            if how == Greed::Lazy {
                for n in 0..=most {
                    self.step()?;
                    if n >= min && self.apply(next, at + n)? {
                        return Ok(true);
                    }
                    if n == most || !self.one(node, at + n) {
                        break;
                    }
                }
                return Ok(false);
            }
            let mut n = 0;
            while n < most && self.one(node, at + n) {
                n += 1;
            }
            self.steps += n;
            if n < min {
                return Ok(false);
            }
            if how == Greed::Possessive {
                return self.apply(next, at + n);
            }
            for n in (min..=n).rev() {
                self.step()?;
                if self.apply(next, at + n)? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        if how == Greed::Possessive {
            let greedy = Node::Repeat { node: Box::new(node.clone()), min, max, how: Greed::Greedy };
            return self.run(&Node::Atomic(Box::new(greedy)), at, next);
        }
        self.again(node, min, max, how == Greed::Lazy, 0, at, next)
    }

    #[allow(clippy::too_many_arguments)]
    fn again(&mut self, node: &Node, min: usize, max: usize, lazy: bool, done: usize, at: usize, next: &Cont<'_>) -> Result<bool, ()> {
        if lazy && done >= min && self.apply(next, at)? {
            return Ok(true);
        }
        if done < max {
            let cont = Cont::Again { node, min, max, lazy, done, prev: at, next };
            if self.run(node, at, &cont)? {
                return Ok(true);
            }
        }
        Ok(!lazy && done >= min && self.apply(next, at)?)
    }
}

impl Regex {
    pub fn new(pattern: &str, ignore_case: bool) -> Result<Regex, &'static str> {
        let flags = Flags { ignore_case, multiline: false, dot_all: false, extended: false };
        let mut p = Parser { chars: pattern.chars().peekable(), groups: 0, names: Vec::new(), flags, depth: 0, looking: 0 };
        let node = p.either().map_err(|()| "#VALUE!")?;
        if p.chars.next().is_some() {
            return Err("#VALUE!");
        }
        Ok(Regex { node, groups: p.groups, names: p.names, flags })
    }

    /// The first match from `from` on. #VALUE! when it takes too long.
    pub fn find(&self, text: &[char], from: usize) -> Result<Option<Match>, &'static str> {
        let mut m = Matcher { text, groups: vec![None; self.groups + 1], start: 0, flags: self.flags, steps: 0, depth: 0, stop: None };
        for at in from..=text.len() {
            m.groups.fill(None);
            m.start = at;
            m.flags = self.flags;
            m.stop = None;
            let found = m.run(&self.node, at, &Cont::RecordStop);
            if let (true, Some(end)) = (found.map_err(|()| "#VALUE!")?, m.stop) {
                m.groups[0] = Some((m.start.min(end), end));
                return Ok(Some(m.groups));
            }
        }
        Ok(None)
    }

    pub fn find_all(&self, text: &[char]) -> Result<Vec<Match>, &'static str> {
        let mut out = Vec::new();
        let mut from = 0;
        while from <= text.len() {
            let Some(found) = self.find(text, from)? else { break };
            let (a, b) = found[0].unwrap_or_default();
            // After an empty match, on to the next character.
            from = if b > a.max(from) { b } else { b.max(from) + 1 };
            out.push(found);
        }
        Ok(out)
    }

    /// A match put in place of `$1`, `${name}` and `$0` in `replacement`.
    pub fn expand(&self, replacement: &str, text: &[char], found: &Match, out: &mut String) -> Result<(), &'static str> {
        let mut rest = replacement;
        while let Some(i) = rest.find(['$', '\\']) {
            out.push_str(&rest[..i]);
            let after = &rest[i + 1..];
            if rest[i..].starts_with('\\') {
                // `\$` is a dollar sign, and `\n` a new line.
                let mut chars = after.chars();
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(c) => out.push(c),
                    None => out.push('\\'),
                }
                rest = chars.as_str();
                continue;
            }
            if let Some(left) = after.strip_prefix('$') {
                out.push('$');
                rest = left;
                continue;
            }
            let (name, left) = match after.strip_prefix('{') {
                Some(braced) => braced.split_once('}').ok_or("#VALUE!")?,
                None => {
                    // As many digits as make a group there is.
                    let digits = after.bytes().take_while(u8::is_ascii_digit).count();
                    let most = (1..=digits).rev().find(|&n| after[..n].parse::<usize>().is_ok_and(|g| g <= self.groups)).unwrap_or(digits);
                    after.split_at(most)
                }
            };
            if name.is_empty() {
                out.push('$');
                rest = after;
                continue;
            }
            let index = match name.parse::<usize>() {
                Ok(n) => n,
                Err(_) => self.names.iter().find(|(n, _)| n == name).ok_or("#VALUE!")?.1,
            };
            if let Some((a, b)) = *found.get(index).ok_or("#VALUE!")? {
                out.extend(&text[a..b]);
            }
            rest = left;
        }
        out.push_str(rest);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(pattern: &str, text: &str) -> Option<String> {
        let chars: Vec<char> = text.chars().collect();
        let m = Regex::new(pattern, false).unwrap().find(&chars, 0).unwrap()?;
        let (a, b) = m[0].unwrap();
        Some(chars[a..b].iter().collect())
    }

    #[test]
    fn matches_as_pcre_does() {
        for (pattern, text, wanted) in [
            (r"\d{3}-\d{4}", "call 555-0199 now", Some("555-0199")),
            (r"a{2,3}", "caaaat", Some("aaa")),
            (r"a{2,3}?", "caaaat", Some("aa")),
            (r"a{,2}b", "aaab", Some("aab")),
            (r"x{y", "x{y", Some("x{y")),
            (r"<.+?>", "<b><i>", Some("<b>")),
            (r"<.+>", "<b><i>", Some("<b><i>")),
            (r"(\w)\1", "letter", Some("tt")),
            (r"(?<c>\w)\k<c>", "letter", Some("tt")),
            (r"(?<=\$)\d+", "cost $42", Some("42")),
            (r"\b\w+(?=!)", "oh hello!", Some("hello")),
            (r"\d+(?!%)\b", "10% 20", Some("20")),
            (r"(?i)HELLO", "say hello", Some("hello")),
            (r"(?i:H)ello", "hELLO hello", Some("hello")),
            (r"(?m)^b$", "a\nb\nc", Some("b")),
            (r"^b$", "a\nb\nc", None),
            (r"[^a-c\d]+", "ab1xyz", Some("xyz")),
            (r"[]a]+", "x]a]", Some("]a]")),
            (r"[[:upper:]]+", "abCDe", Some("CD")),
            (r"\p{Lu}\p{Ll}+", "été Été", Some("Été")),
            (r"(?>a+)ab", "aaab", None),
            (r"a++b", "aaab", Some("aaab")),
            (r"foo\Kbar", "foobar", Some("bar")),
            (r"\Qa.b\E+", "a.bb", Some("a.b")),
            (r"(a|ab)(c|bcd)(d*)", "abcd", Some("abcd")),
            (r"(?:)*x", "x", Some("x")),
            (r"(a*)*b", "aab", Some("aab")),
            ("", "abc", Some("")),
        ] {
            assert_eq!(found(pattern, text).as_deref(), wanted, "{pattern} in {text}");
        }
        for pattern in ["(", ")", "[a", "*a", r"\", "a{3,2}", "(?<n>a)(?<n>b)", "[z-a]", r"\y", r"(?P=no)"] {
            assert!(Regex::new(pattern, false).is_err(), "{pattern}");
        }
    }

    #[test]
    fn a_pattern_that_would_take_for_ever_gives_up() {
        let text: Vec<char> = "a".repeat(60).chars().collect();
        assert_eq!(Regex::new("(a|aa)+$b", false).unwrap().find(&text, 0), Err("#VALUE!"));
        // And a long text isn't one: each turn of a group goes a few calls deeper.
        let text: Vec<char> = "ab".repeat(20_000).chars().collect();
        assert!(Regex::new("[ab]*c", false).unwrap().find(&text[..2000], 0).unwrap().is_none());
    }
}

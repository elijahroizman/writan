//! The math tree. TeX and Office Math both read into it, layout draws it, and it writes back out
//! as Office Math or TeX. It is close to MathML: rows of tokens, with fractions, roots, scripts,
//! stretchy fences and tables built from them.

/// A TeX atom class: what decides the space between neighbours.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    Ord,
    /// A large operator (∑, ∫) or a named one (sin, lim).
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    Inner,
}

/// A math alphabet. Letters and digits are drawn from the Unicode Mathematical Alphanumeric
/// Symbols block of the font for every variant except `Normal`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub enum Variant {
    #[default]
    Normal,
    Italic,
    Bold,
    BoldItalic,
    DoubleStruck,
    Script,
    BoldScript,
    Fraktur,
    BoldFraktur,
    SansSerif,
    SansBold,
    SansItalic,
    SansBoldItalic,
    Monospace,
}

/// What a token is, as MathML would tag it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum TokKind {
    /// A variable or a function name (`mi`).
    Ident,
    /// A number (`mn`).
    Number,
    /// An operator, a relation, a fence or punctuation (`mo`).
    Operator,
    /// Ordinary text (`mtext`): `\text{...}`, Word's normal text.
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub text: String,
    pub kind: TokKind,
    pub variant: Variant,
    pub class: Class,
    /// A large operator (∑, ∫, ⋃): drawn bigger in display style.
    pub large: bool,
}

impl Token {
    pub fn new(text: impl Into<String>, kind: TokKind, variant: Variant, class: Class) -> Token {
        Token { text: text.into(), kind, variant, class, large: false }
    }

    pub fn ident(text: impl Into<String>) -> Token {
        let text = text.into();
        let variant = if text.chars().count() == 1 { Variant::Italic } else { Variant::Normal };
        Token::new(text, TokKind::Ident, variant, Class::Ord)
    }

    pub fn number(text: impl Into<String>) -> Token {
        Token::new(text, TokKind::Number, Variant::Normal, Class::Ord)
    }

    pub fn op(text: impl Into<String>, class: Class) -> Token {
        Token::new(text, TokKind::Operator, Variant::Normal, class)
    }

    pub fn text(text: impl Into<String>, variant: Variant) -> Token {
        Token::new(text, TokKind::Text, variant, Class::Ord)
    }
}

/// Where a large operator's limits go.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Limits {
    /// Above and below in display style for large and named operators, beside otherwise.
    #[default]
    Auto,
    /// Always above and below (`\limits`, Word's `undOvr`).
    Limits,
    /// Always beside (`\nolimits`, Word's `subSup`).
    NoLimits,
}

/// TeX's four styles.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MathStyle {
    Display,
    Text,
    Script,
    ScriptScript,
}

/// A table's column alignment.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ColAlign {
    Left,
    Center,
    Right,
}

/// What kind of table: it sets the spacing between columns and rows.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TableKind {
    /// `matrix` and `array`: centred columns, one em apart.
    Matrix,
    /// `smallmatrix`: script style, close together.
    Small,
    /// `align`, `aligned`, `split`: right and left columns in pairs, display style.
    Align,
    /// `gather`, `multline`, Word's equation array: one centred column, display style.
    Gather,
    /// `cases`: left-aligned columns, text style.
    Cases,
    /// `CD`: commutative diagrams.
    Diagram,
}

/// A table line between columns or rows.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Line {
    #[default]
    None,
    Solid,
    Dashed,
}

/// What `\enclose`, `\boxed`, `\cancel` and Word's border box draw.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Notation {
    Box,
    RoundedBox,
    Circle,
    Top,
    Bottom,
    Left,
    Right,
    /// A line from bottom left to top right (`\cancel`).
    UpStrike,
    /// A line from top left to bottom right (`\bcancel`).
    DownStrike,
    HorizontalStrike,
    VerticalStrike,
    /// A line through the middle, ending in an arrow (`\cancelto`).
    UpArrow,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Row(Vec<Node>),
    Tok(Token),
    /// Horizontal space in ems; negative pulls things together.
    Space(f64),
    /// A fraction. `rule` is the bar's thickness in ems: `None` for the font's own, `Some(0)` for
    /// none (`\binom`, Word's `noBar`). `open` and `close` fence it (`\binom`).
    Frac {
        num: Box<Node>,
        den: Box<Node>,
        rule: Option<f64>,
        style: Option<MathStyle>,
        open: Option<char>,
        close: Option<char>,
    },
    Root {
        body: Box<Node>,
        index: Option<Box<Node>>,
    },
    /// Subscript and superscript, or limits under and over a large operator.
    Scripts {
        base: Box<Node>,
        sub: Option<Box<Node>>,
        sup: Option<Box<Node>>,
        limits: Limits,
    },
    /// Scripts before the base (`\prescript`, `\sideset`, Word's `sPre`).
    PreScripts {
        base: Box<Node>,
        sub: Option<Box<Node>>,
        sup: Option<Box<Node>>,
    },
    /// Something stacked under and over the base at script size (`\overset`, Word's limits).
    UnderOver {
        base: Box<Node>,
        under: Option<Box<Node>>,
        over: Option<Box<Node>>,
    },
    /// An accent over or under the base. A stretchy one (`\widehat`, `\overbrace`,
    /// `\overrightarrow`) grows to the base's width.
    Accent {
        base: Box<Node>,
        accent: char,
        over: bool,
        stretchy: bool,
    },
    /// `\overline` and `\underline`.
    Bar {
        base: Box<Node>,
        over: bool,
    },
    /// Fences that grow to fit their content: `\left( a \middle| b \right)`, Word's delimiters.
    /// `None` is an empty fence (`\left.`).
    Fenced {
        open: Option<char>,
        close: Option<char>,
        parts: Vec<Node>,
        /// Between parts; `None` repeats the last given.
        seps: Vec<char>,
    },
    /// A delimiter at a fixed size: `\big(` is 1 through `\Bigg(` at 4.
    BigDelim {
        delim: char,
        size: u8,
        class: Class,
    },
    /// A stretchy arrow with something written over and under it (`\xrightarrow`).
    XArrow {
        arrow: char,
        over: Option<Box<Node>>,
        under: Option<Box<Node>>,
    },
    /// Gives its content another class (`\mathop`, `\mathrel`, ...).
    Class {
        class: Class,
        body: Box<Node>,
        /// For `\mathop` and `\operatorname*`: limits go above and below in display style.
        limits: bool,
    },
    Table {
        rows: Vec<Vec<Node>>,
        kind: TableKind,
        /// One per column, repeating the last.
        align: Vec<ColAlign>,
        /// `col_lines[i]` is the line before column `i`; one more than the columns at most.
        col_lines: Vec<Line>,
        /// `row_lines[i]` is the line above row `i`; one more than the rows at most.
        row_lines: Vec<Line>,
        /// Labels shown at the right of a numbered row.
        tags: Vec<Option<Node>>,
        /// Fences around the table: `pmatrix`'s parentheses, `cases`'s brace.
        open: Option<char>,
        close: Option<char>,
        /// Extra space between rows, in ems (`\\[4pt]`, `\arraystretch`).
        row_gap: f64,
    },
    /// Content in another style, color or size.
    Style {
        style: Option<MathStyle>,
        /// `0xRRGGBB`
        color: Option<u32>,
        /// A size multiplier (`\large`, Word's run size).
        scale: Option<f64>,
        body: Box<Node>,
    },
    /// Space the content takes without drawing it: all of it (`\phantom`), its width
    /// (`\hphantom`) or its height (`\vphantom`).
    Phantom {
        body: Box<Node>,
        width: bool,
        height: bool,
    },
    /// Drawn, but with no height or depth (`\smash`), or no width (`\llap`, `\clap`, `\rlap`).
    Smash {
        body: Box<Node>,
        top: bool,
        bottom: bool,
    },
    Lap {
        body: Box<Node>,
        align: ColAlign,
    },
    /// Moved up (positive) or down, in ems.
    Raise {
        body: Box<Node>,
        by: f64,
    },
    Enclose {
        body: Box<Node>,
        notations: Vec<Notation>,
        /// Line color, `0xRRGGBB`; `None` for the text color.
        color: Option<u32>,
        background: Option<u32>,
        /// Padding in ems.
        pad: f64,
        /// `\cancelto`'s value at the arrow's tip.
        label: Option<Box<Node>>,
    },
    /// Something that could not be read, shown in red as written.
    Error(String),
}

impl Node {
    pub fn row(mut nodes: Vec<Node>) -> Node {
        if nodes.len() == 1 {
            nodes.pop().unwrap()
        } else {
            Node::Row(nodes)
        }
    }

    pub fn empty() -> Node {
        Node::Row(Vec::new())
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Node::Row(v) if v.iter().all(Node::is_empty))
    }

    /// The atom class this node takes in a row.
    pub fn class(&self) -> Class {
        match self {
            Node::Tok(t) => t.class,
            Node::Scripts { base, .. } | Node::UnderOver { base, .. } | Node::PreScripts { base, .. } | Node::Accent { base, .. } => {
                base.class()
            }
            Node::Class { class, .. } => *class,
            Node::BigDelim { class, .. } => *class,
            Node::Fenced { .. } => Class::Inner,
            Node::Frac { .. } => Class::Inner,
            Node::XArrow { .. } => Class::Rel,
            Node::Style { body, .. } | Node::Phantom { body, .. } | Node::Smash { body, .. } | Node::Raise { body, .. } => body.class(),
            Node::Row(v) if v.len() == 1 => v[0].class(),
            Node::Space(_) => Class::Ord,
            _ => Class::Ord,
        }
    }

    /// The text of every token, in order: what an equation reads as with its structure gone.
    pub fn text(&self) -> String {
        let mut s = String::new();
        self.push_text(&mut s);
        s
    }

    fn push_text(&self, s: &mut String) {
        match self {
            Node::Tok(t) => s.push_str(&t.text),
            Node::Error(e) => s.push_str(e),
            Node::Space(_) => {}
            Node::BigDelim { delim, .. } => s.push(*delim),
            Node::Fenced { open, close, parts, .. } => {
                if let Some(c) = open {
                    s.push(*c);
                }
                for p in parts {
                    p.push_text(s);
                }
                if let Some(c) = close {
                    s.push(*c);
                }
            }
            _ => self.each_child(&mut |c| c.push_text(s)),
        }
    }

    /// Calls `f` on each child, in reading order.
    pub fn each_child(&self, f: &mut dyn FnMut(&Node)) {
        match self {
            Node::Row(v) => v.iter().for_each(f),
            Node::Tok(_) | Node::Space(_) | Node::BigDelim { .. } | Node::Error(_) => {}
            Node::Frac { num, den, .. } => {
                f(num);
                f(den);
            }
            Node::Root { body, index } => {
                if let Some(i) = index {
                    f(i);
                }
                f(body);
            }
            Node::Scripts { base, sub, sup, .. } | Node::PreScripts { base, sub, sup } => {
                f(base);
                if let Some(n) = sub {
                    f(n);
                }
                if let Some(n) = sup {
                    f(n);
                }
            }
            Node::UnderOver { base, under, over } => {
                f(base);
                if let Some(n) = under {
                    f(n);
                }
                if let Some(n) = over {
                    f(n);
                }
            }
            Node::XArrow { over, under, .. } => {
                if let Some(n) = over {
                    f(n);
                }
                if let Some(n) = under {
                    f(n);
                }
            }
            Node::Accent { base, .. } | Node::Bar { base, .. } => f(base),
            Node::Fenced { parts, .. } => parts.iter().for_each(f),
            Node::Class { body, .. }
            | Node::Style { body, .. }
            | Node::Phantom { body, .. }
            | Node::Smash { body, .. }
            | Node::Lap { body, .. }
            | Node::Raise { body, .. } => f(body),
            Node::Enclose { body, label, .. } => {
                f(body);
                if let Some(l) = label {
                    f(l);
                }
            }
            Node::Table { rows, .. } => rows.iter().flatten().for_each(f),
        }
    }
}

/// An equation: its tree, whether it's shown on its own line, and its number (`\tag`).
#[derive(Clone, Debug, PartialEq)]
pub struct Math {
    pub root: Node,
    pub display: bool,
    pub tag: Option<Node>,
}

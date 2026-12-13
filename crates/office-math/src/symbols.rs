//! TeX control words that stand for a character: math symbols, named operators, accents,
//! delimiters and text-mode symbols. Names, characters and classes follow the MathJax packages
//! Writan used to load: base, ams, gensymb, upgreek, mathtools, textcomp and textmacros.
//!
//! Each table is a static slice sorted by name, searched with a binary search. A unit test checks
//! the order and that no name appears twice.

use crate::node::Class;

/// A math-mode control word that stands for one character: `\alpha` is ('α', Ord), `\le` is
/// ('≤', Rel), `\sum` is ('∑', Op, large).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Symbol {
    pub ch: char,
    pub class: Class,
    /// A large operator (∑, ∫, ⋃): drawn bigger in display style.
    pub large: bool,
    /// A letter TeX treats as a variable: Greek, ℓ, ℏ, ı and ȷ. TeX sets lowercase Greek, ı and ȷ
    /// in italic and capital Greek upright, unless the name starts with `var`.
    pub letter: bool,
}

/// Looks up a math symbol by its name without the backslash. Control symbols drop the backslash
/// too: `\{` is `"{"` and `\|` is `"|"`.
pub fn symbol(name: &str) -> Option<Symbol> {
    SYMBOL_TABLES.iter().find_map(|table| find(table, name))
}

/// A named operator written upright: `\sin` is ("sin", false), `\lim` is ("lim", true). The flag
/// says whether its limits go above and below in display style. `\varliminf`, `\varlimsup`,
/// `\varinjlim` and `\varprojlim` come back as plain "lim": the bar or arrow under or over it is
/// the parser's to add.
pub fn named_operator(name: &str) -> Option<(&'static str, bool)> {
    find(NAMED_OPERATORS, name)
}

/// An accent drawn over or under its base.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Accent {
    pub ch: char,
    pub over: bool,
    /// Grows to the base's width: `\widehat`, `\overbrace`, `\overrightarrow`.
    pub stretchy: bool,
}

/// Looks up an accent command (`\hat`, `\widehat`, `\overbrace`, `\underbrace` ...) by name.
/// `\overline` and `\underline` are not accents: they are `Node::Bar`.
pub fn accent(name: &str) -> Option<Accent> {
    find(ACCENTS, name)
}

/// What a delimiter after `\left`, `\right`, `\middle` or `\big` draws. `name` is a control word
/// without its backslash (`"langle"`, `"{"` for `\{`) or a single character (`"("`, `"|"`, `"⌈"`).
/// `\|` is passed with its backslash, `"\\|"`, because a bare `"|"` is the single bar. `.` is the
/// empty delimiter, `Some(None)`; `<` and `>` are angle brackets.
pub fn delimiter(name: &str) -> Option<Option<char>> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some('.'), None) => Some(None),
        (Some('<'), None) => Some(Some('⟨')),
        (Some('>'), None) => Some(Some('⟩')),
        (Some(c), None) if "()[]/|".contains(c) || DELIMITERS.iter().any(|&(_, d)| d == c) => Some(Some(c)),
        _ => find(DELIMITERS, name).map(Some),
    }
}

/// Looks up a text-mode control word used inside `\text{...}` (`\textdegree`, `\ss`, `\%` ...)
/// by its name without the backslash.
pub fn text_symbol(name: &str) -> Option<&'static str> {
    find(TEXT_SYMBOLS, name)
}

/// The combining character a text-mode accent puts on the next letter: `\'e` is e + U+0301.
pub fn text_accent(name: &str) -> Option<char> {
    Some(match name {
        "'" => '\u{301}',
        "`" => '\u{300}',
        "^" => '\u{302}',
        "\"" => '\u{308}',
        "~" => '\u{303}',
        "=" => '\u{304}',
        "." => '\u{307}',
        "u" => '\u{306}',
        "v" => '\u{30C}',
        "H" => '\u{30B}',
        "r" => '\u{30A}',
        "c" => '\u{327}',
        "k" => '\u{328}',
        "d" => '\u{323}',
        "b" => '\u{331}',
        "t" => '\u{361}',
        _ => return None,
    })
}

fn find<T: Copy>(table: &[(&str, T)], name: &str) -> Option<T> {
    table.binary_search_by(|&(n, _)| n.cmp(name)).ok().map(|i| table[i].1)
}

const fn sym(ch: char, class: Class) -> Symbol {
    Symbol { ch, class, large: false, letter: false }
}
const fn letter(ch: char) -> Symbol {
    Symbol { ch, class: Class::Ord, large: false, letter: true }
}
const fn large(ch: char) -> Symbol {
    Symbol { ch, class: Class::Op, large: true, letter: false }
}
const fn ord(ch: char) -> Symbol {
    sym(ch, Class::Ord)
}
const fn bin(ch: char) -> Symbol {
    sym(ch, Class::Bin)
}
const fn rel(ch: char) -> Symbol {
    sym(ch, Class::Rel)
}
const fn open(ch: char) -> Symbol {
    sym(ch, Class::Open)
}
const fn close(ch: char) -> Symbol {
    sym(ch, Class::Close)
}
const fn punct(ch: char) -> Symbol {
    sym(ch, Class::Punct)
}
const fn inner(ch: char) -> Symbol {
    sym(ch, Class::Inner)
}

type Table = &'static [(&'static str, Symbol)];

const SYMBOL_TABLES: &[Table] =
    &[GREEK, UPRIGHT_GREEK, ORDINARY, LARGE_OPERATORS, BINARY, RELATIONS, NEGATED_RELATIONS, ARROWS, FENCES, PUNCTUATION];

// Greek. Capitals share their character with the `var` forms; the parser picks italic or upright.
const GREEK: Table = &[
    ("Delta", letter('Δ')),
    ("Gamma", letter('Γ')),
    ("Lambda", letter('Λ')),
    ("Omega", letter('Ω')),
    ("Phi", letter('Φ')),
    ("Pi", letter('Π')),
    ("Psi", letter('Ψ')),
    ("Sigma", letter('Σ')),
    ("Theta", letter('Θ')),
    ("Upsilon", letter('Υ')),
    ("Xi", letter('Ξ')),
    ("alpha", letter('α')),
    ("beta", letter('β')),
    ("chi", letter('χ')),
    ("delta", letter('δ')),
    ("digamma", letter('ϝ')),
    ("ell", letter('ℓ')),
    ("epsilon", letter('ϵ')),
    ("eta", letter('η')),
    ("gamma", letter('γ')),
    ("hbar", letter('ℏ')),
    ("hslash", letter('ℏ')),
    ("imath", letter('ı')),
    ("iota", letter('ι')),
    ("jmath", letter('ȷ')),
    ("kappa", letter('κ')),
    ("lambda", letter('λ')),
    ("mu", letter('μ')),
    ("nu", letter('ν')),
    ("omega", letter('ω')),
    ("omicron", letter('ο')),
    ("phi", letter('ϕ')),
    ("pi", letter('π')),
    ("psi", letter('ψ')),
    ("rho", letter('ρ')),
    ("sigma", letter('σ')),
    ("tau", letter('τ')),
    ("theta", letter('θ')),
    ("upsilon", letter('υ')),
    ("varDelta", letter('Δ')),
    ("varGamma", letter('Γ')),
    ("varLambda", letter('Λ')),
    ("varOmega", letter('Ω')),
    ("varPhi", letter('Φ')),
    ("varPi", letter('Π')),
    ("varPsi", letter('Ψ')),
    ("varSigma", letter('Σ')),
    ("varTheta", letter('Θ')),
    ("varUpsilon", letter('Υ')),
    ("varXi", letter('Ξ')),
    ("varepsilon", letter('ε')),
    ("varkappa", letter('ϰ')),
    ("varphi", letter('φ')),
    ("varpi", letter('ϖ')),
    ("varrho", letter('ϱ')),
    ("varsigma", letter('ς')),
    ("vartheta", letter('ϑ')),
    ("xi", letter('ξ')),
    ("zeta", letter('ζ')),
];

// upgreek: always upright.
const UPRIGHT_GREEK: Table = &[
    ("Updelta", ord('Δ')),
    ("Upgamma", ord('Γ')),
    ("Uplambda", ord('Λ')),
    ("Upomega", ord('Ω')),
    ("Upphi", ord('Φ')),
    ("Uppi", ord('Π')),
    ("Uppsi", ord('Ψ')),
    ("Upsigma", ord('Σ')),
    ("Uptheta", ord('Θ')),
    ("Upupsilon", ord('Υ')),
    ("Upxi", ord('Ξ')),
    ("upalpha", ord('α')),
    ("upbeta", ord('β')),
    ("upchi", ord('χ')),
    ("updelta", ord('δ')),
    ("upepsilon", ord('ϵ')),
    ("upeta", ord('η')),
    ("upgamma", ord('γ')),
    ("upiota", ord('ι')),
    ("upkappa", ord('κ')),
    ("uplambda", ord('λ')),
    ("upmu", ord('μ')),
    ("upnu", ord('ν')),
    ("upomega", ord('ω')),
    ("upomicron", ord('ο')),
    ("upphi", ord('ϕ')),
    ("uppi", ord('π')),
    ("uppsi", ord('ψ')),
    ("uprho", ord('ρ')),
    ("upsigma", ord('σ')),
    ("uptau", ord('τ')),
    ("uptheta", ord('θ')),
    ("upupsilon", ord('υ')),
    ("upvarepsilon", ord('ε')),
    ("upvarphi", ord('φ')),
    ("upvarpi", ord('ϖ')),
    ("upvarrho", ord('ϱ')),
    ("upvarsigma", ord('ς')),
    ("upvartheta", ord('ϑ')),
    ("upxi", ord('ξ')),
    ("upzeta", ord('ζ')),
];

// Ordinary symbols, Hebrew letters, gensymb units and the escaped characters.
const ORDINARY: Table = &[
    ("#", ord('#')),
    ("$", ord('$')),
    ("%", ord('%')),
    ("&", ord('&')),
    ("And", ord('&')),
    ("Bbbk", ord('𝕜')),
    ("Box", ord('◻')),
    ("Diamond", ord('◊')),
    ("Finv", ord('Ⅎ')),
    ("Game", ord('⅁')),
    ("Im", ord('ℑ')),
    ("Re", ord('ℜ')),
    ("S", ord('§')),
    ("_", ord('_')),
    ("aleph", ord('ℵ')),
    ("angle", ord('∠')),
    ("backprime", ord('‵')),
    ("backslash", ord('\\')),
    ("beth", ord('ℶ')),
    ("bigstar", ord('★')),
    ("blacklozenge", ord('⧫')),
    ("blacksquare", ord('◼')),
    ("blacktriangle", ord('▴')),
    ("blacktriangledown", ord('▾')),
    ("bot", ord('⊥')),
    ("celsius", ord('℃')),
    ("checkmark", ord('✓')),
    ("circledR", ord('®')),
    ("circledS", ord('Ⓢ')),
    ("clubsuit", ord('♣')),
    ("complement", ord('∁')),
    ("daleth", ord('ℸ')),
    ("degree", ord('°')),
    ("diagdown", ord('╲')),
    ("diagup", ord('╱')),
    ("diamondsuit", ord('♢')),
    ("emptyset", ord('∅')),
    ("eth", ord('ð')),
    ("exists", ord('∃')),
    ("flat", ord('♭')),
    ("forall", ord('∀')),
    ("gimel", ord('ℷ')),
    ("heartsuit", ord('♡')),
    ("infty", ord('∞')),
    ("lnot", ord('¬')),
    ("lozenge", ord('◊')),
    ("maltese", ord('✠')),
    ("measuredangle", ord('∡')),
    ("mho", ord('℧')),
    ("micro", ord('µ')),
    ("nabla", ord('∇')),
    ("natural", ord('♮')),
    ("neg", ord('¬')),
    ("nexists", ord('∄')),
    ("ohm", ord('Ω')),
    ("ordinarycolon", ord(':')),
    ("partial", ord('∂')),
    ("perthousand", ord('‰')),
    ("prime", ord('′')),
    ("sharp", ord('♯')),
    ("spadesuit", ord('♠')),
    ("sphericalangle", ord('∢')),
    ("square", ord('◻')),
    ("surd", ord('√')),
    ("top", ord('⊤')),
    ("triangle", ord('△')),
    ("triangledown", ord('▽')),
    ("varnothing", ord('∅')),
    ("vdots", ord('⋮')),
    ("wp", ord('℘')),
    ("yen", ord('¥')),
];

// Large operators. `\smallint` is an operator drawn at text size.
const LARGE_OPERATORS: Table = &[
    ("bigcap", large('⋂')),
    ("bigcup", large('⋃')),
    ("bigodot", large('⨀')),
    ("bigoplus", large('⨁')),
    ("bigotimes", large('⨂')),
    ("bigsqcup", large('⨆')),
    ("bigtimes", large('⨉')),
    ("biguplus", large('⨄')),
    ("bigvee", large('⋁')),
    ("bigwedge", large('⋀')),
    ("coprod", large('∐')),
    ("iiiint", large('⨌')),
    ("iiint", large('∭')),
    ("iint", large('∬')),
    ("int", large('∫')),
    ("intop", large('∫')),
    ("oiiint", large('∰')),
    ("oiint", large('∯')),
    ("oint", large('∮')),
    ("prod", large('∏')),
    ("smallint", sym('∫', Class::Op)),
    ("sum", large('∑')),
];

// Binary operators.
const BINARY: Table = &[
    ("Cap", bin('⋒')),
    ("Cup", bin('⋓')),
    ("amalg", bin('⨿')),
    ("ast", bin('∗')),
    ("barwedge", bin('⊼')),
    ("bigcirc", bin('◯')),
    ("bigtriangledown", bin('▽')),
    ("bigtriangleup", bin('△')),
    ("blacktriangleleft", bin('◂')),
    ("blacktriangleright", bin('▸')),
    ("boxdot", bin('⊡')),
    ("boxminus", bin('⊟')),
    ("boxplus", bin('⊞')),
    ("boxtimes", bin('⊠')),
    ("bullet", bin('∙')),
    ("cap", bin('∩')),
    ("cdot", bin('⋅')),
    ("centerdot", bin('⋅')),
    ("circ", bin('∘')),
    ("circledast", bin('⊛')),
    ("circledcirc", bin('⊚')),
    ("circleddash", bin('⊝')),
    ("cup", bin('∪')),
    ("curlyvee", bin('⋎')),
    ("curlywedge", bin('⋏')),
    ("dagger", bin('†')),
    ("ddagger", bin('‡')),
    ("diamond", bin('⋄')),
    ("div", bin('÷')),
    ("divideontimes", bin('⋇')),
    ("divsymbol", bin('÷')),
    ("dotplus", bin('∔')),
    ("doublebarwedge", bin('⩞')),
    ("doublecap", bin('⋒')),
    ("doublecup", bin('⋓')),
    ("intercal", bin('⊺')),
    ("land", bin('∧')),
    ("leftthreetimes", bin('⋋')),
    ("lor", bin('∨')),
    ("ltimes", bin('⋉')),
    ("mp", bin('∓')),
    ("odot", bin('⊙')),
    ("ominus", bin('⊖')),
    ("oplus", bin('⊕')),
    ("oslash", bin('⊘')),
    ("otimes", bin('⊗')),
    ("pm", bin('±')),
    ("rightthreetimes", bin('⋌')),
    ("rtimes", bin('⋊')),
    ("setminus", bin('∖')),
    ("smallsetminus", bin('∖')),
    ("sqcap", bin('⊓')),
    ("sqcup", bin('⊔')),
    ("star", bin('⋆')),
    ("times", bin('×')),
    ("triangleleft", bin('◃')),
    ("triangleright", bin('▹')),
    ("uplus", bin('⊎')),
    ("vartriangle", bin('△')),
    ("vee", bin('∨')),
    ("veebar", bin('⊻')),
    ("wedge", bin('∧')),
    ("wr", bin('≀')),
];

// Relations, with the mathtools colon relations. `\coloneq` (:-) and `\Coloneq` (::-) have no
// character of their own and borrow ≔ and ⩴; `\Eqqcolon` and `\Eqcolon` borrow ≕ and ∹.
const RELATIONS: Table = &[
    ("Bumpeq", rel('≎')),
    ("Coloneq", rel('⩴')),
    ("Coloneqq", rel('⩴')),
    ("Doteq", rel('≑')),
    ("Eqcolon", rel('∹')),
    ("Eqqcolon", rel('≕')),
    ("Join", rel('⋈')),
    ("Subset", rel('⋐')),
    ("Supset", rel('⋑')),
    ("Vdash", rel('⊩')),
    ("Vvdash", rel('⊪')),
    ("approx", rel('≈')),
    ("approxeq", rel('≊')),
    ("asymp", rel('≍')),
    ("backepsilon", rel('∍')),
    ("backsim", rel('∽')),
    ("backsimeq", rel('⋍')),
    ("because", rel('∵')),
    ("between", rel('≬')),
    ("bowtie", rel('⋈')),
    ("bumpeq", rel('≏')),
    ("centercolon", rel(':')),
    ("circeq", rel('≗')),
    ("coloneq", rel('≔')),
    ("coloneqq", rel('≔')),
    ("cong", rel('≅')),
    ("curlyeqprec", rel('⋞')),
    ("curlyeqsucc", rel('⋟')),
    ("dashv", rel('⊣')),
    ("dblcolon", rel('∷')),
    ("doteq", rel('≐')),
    ("doteqdot", rel('≑')),
    ("eqcirc", rel('≖')),
    ("eqcolon", rel('∹')),
    ("eqqcolon", rel('≕')),
    ("eqsim", rel('≂')),
    ("eqslantgtr", rel('⪖')),
    ("eqslantless", rel('⪕')),
    ("equiv", rel('≡')),
    ("fallingdotseq", rel('≒')),
    ("frown", rel('⌢')),
    ("ge", rel('≥')),
    ("geq", rel('≥')),
    ("geqq", rel('≧')),
    ("geqslant", rel('⩾')),
    ("gg", rel('≫')),
    ("ggg", rel('⋙')),
    ("gggtr", rel('⋙')),
    ("gt", rel('>')),
    ("gtrapprox", rel('⪆')),
    ("gtrdot", rel('⋗')),
    ("gtreqless", rel('⋛')),
    ("gtreqqless", rel('⪌')),
    ("gtrless", rel('≷')),
    ("gtrsim", rel('≳')),
    ("in", rel('∈')),
    ("le", rel('≤')),
    ("leq", rel('≤')),
    ("leqq", rel('≦')),
    ("leqslant", rel('⩽')),
    ("lessapprox", rel('⪅')),
    ("lessdot", rel('⋖')),
    ("lesseqgtr", rel('⋚')),
    ("lesseqqgtr", rel('⪋')),
    ("lessgtr", rel('≶')),
    ("lesssim", rel('≲')),
    ("lhd", rel('⊲')),
    ("ll", rel('≪')),
    ("lll", rel('⋘')),
    ("llless", rel('⋘')),
    ("lt", rel('<')),
    ("mid", rel('∣')),
    ("models", rel('⊨')),
    ("ni", rel('∋')),
    ("owns", rel('∋')),
    ("parallel", rel('∥')),
    ("perp", rel('⊥')),
    ("pitchfork", rel('⋔')),
    ("prec", rel('≺')),
    ("precapprox", rel('⪷')),
    ("preccurlyeq", rel('≼')),
    ("preceq", rel('⪯')),
    ("precsim", rel('≾')),
    ("propto", rel('∝')),
    ("rhd", rel('⊳')),
    ("risingdotseq", rel('≓')),
    ("shortmid", rel('∣')),
    ("shortparallel", rel('∥')),
    ("sim", rel('∼')),
    ("simeq", rel('≃')),
    ("smallfrown", rel('⌢')),
    ("smallsmile", rel('⌣')),
    ("smile", rel('⌣')),
    ("sqsubset", rel('⊏')),
    ("sqsubseteq", rel('⊑')),
    ("sqsupset", rel('⊐')),
    ("sqsupseteq", rel('⊒')),
    ("subset", rel('⊂')),
    ("subseteq", rel('⊆')),
    ("subseteqq", rel('⫅')),
    ("succ", rel('≻')),
    ("succapprox", rel('⪸')),
    ("succcurlyeq", rel('≽')),
    ("succeq", rel('⪰')),
    ("succsim", rel('≿')),
    ("supset", rel('⊃')),
    ("supseteq", rel('⊇')),
    ("supseteqq", rel('⫆')),
    ("therefore", rel('∴')),
    ("thickapprox", rel('≈')),
    ("thicksim", rel('∼')),
    ("trianglelefteq", rel('⊴')),
    ("triangleq", rel('≜')),
    ("trianglerighteq", rel('⊵')),
    ("unlhd", rel('⊴')),
    ("unrhd", rel('⊵')),
    ("vDash", rel('⊨')),
    ("varpropto", rel('∝')),
    ("vartriangleleft", rel('⊲')),
    ("vartriangleright", rel('⊳')),
    ("vcentcolon", rel(':')),
    ("vdash", rel('⊢')),
];

// Negated relations. `\not` is a parser command, not a symbol.
const NEGATED_RELATIONS: Table = &[
    ("gnapprox", rel('⪊')),
    ("gneq", rel('⪈')),
    ("gneqq", rel('≩')),
    ("gnsim", rel('⋧')),
    ("gvertneqq", rel('≩')),
    ("lnapprox", rel('⪉')),
    ("lneq", rel('⪇')),
    ("lneqq", rel('≨')),
    ("lnsim", rel('⋦')),
    ("lvertneqq", rel('≨')),
    ("nVDash", rel('⊯')),
    ("nVdash", rel('⊮')),
    ("ncong", rel('≇')),
    ("ne", rel('≠')),
    ("neq", rel('≠')),
    ("ngeq", rel('≱')),
    ("ngeqq", rel('≱')),
    ("ngeqslant", rel('⪈')),
    ("ngtr", rel('≯')),
    ("nleq", rel('≰')),
    ("nleqq", rel('≰')),
    ("nleqslant", rel('⪇')),
    ("nless", rel('≮')),
    ("nmid", rel('∤')),
    ("notin", rel('∉')),
    ("nparallel", rel('∦')),
    ("nprec", rel('⊀')),
    ("npreceq", rel('⋠')),
    ("nshortmid", rel('∤')),
    ("nshortparallel", rel('∦')),
    ("nsim", rel('≁')),
    ("nsubseteq", rel('⊈')),
    ("nsubseteqq", rel('⊈')),
    ("nsucc", rel('⊁')),
    ("nsucceq", rel('⋡')),
    ("nsupseteq", rel('⊉')),
    ("nsupseteqq", rel('⊉')),
    ("ntriangleleft", rel('⋪')),
    ("ntrianglelefteq", rel('⋬')),
    ("ntriangleright", rel('⋫')),
    ("ntrianglerighteq", rel('⋭')),
    ("nvDash", rel('⊭')),
    ("nvdash", rel('⊬')),
    ("precnapprox", rel('⪹')),
    ("precneqq", rel('⪵')),
    ("precnsim", rel('⋨')),
    ("subsetneq", rel('⊊')),
    ("subsetneqq", rel('⫋')),
    ("succnapprox", rel('⪺')),
    ("succneqq", rel('⪶')),
    ("succnsim", rel('⋩')),
    ("supsetneq", rel('⊋')),
    ("supsetneqq", rel('⫌')),
    ("varsubsetneq", rel('⊊')),
    ("varsubsetneqq", rel('⫋')),
    ("varsupsetneq", rel('⊋')),
    ("varsupsetneqq", rel('⫌')),
];

// Arrows: all relations.
const ARROWS: Table = &[
    ("Downarrow", rel('⇓')),
    ("Leftarrow", rel('⇐')),
    ("Leftrightarrow", rel('⇔')),
    ("Lleftarrow", rel('⇚')),
    ("Longleftarrow", rel('⟸')),
    ("Longleftrightarrow", rel('⟺')),
    ("Longrightarrow", rel('⟹')),
    ("Lsh", rel('↰')),
    ("Rightarrow", rel('⇒')),
    ("Rrightarrow", rel('⇛')),
    ("Rsh", rel('↱')),
    ("Uparrow", rel('⇑')),
    ("Updownarrow", rel('⇕')),
    ("circlearrowleft", rel('↺')),
    ("circlearrowright", rel('↻')),
    ("curvearrowleft", rel('↶')),
    ("curvearrowright", rel('↷')),
    ("dashleftarrow", rel('⇠')),
    ("dashrightarrow", rel('⇢')),
    ("downarrow", rel('↓')),
    ("downdownarrows", rel('⇊')),
    ("downharpoonleft", rel('⇃')),
    ("downharpoonright", rel('⇂')),
    ("gets", rel('←')),
    ("hookleftarrow", rel('↩')),
    ("hookrightarrow", rel('↪')),
    ("leadsto", rel('⇝')),
    ("leftarrow", rel('←')),
    ("leftarrowtail", rel('↢')),
    ("leftharpoondown", rel('↽')),
    ("leftharpoonup", rel('↼')),
    ("leftleftarrows", rel('⇇')),
    ("leftrightarrow", rel('↔')),
    ("leftrightarrows", rel('⇆')),
    ("leftrightharpoons", rel('⇋')),
    ("leftrightsquigarrow", rel('↭')),
    ("longleftarrow", rel('⟵')),
    ("longleftrightarrow", rel('⟷')),
    ("longmapsto", rel('⟼')),
    ("longrightarrow", rel('⟶')),
    ("looparrowleft", rel('↫')),
    ("looparrowright", rel('↬')),
    ("mapsto", rel('↦')),
    ("multimap", rel('⊸')),
    ("nLeftarrow", rel('⇍')),
    ("nLeftrightarrow", rel('⇎')),
    ("nRightarrow", rel('⇏')),
    ("nearrow", rel('↗')),
    ("nleftarrow", rel('↚')),
    ("nleftrightarrow", rel('↮')),
    ("nrightarrow", rel('↛')),
    ("nwarrow", rel('↖')),
    ("restriction", rel('↾')),
    ("rightarrow", rel('→')),
    ("rightarrowtail", rel('↣')),
    ("rightharpoondown", rel('⇁')),
    ("rightharpoonup", rel('⇀')),
    ("rightleftarrows", rel('⇄')),
    ("rightleftharpoons", rel('⇌')),
    ("rightrightarrows", rel('⇉')),
    ("rightsquigarrow", rel('⇝')),
    ("searrow", rel('↘')),
    ("swarrow", rel('↙')),
    ("to", rel('→')),
    ("twoheadleftarrow", rel('↞')),
    ("twoheadrightarrow", rel('↠')),
    ("uparrow", rel('↑')),
    ("updownarrow", rel('↕')),
    ("upharpoonleft", rel('↿')),
    ("upharpoonright", rel('↾')),
    ("upuparrows", rel('⇈')),
];

// Fences written without `\left` or `\right`: opening and closing ones, and the bars, which are
// ordinary.
const FENCES: Table = &[
    ("Arrowvert", ord('‖')),
    ("Vert", ord('‖')),
    ("arrowvert", ord('⏐')),
    ("bracevert", ord('⎪')),
    ("lVert", open('‖')),
    ("langle", open('⟨')),
    ("lbrace", open('{')),
    ("lbrack", open('[')),
    ("lceil", open('⌈')),
    ("lfloor", open('⌊')),
    ("lgroup", open('⟮')),
    ("llbracket", open('⟦')),
    ("llcorner", ord('⌞')),
    ("lmoustache", open('⎰')),
    ("lparen", open('(')),
    ("lrcorner", ord('⌟')),
    ("lvert", open('|')),
    ("rVert", close('‖')),
    ("rangle", close('⟩')),
    ("rbrace", close('}')),
    ("rbrack", close(']')),
    ("rceil", close('⌉')),
    ("rfloor", close('⌋')),
    ("rgroup", close('⟯')),
    ("rmoustache", close('⎱')),
    ("rparen", close(')')),
    ("rrbracket", close('⟧')),
    ("rvert", close('|')),
    ("ulcorner", ord('⌜')),
    ("urcorner", ord('⌝')),
    ("vert", ord('|')),
    ("{", open('{')),
    ("|", ord('‖')),
    ("}", close('}')),
];

// Punctuation and dots. `\dots` is `\ldots`; TeX would pick `\cdots` before an operator.
const PUNCTUATION: Table = &[
    ("cdotp", punct('⋅')),
    ("cdots", inner('⋯')),
    ("colon", punct(':')),
    ("ddots", inner('⋱')),
    ("dots", inner('…')),
    ("dotsb", inner('⋯')),
    ("dotsc", inner('…')),
    ("dotsi", inner('⋯')),
    ("dotsm", inner('⋯')),
    ("dotso", inner('…')),
    ("ldotp", punct('.')),
    ("ldots", inner('…')),
];

// Named operators: base `NamedFn` (limits beside) and `NamedOp` (limits above and below), and the
// ams additions. The space inside "lim inf" is a thin space, U+2009.
const NAMED_OPERATORS: &[(&str, (&str, bool))] = &[
    ("Pr", ("Pr", true)),
    ("arccos", ("arccos", false)),
    ("arcsin", ("arcsin", false)),
    ("arctan", ("arctan", false)),
    ("arg", ("arg", false)),
    ("cos", ("cos", false)),
    ("cosh", ("cosh", false)),
    ("cot", ("cot", false)),
    ("coth", ("coth", false)),
    ("csc", ("csc", false)),
    ("deg", ("deg", false)),
    ("det", ("det", true)),
    ("dim", ("dim", false)),
    ("exp", ("exp", false)),
    ("gcd", ("gcd", true)),
    ("hom", ("hom", false)),
    ("inf", ("inf", true)),
    ("injlim", ("inj\u{2009}lim", true)),
    ("ker", ("ker", false)),
    ("lg", ("lg", false)),
    ("lim", ("lim", true)),
    ("liminf", ("lim\u{2009}inf", true)),
    ("limsup", ("lim\u{2009}sup", true)),
    ("ln", ("ln", false)),
    ("log", ("log", false)),
    ("max", ("max", true)),
    ("min", ("min", true)),
    ("projlim", ("proj\u{2009}lim", true)),
    ("sec", ("sec", false)),
    ("sin", ("sin", false)),
    ("sinh", ("sinh", false)),
    ("sup", ("sup", true)),
    ("tan", ("tan", false)),
    ("tanh", ("tanh", false)),
    ("varinjlim", ("lim", true)),
    ("varliminf", ("lim", true)),
    ("varlimsup", ("lim", true)),
    ("varprojlim", ("lim", true)),
];

const fn over(ch: char, stretchy: bool) -> Accent {
    Accent { ch, over: true, stretchy }
}
const fn under(ch: char, stretchy: bool) -> Accent {
    Accent { ch, over: false, stretchy }
}

// Accents use the spacing forms the font draws over a base, except `\vec` and the triple and
// quadruple dots, which only exist as combining characters.
const ACCENTS: &[(&str, Accent)] = &[
    ("acute", over('´', false)),
    ("bar", over('¯', false)),
    ("breve", over('˘', false)),
    ("check", over('ˇ', false)),
    ("ddddot", over('\u{20DC}', false)),
    ("dddot", over('\u{20DB}', false)),
    ("ddot", over('¨', false)),
    ("dot", over('˙', false)),
    ("grave", over('`', false)),
    ("hat", over('ˆ', false)),
    ("mathring", over('˚', false)),
    ("overbrace", over('⏞', true)),
    ("overbracket", over('⎴', true)),
    ("overleftarrow", over('←', true)),
    ("overleftrightarrow", over('↔', true)),
    ("overparen", over('⏜', true)),
    ("overrightarrow", over('→', true)),
    ("tilde", over('˜', false)),
    ("underbrace", under('⏟', true)),
    ("underbracket", under('⎵', true)),
    ("underleftarrow", under('←', true)),
    ("underleftrightarrow", under('↔', true)),
    ("underparen", under('⏝', true)),
    ("underrightarrow", under('→', true)),
    ("utilde", under('˜', true)),
    ("vec", over('\u{20D7}', false)),
    ("widecheck", over('ˇ', true)),
    ("widehat", over('ˆ', true)),
    ("widetilde", over('˜', true)),
];

// Delimiter names. Single characters are handled in `delimiter`.
const DELIMITERS: &[(&str, char)] = &[
    ("Arrowvert", '‖'),
    ("Downarrow", '⇓'),
    ("Uparrow", '⇑'),
    ("Updownarrow", '⇕'),
    ("Vert", '‖'),
    ("\\|", '‖'),
    ("arrowvert", '⏐'),
    ("backslash", '\\'),
    ("bracevert", '⎪'),
    ("downarrow", '↓'),
    ("gt", '⟩'),
    ("lVert", '‖'),
    ("langle", '⟨'),
    ("lbrace", '{'),
    ("lbrack", '['),
    ("lceil", '⌈'),
    ("lfloor", '⌊'),
    ("lgroup", '⟮'),
    ("llbracket", '⟦'),
    ("llcorner", '⌞'),
    ("lmoustache", '⎰'),
    ("lparen", '('),
    ("lrcorner", '⌟'),
    ("lt", '⟨'),
    ("lvert", '|'),
    ("rVert", '‖'),
    ("rangle", '⟩'),
    ("rbrace", '}'),
    ("rbrack", ']'),
    ("rceil", '⌉'),
    ("rfloor", '⌋'),
    ("rgroup", '⟯'),
    ("rmoustache", '⎱'),
    ("rparen", ')'),
    ("rrbracket", '⟧'),
    ("rvert", '|'),
    ("ulcorner", '⌜'),
    ("uparrow", '↑'),
    ("updownarrow", '↕'),
    ("urcorner", '⌝'),
    ("vert", '|'),
    ("{", '{'),
    ("}", '}'),
];

// Text-mode symbols: textcomp, textmacros, gensymb and the LaTeX letters and escapes. textcomp's
// old-style figures are left out: they need a font variant, not a character.
const TEXT_SYMBOLS: &[(&str, &str)] = &[
    (" ", " "),
    ("#", "#"),
    ("$", "$"),
    ("%", "%"),
    ("&", "&"),
    ("AA", "Å"),
    ("AE", "Æ"),
    ("L", "Ł"),
    ("O", "Ø"),
    ("OE", "Œ"),
    ("P", "¶"),
    ("S", "§"),
    ("SS", "SS"),
    ("_", "_"),
    ("aa", "å"),
    ("ae", "æ"),
    ("celsius", "℃"),
    ("copyright", "©"),
    ("dag", "†"),
    ("dagger", "†"),
    ("ddag", "‡"),
    ("ddagger", "‡"),
    ("degree", "°"),
    ("dots", "…"),
    ("euro", "€"),
    ("guillemotleft", "«"),
    ("guillemotright", "»"),
    ("guilsinglleft", "‹"),
    ("guilsinglright", "›"),
    ("i", "ı"),
    ("j", "ȷ"),
    ("l", "ł"),
    ("ldots", "…"),
    ("micro", "µ"),
    ("o", "ø"),
    ("oe", "œ"),
    ("ohm", "Ω"),
    ("perthousand", "‰"),
    ("pounds", "£"),
    ("quotedblbase", "„"),
    ("quotesinglbase", "‚"),
    ("slash", "/"),
    ("ss", "ß"),
    ("textacutedbl", "˝"),
    ("textasciiacute", "´"),
    ("textasciibreve", "˘"),
    ("textasciicaron", "ˇ"),
    ("textasciicircum", "^"),
    ("textasciidieresis", "¨"),
    ("textasciigrave", "`"),
    ("textasciimacron", "¯"),
    ("textasciitilde", "~"),
    ("textasteriskcentered", "*"),
    ("textbackslash", "\\"),
    ("textbaht", "฿"),
    ("textbar", "|"),
    ("textbardbl", "‖"),
    ("textbigcircle", "◯"),
    ("textblank", "␢"),
    ("textborn", "*"),
    ("textbraceleft", "{"),
    ("textbraceright", "}"),
    ("textbrokenbar", "¦"),
    ("textbullet", "•"),
    ("textcelsius", "℃"),
    ("textcent", "¢"),
    ("textcircledP", "℗"),
    ("textcolonmonetary", "₡"),
    ("textcompwordmark", "\u{200C}"),
    ("textcopyleft", "🄯"),
    ("textcopyright", "©"),
    ("textcurrency", "¤"),
    ("textdagger", "†"),
    ("textdaggerdbl", "‡"),
    ("textdegree", "°"),
    ("textdied", "†"),
    ("textdiscount", "⁒"),
    ("textdiv", "÷"),
    ("textdivorced", "⚮"),
    ("textdollar", "$"),
    ("textdong", "₫"),
    ("textdownarrow", "↓"),
    ("textellipsis", "…"),
    ("textemdash", "—"),
    ("textendash", "–"),
    ("textestimated", "℮"),
    ("texteuro", "€"),
    ("textexclamdown", "¡"),
    ("textflorin", "ƒ"),
    ("textfractionsolidus", "⁄"),
    ("textgravedbl", "˵"),
    ("textgreater", ">"),
    ("textguarani", "₲"),
    ("textinterrobang", "‽"),
    ("textinterrobangdown", "⸘"),
    ("textlangle", "〈"),
    ("textlbrackdbl", "⟦"),
    ("textleftarrow", "←"),
    ("textless", "<"),
    ("textlira", "₤"),
    ("textlnot", "¬"),
    ("textlquill", "⁅"),
    ("textmarried", "⚭"),
    ("textmho", "℧"),
    ("textminus", "−"),
    ("textmu", "µ"),
    ("textmusicalnote", "♪"),
    ("textnaira", "₦"),
    ("textnumero", "№"),
    ("textohm", "Ω"),
    ("textonehalf", "½"),
    ("textonequarter", "¼"),
    ("textonesuperior", "¹"),
    ("textopenbullet", "◦"),
    ("textordfeminine", "ª"),
    ("textordmasculine", "º"),
    ("textparagraph", "¶"),
    ("textperiodcentered", "·"),
    ("textpertenthousand", "‱"),
    ("textperthousand", "‰"),
    ("textpeso", "₱"),
    ("textpm", "±"),
    ("textquestiondown", "¿"),
    ("textquotedbl", "\""),
    ("textquotedblleft", "“"),
    ("textquotedblright", "”"),
    ("textquoteleft", "‘"),
    ("textquoteright", "’"),
    ("textquotesingle", "'"),
    ("textrangle", "〉"),
    ("textrbrackdbl", "⟧"),
    ("textrecipe", "℞"),
    ("textreferencemark", "※"),
    ("textregistered", "®"),
    ("textrightarrow", "→"),
    ("textrquill", "⁆"),
    ("textsection", "§"),
    ("textservicemark", "℠"),
    ("textsterling", "£"),
    ("textsurd", "√"),
    ("textthreequarters", "¾"),
    ("textthreesuperior", "³"),
    ("texttildelow", "˷"),
    ("texttimes", "×"),
    ("texttrademark", "™"),
    ("texttwosuperior", "²"),
    ("textunderscore", "_"),
    ("textuparrow", "↑"),
    ("textvisiblespace", "␣"),
    ("textwon", "₩"),
    ("textyen", "¥"),
    ("{", "{"),
    ("}", "}"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_sorted<T>(table: &[(&str, T)]) {
        for pair in table.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{:?} must come before {:?}", pair[0].0, pair[1].0);
        }
    }

    #[test]
    fn tables_are_sorted_without_duplicates() {
        SYMBOL_TABLES.iter().for_each(|t| assert_sorted(t));
        assert_sorted(NAMED_OPERATORS);
        assert_sorted(ACCENTS);
        assert_sorted(DELIMITERS);
        assert_sorted(TEXT_SYMBOLS);
        let mut names: Vec<&str> = SYMBOL_TABLES.iter().flat_map(|t| t.iter().map(|e| e.0)).collect();
        names.sort_unstable();
        for pair in names.windows(2) {
            assert_ne!(pair[0], pair[1], "{:?} is in two symbol tables", pair[0]);
        }
    }

    #[test]
    fn looks_up_symbols() {
        assert_eq!(symbol("alpha"), Some(letter('α')));
        assert_eq!(symbol("varepsilon").map(|s| s.ch), Some('ε'));
        assert_eq!(symbol("epsilon").map(|s| s.ch), Some('ϵ'));
        assert_eq!(symbol("phi").map(|s| s.ch), Some('ϕ'));
        assert_eq!(symbol("varGamma"), Some(letter('Γ')));
        assert_eq!(symbol("upalpha"), Some(ord('α')));
        assert_eq!(symbol("le"), Some(rel('≤')));
        assert_eq!(symbol("sum"), Some(large('∑')));
        assert_eq!(symbol("smallint").map(|s| (s.class, s.large)), Some((Class::Op, false)));
        assert_eq!(symbol("colon").map(|s| s.class), Some(Class::Punct));
        assert_eq!(symbol("vert").map(|s| s.class), Some(Class::Ord));
        assert_eq!(symbol("mid").map(|s| s.class), Some(Class::Rel));
        assert_eq!(symbol("setminus").map(|s| s.class), Some(Class::Bin));
        assert_eq!(symbol("to"), Some(rel('→')));
        assert_eq!(symbol("ldots").map(|s| s.class), Some(Class::Inner));
        assert_eq!(symbol("langle"), Some(open('⟨')));
        assert_eq!(symbol("rVert"), Some(close('‖')));
        assert_eq!(symbol("{"), Some(open('{')));
        assert_eq!(symbol("|"), Some(ord('‖')));
        assert_eq!(symbol("degree"), Some(ord('°')));
        assert_eq!(symbol("coloneqq"), Some(rel('≔')));
        assert_eq!(symbol("not"), None);
        assert_eq!(symbol("frac"), None);
    }

    #[test]
    fn looks_up_named_operators() {
        assert_eq!(named_operator("sin"), Some(("sin", false)));
        assert_eq!(named_operator("lim"), Some(("lim", true)));
        assert_eq!(named_operator("liminf"), Some(("lim\u{2009}inf", true)));
        assert_eq!(named_operator("alpha"), None);
    }

    #[test]
    fn looks_up_accents() {
        assert_eq!(accent("hat"), Some(over('ˆ', false)));
        assert_eq!(accent("widehat"), Some(over('ˆ', true)));
        assert_eq!(accent("vec"), Some(over('\u{20D7}', false)));
        assert_eq!(accent("underbrace"), Some(under('⏟', true)));
        assert_eq!(accent("overline"), None);
    }

    #[test]
    fn looks_up_delimiters() {
        assert_eq!(delimiter("("), Some(Some('(')));
        assert_eq!(delimiter("<"), Some(Some('⟨')));
        assert_eq!(delimiter("."), Some(None));
        assert_eq!(delimiter("|"), Some(Some('|')));
        assert_eq!(delimiter("\\|"), Some(Some('‖')));
        assert_eq!(delimiter("{"), Some(Some('{')));
        assert_eq!(delimiter("langle"), Some(Some('⟨')));
        assert_eq!(delimiter("Updownarrow"), Some(Some('⇕')));
        assert_eq!(delimiter("⌈"), Some(Some('⌈')));
        assert_eq!(delimiter("x"), None);
        assert_eq!(delimiter("alpha"), None);
    }

    #[test]
    fn looks_up_text_symbols_and_accents() {
        assert_eq!(text_symbol("textbackslash"), Some("\\"));
        assert_eq!(text_symbol("ss"), Some("ß"));
        assert_eq!(text_symbol("%"), Some("%"));
        assert_eq!(text_symbol("textohm"), Some("Ω"));
        assert_eq!(text_symbol("alpha"), None);
        assert_eq!(text_accent("'"), Some('\u{301}'));
        assert_eq!(text_accent("v"), Some('\u{30C}'));
        assert_eq!(text_accent("x"), None);
    }
}

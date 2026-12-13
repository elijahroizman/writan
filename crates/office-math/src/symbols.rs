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
    find(SYMBOLS, name)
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

/// Every math-mode control word, sorted by name for a single binary search.
const SYMBOLS: &[(&str, Symbol)] = &[
    ("#", ord('#')),
    ("$", ord('$')),
    ("%", ord('%')),
    ("&", ord('&')),
    ("And", ord('&')),
    ("Arrowvert", ord('‖')),
    ("Bbbk", ord('𝕜')),
    ("Box", ord('◻')),
    ("Bumpeq", rel('≎')),
    ("Cap", bin('⋒')),
    ("Coloneq", rel('⩴')),
    ("Coloneqq", rel('⩴')),
    ("Cup", bin('⋓')),
    ("Delta", letter('Δ')),
    ("Diamond", ord('◊')),
    ("Doteq", rel('≑')),
    ("Downarrow", rel('⇓')),
    ("Eqcolon", rel('∹')),
    ("Eqqcolon", rel('≕')),
    ("Finv", ord('Ⅎ')),
    ("Game", ord('⅁')),
    ("Gamma", letter('Γ')),
    ("Im", ord('ℑ')),
    ("Join", rel('⋈')),
    ("Lambda", letter('Λ')),
    ("Leftarrow", rel('⇐')),
    ("Leftrightarrow", rel('⇔')),
    ("Lleftarrow", rel('⇚')),
    ("Longleftarrow", rel('⟸')),
    ("Longleftrightarrow", rel('⟺')),
    ("Longrightarrow", rel('⟹')),
    ("Lsh", rel('↰')),
    ("Omega", letter('Ω')),
    ("Phi", letter('Φ')),
    ("Pi", letter('Π')),
    ("Psi", letter('Ψ')),
    ("Re", ord('ℜ')),
    ("Rightarrow", rel('⇒')),
    ("Rrightarrow", rel('⇛')),
    ("Rsh", rel('↱')),
    ("S", ord('§')),
    ("Sigma", letter('Σ')),
    ("Subset", rel('⋐')),
    ("Supset", rel('⋑')),
    ("Theta", letter('Θ')),
    ("Uparrow", rel('⇑')),
    ("Updelta", ord('Δ')),
    ("Updownarrow", rel('⇕')),
    ("Upgamma", ord('Γ')),
    ("Uplambda", ord('Λ')),
    ("Upomega", ord('Ω')),
    ("Upphi", ord('Φ')),
    ("Uppi", ord('Π')),
    ("Uppsi", ord('Ψ')),
    ("Upsigma", ord('Σ')),
    ("Upsilon", letter('Υ')),
    ("Uptheta", ord('Θ')),
    ("Upupsilon", ord('Υ')),
    ("Upxi", ord('Ξ')),
    ("Vdash", rel('⊩')),
    ("Vert", ord('‖')),
    ("Vvdash", rel('⊪')),
    ("Xi", letter('Ξ')),
    ("_", ord('_')),
    ("aleph", ord('ℵ')),
    ("alpha", letter('α')),
    ("amalg", bin('⨿')),
    ("angle", ord('∠')),
    ("approx", rel('≈')),
    ("approxeq", rel('≊')),
    ("arrowvert", ord('⏐')),
    ("ast", bin('∗')),
    ("asymp", rel('≍')),
    ("backepsilon", rel('∍')),
    ("backprime", ord('‵')),
    ("backsim", rel('∽')),
    ("backsimeq", rel('⋍')),
    ("backslash", ord('\\')),
    ("barwedge", bin('⊼')),
    ("because", rel('∵')),
    ("beta", letter('β')),
    ("beth", ord('ℶ')),
    ("between", rel('≬')),
    ("bigcap", large('⋂')),
    ("bigcirc", bin('◯')),
    ("bigcup", large('⋃')),
    ("bigodot", large('⨀')),
    ("bigoplus", large('⨁')),
    ("bigotimes", large('⨂')),
    ("bigsqcup", large('⨆')),
    ("bigstar", ord('★')),
    ("bigtimes", large('⨉')),
    ("bigtriangledown", bin('▽')),
    ("bigtriangleup", bin('△')),
    ("biguplus", large('⨄')),
    ("bigvee", large('⋁')),
    ("bigwedge", large('⋀')),
    ("blacklozenge", ord('⧫')),
    ("blacksquare", ord('◼')),
    ("blacktriangle", ord('▴')),
    ("blacktriangledown", ord('▾')),
    ("blacktriangleleft", bin('◂')),
    ("blacktriangleright", bin('▸')),
    ("bot", ord('⊥')),
    ("bowtie", rel('⋈')),
    ("boxdot", bin('⊡')),
    ("boxminus", bin('⊟')),
    ("boxplus", bin('⊞')),
    ("boxtimes", bin('⊠')),
    ("bracevert", ord('⎪')),
    ("bullet", bin('∙')),
    ("bumpeq", rel('≏')),
    ("cap", bin('∩')),
    ("cdot", bin('⋅')),
    ("cdotp", punct('⋅')),
    ("cdots", inner('⋯')),
    ("celsius", ord('℃')),
    ("centercolon", rel(':')),
    ("centerdot", bin('⋅')),
    ("checkmark", ord('✓')),
    ("chi", letter('χ')),
    ("circ", bin('∘')),
    ("circeq", rel('≗')),
    ("circlearrowleft", rel('↺')),
    ("circlearrowright", rel('↻')),
    ("circledR", ord('®')),
    ("circledS", ord('Ⓢ')),
    ("circledast", bin('⊛')),
    ("circledcirc", bin('⊚')),
    ("circleddash", bin('⊝')),
    ("clubsuit", ord('♣')),
    ("colon", punct(':')),
    ("coloneq", rel('≔')),
    ("coloneqq", rel('≔')),
    ("complement", ord('∁')),
    ("cong", rel('≅')),
    ("coprod", large('∐')),
    ("cup", bin('∪')),
    ("curlyeqprec", rel('⋞')),
    ("curlyeqsucc", rel('⋟')),
    ("curlyvee", bin('⋎')),
    ("curlywedge", bin('⋏')),
    ("curvearrowleft", rel('↶')),
    ("curvearrowright", rel('↷')),
    ("dagger", bin('†')),
    ("daleth", ord('ℸ')),
    ("dashleftarrow", rel('⇠')),
    ("dashrightarrow", rel('⇢')),
    ("dashv", rel('⊣')),
    ("dblcolon", rel('∷')),
    ("ddagger", bin('‡')),
    ("ddots", inner('⋱')),
    ("degree", ord('°')),
    ("delta", letter('δ')),
    ("diagdown", ord('╲')),
    ("diagup", ord('╱')),
    ("diamond", bin('⋄')),
    ("diamondsuit", ord('♢')),
    ("digamma", letter('ϝ')),
    ("div", bin('÷')),
    ("divideontimes", bin('⋇')),
    ("divsymbol", bin('÷')),
    ("doteq", rel('≐')),
    ("doteqdot", rel('≑')),
    ("dotplus", bin('∔')),
    ("dots", inner('…')),
    ("dotsb", inner('⋯')),
    ("dotsc", inner('…')),
    ("dotsi", inner('⋯')),
    ("dotsm", inner('⋯')),
    ("dotso", inner('…')),
    ("doublebarwedge", bin('⩞')),
    ("doublecap", bin('⋒')),
    ("doublecup", bin('⋓')),
    ("downarrow", rel('↓')),
    ("downdownarrows", rel('⇊')),
    ("downharpoonleft", rel('⇃')),
    ("downharpoonright", rel('⇂')),
    ("ell", letter('ℓ')),
    ("emptyset", ord('∅')),
    ("epsilon", letter('ϵ')),
    ("eqcirc", rel('≖')),
    ("eqcolon", rel('∹')),
    ("eqqcolon", rel('≕')),
    ("eqsim", rel('≂')),
    ("eqslantgtr", rel('⪖')),
    ("eqslantless", rel('⪕')),
    ("equiv", rel('≡')),
    ("eta", letter('η')),
    ("eth", ord('ð')),
    ("exists", ord('∃')),
    ("fallingdotseq", rel('≒')),
    ("flat", ord('♭')),
    ("forall", ord('∀')),
    ("frown", rel('⌢')),
    ("gamma", letter('γ')),
    ("ge", rel('≥')),
    ("geq", rel('≥')),
    ("geqq", rel('≧')),
    ("geqslant", rel('⩾')),
    ("gets", rel('←')),
    ("gg", rel('≫')),
    ("ggg", rel('⋙')),
    ("gggtr", rel('⋙')),
    ("gimel", ord('ℷ')),
    ("gnapprox", rel('⪊')),
    ("gneq", rel('⪈')),
    ("gneqq", rel('≩')),
    ("gnsim", rel('⋧')),
    ("gt", rel('>')),
    ("gtrapprox", rel('⪆')),
    ("gtrdot", rel('⋗')),
    ("gtreqless", rel('⋛')),
    ("gtreqqless", rel('⪌')),
    ("gtrless", rel('≷')),
    ("gtrsim", rel('≳')),
    ("gvertneqq", rel('≩')),
    ("hbar", letter('ℏ')),
    ("heartsuit", ord('♡')),
    ("hookleftarrow", rel('↩')),
    ("hookrightarrow", rel('↪')),
    ("hslash", letter('ℏ')),
    ("iiiint", large('⨌')),
    ("iiint", large('∭')),
    ("iint", large('∬')),
    ("imath", letter('ı')),
    ("in", rel('∈')),
    ("infty", ord('∞')),
    ("int", large('∫')),
    ("intercal", bin('⊺')),
    ("intop", large('∫')),
    ("iota", letter('ι')),
    ("jmath", letter('ȷ')),
    ("kappa", letter('κ')),
    ("lVert", open('‖')),
    ("lambda", letter('λ')),
    ("land", bin('∧')),
    ("langle", open('⟨')),
    ("lbrace", open('{')),
    ("lbrack", open('[')),
    ("lceil", open('⌈')),
    ("ldotp", punct('.')),
    ("ldots", inner('…')),
    ("le", rel('≤')),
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
    ("leftthreetimes", bin('⋋')),
    ("leq", rel('≤')),
    ("leqq", rel('≦')),
    ("leqslant", rel('⩽')),
    ("lessapprox", rel('⪅')),
    ("lessdot", rel('⋖')),
    ("lesseqgtr", rel('⋚')),
    ("lesseqqgtr", rel('⪋')),
    ("lessgtr", rel('≶')),
    ("lesssim", rel('≲')),
    ("lfloor", open('⌊')),
    ("lgroup", open('⟮')),
    ("lhd", rel('⊲')),
    ("ll", rel('≪')),
    ("llbracket", open('⟦')),
    ("llcorner", ord('⌞')),
    ("lll", rel('⋘')),
    ("llless", rel('⋘')),
    ("lmoustache", open('⎰')),
    ("lnapprox", rel('⪉')),
    ("lneq", rel('⪇')),
    ("lneqq", rel('≨')),
    ("lnot", ord('¬')),
    ("lnsim", rel('⋦')),
    ("longleftarrow", rel('⟵')),
    ("longleftrightarrow", rel('⟷')),
    ("longmapsto", rel('⟼')),
    ("longrightarrow", rel('⟶')),
    ("looparrowleft", rel('↫')),
    ("looparrowright", rel('↬')),
    ("lor", bin('∨')),
    ("lozenge", ord('◊')),
    ("lparen", open('(')),
    ("lrcorner", ord('⌟')),
    ("lt", rel('<')),
    ("ltimes", bin('⋉')),
    ("lvert", open('|')),
    ("lvertneqq", rel('≨')),
    ("maltese", ord('✠')),
    ("mapsto", rel('↦')),
    ("measuredangle", ord('∡')),
    ("mho", ord('℧')),
    ("micro", ord('µ')),
    ("mid", rel('∣')),
    ("models", rel('⊨')),
    ("mp", bin('∓')),
    ("mu", letter('μ')),
    ("multimap", rel('⊸')),
    ("nLeftarrow", rel('⇍')),
    ("nLeftrightarrow", rel('⇎')),
    ("nRightarrow", rel('⇏')),
    ("nVDash", rel('⊯')),
    ("nVdash", rel('⊮')),
    ("nabla", ord('∇')),
    ("natural", ord('♮')),
    ("ncong", rel('≇')),
    ("ne", rel('≠')),
    ("nearrow", rel('↗')),
    ("neg", ord('¬')),
    ("neq", rel('≠')),
    ("nexists", ord('∄')),
    ("ngeq", rel('≱')),
    ("ngeqq", rel('≱')),
    ("ngeqslant", rel('⪈')),
    ("ngtr", rel('≯')),
    ("ni", rel('∋')),
    ("nleftarrow", rel('↚')),
    ("nleftrightarrow", rel('↮')),
    ("nleq", rel('≰')),
    ("nleqq", rel('≰')),
    ("nleqslant", rel('⪇')),
    ("nless", rel('≮')),
    ("nmid", rel('∤')),
    ("notin", rel('∉')),
    ("nparallel", rel('∦')),
    ("nprec", rel('⊀')),
    ("npreceq", rel('⋠')),
    ("nrightarrow", rel('↛')),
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
    ("nu", letter('ν')),
    ("nvDash", rel('⊭')),
    ("nvdash", rel('⊬')),
    ("nwarrow", rel('↖')),
    ("odot", bin('⊙')),
    ("ohm", ord('Ω')),
    ("oiiint", large('∰')),
    ("oiint", large('∯')),
    ("oint", large('∮')),
    ("omega", letter('ω')),
    ("omicron", letter('ο')),
    ("ominus", bin('⊖')),
    ("oplus", bin('⊕')),
    ("ordinarycolon", ord(':')),
    ("oslash", bin('⊘')),
    ("otimes", bin('⊗')),
    ("owns", rel('∋')),
    ("parallel", rel('∥')),
    ("partial", ord('∂')),
    ("perp", rel('⊥')),
    ("perthousand", ord('‰')),
    ("phi", letter('ϕ')),
    ("pi", letter('π')),
    ("pitchfork", rel('⋔')),
    ("pm", bin('±')),
    ("prec", rel('≺')),
    ("precapprox", rel('⪷')),
    ("preccurlyeq", rel('≼')),
    ("preceq", rel('⪯')),
    ("precnapprox", rel('⪹')),
    ("precneqq", rel('⪵')),
    ("precnsim", rel('⋨')),
    ("precsim", rel('≾')),
    ("prime", ord('′')),
    ("prod", large('∏')),
    ("propto", rel('∝')),
    ("psi", letter('ψ')),
    ("rVert", close('‖')),
    ("rangle", close('⟩')),
    ("rbrace", close('}')),
    ("rbrack", close(']')),
    ("rceil", close('⌉')),
    ("restriction", rel('↾')),
    ("rfloor", close('⌋')),
    ("rgroup", close('⟯')),
    ("rhd", rel('⊳')),
    ("rho", letter('ρ')),
    ("rightarrow", rel('→')),
    ("rightarrowtail", rel('↣')),
    ("rightharpoondown", rel('⇁')),
    ("rightharpoonup", rel('⇀')),
    ("rightleftarrows", rel('⇄')),
    ("rightleftharpoons", rel('⇌')),
    ("rightrightarrows", rel('⇉')),
    ("rightsquigarrow", rel('⇝')),
    ("rightthreetimes", bin('⋌')),
    ("risingdotseq", rel('≓')),
    ("rmoustache", close('⎱')),
    ("rparen", close(')')),
    ("rrbracket", close('⟧')),
    ("rtimes", bin('⋊')),
    ("rvert", close('|')),
    ("searrow", rel('↘')),
    ("setminus", bin('∖')),
    ("sharp", ord('♯')),
    ("shortmid", rel('∣')),
    ("shortparallel", rel('∥')),
    ("sigma", letter('σ')),
    ("sim", rel('∼')),
    ("simeq", rel('≃')),
    ("smallfrown", rel('⌢')),
    ("smallint", sym('∫', Class::Op)),
    ("smallsetminus", bin('∖')),
    ("smallsmile", rel('⌣')),
    ("smile", rel('⌣')),
    ("spadesuit", ord('♠')),
    ("sphericalangle", ord('∢')),
    ("sqcap", bin('⊓')),
    ("sqcup", bin('⊔')),
    ("sqsubset", rel('⊏')),
    ("sqsubseteq", rel('⊑')),
    ("sqsupset", rel('⊐')),
    ("sqsupseteq", rel('⊒')),
    ("square", ord('◻')),
    ("star", bin('⋆')),
    ("subset", rel('⊂')),
    ("subseteq", rel('⊆')),
    ("subseteqq", rel('⫅')),
    ("subsetneq", rel('⊊')),
    ("subsetneqq", rel('⫋')),
    ("succ", rel('≻')),
    ("succapprox", rel('⪸')),
    ("succcurlyeq", rel('≽')),
    ("succeq", rel('⪰')),
    ("succnapprox", rel('⪺')),
    ("succneqq", rel('⪶')),
    ("succnsim", rel('⋩')),
    ("succsim", rel('≿')),
    ("sum", large('∑')),
    ("supset", rel('⊃')),
    ("supseteq", rel('⊇')),
    ("supseteqq", rel('⫆')),
    ("supsetneq", rel('⊋')),
    ("supsetneqq", rel('⫌')),
    ("surd", ord('√')),
    ("swarrow", rel('↙')),
    ("tau", letter('τ')),
    ("therefore", rel('∴')),
    ("theta", letter('θ')),
    ("thickapprox", rel('≈')),
    ("thicksim", rel('∼')),
    ("times", bin('×')),
    ("to", rel('→')),
    ("top", ord('⊤')),
    ("triangle", ord('△')),
    ("triangledown", ord('▽')),
    ("triangleleft", bin('◃')),
    ("trianglelefteq", rel('⊴')),
    ("triangleq", rel('≜')),
    ("triangleright", bin('▹')),
    ("trianglerighteq", rel('⊵')),
    ("twoheadleftarrow", rel('↞')),
    ("twoheadrightarrow", rel('↠')),
    ("ulcorner", ord('⌜')),
    ("unlhd", rel('⊴')),
    ("unrhd", rel('⊵')),
    ("upalpha", ord('α')),
    ("uparrow", rel('↑')),
    ("upbeta", ord('β')),
    ("upchi", ord('χ')),
    ("updelta", ord('δ')),
    ("updownarrow", rel('↕')),
    ("upepsilon", ord('ϵ')),
    ("upeta", ord('η')),
    ("upgamma", ord('γ')),
    ("upharpoonleft", rel('↿')),
    ("upharpoonright", rel('↾')),
    ("upiota", ord('ι')),
    ("upkappa", ord('κ')),
    ("uplambda", ord('λ')),
    ("uplus", bin('⊎')),
    ("upmu", ord('μ')),
    ("upnu", ord('ν')),
    ("upomega", ord('ω')),
    ("upomicron", ord('ο')),
    ("upphi", ord('ϕ')),
    ("uppi", ord('π')),
    ("uppsi", ord('ψ')),
    ("uprho", ord('ρ')),
    ("upsigma", ord('σ')),
    ("upsilon", letter('υ')),
    ("uptau", ord('τ')),
    ("uptheta", ord('θ')),
    ("upuparrows", rel('⇈')),
    ("upupsilon", ord('υ')),
    ("upvarepsilon", ord('ε')),
    ("upvarphi", ord('φ')),
    ("upvarpi", ord('ϖ')),
    ("upvarrho", ord('ϱ')),
    ("upvarsigma", ord('ς')),
    ("upvartheta", ord('ϑ')),
    ("upxi", ord('ξ')),
    ("upzeta", ord('ζ')),
    ("urcorner", ord('⌝')),
    ("vDash", rel('⊨')),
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
    ("varnothing", ord('∅')),
    ("varphi", letter('φ')),
    ("varpi", letter('ϖ')),
    ("varpropto", rel('∝')),
    ("varrho", letter('ϱ')),
    ("varsigma", letter('ς')),
    ("varsubsetneq", rel('⊊')),
    ("varsubsetneqq", rel('⫋')),
    ("varsupsetneq", rel('⊋')),
    ("varsupsetneqq", rel('⫌')),
    ("vartheta", letter('ϑ')),
    ("vartriangle", bin('△')),
    ("vartriangleleft", rel('⊲')),
    ("vartriangleright", rel('⊳')),
    ("vcentcolon", rel(':')),
    ("vdash", rel('⊢')),
    ("vdots", ord('⋮')),
    ("vee", bin('∨')),
    ("veebar", bin('⊻')),
    ("vert", ord('|')),
    ("wedge", bin('∧')),
    ("wp", ord('℘')),
    ("wr", bin('≀')),
    ("xi", letter('ξ')),
    ("yen", ord('¥')),
    ("zeta", letter('ζ')),
    ("{", open('{')),
    ("|", ord('‖')),
    ("}", close('}')),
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
        assert_sorted(SYMBOLS);
        assert_sorted(NAMED_OPERATORS);
        assert_sorted(ACCENTS);
        assert_sorted(DELIMITERS);
        assert_sorted(TEXT_SYMBOLS);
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

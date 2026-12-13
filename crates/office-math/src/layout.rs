//! Lays out the math tree with the font's MATH table, the way TeX does (The TeXbook, appendix G)
//! with OpenType's constants in place of TeX's font parameters, as MathML Core describes.
//!
//! Lengths are pixels. A box's origin is the left end of its baseline, with y growing down.

use crate::font::{MathFont, Stretched};
use crate::node::*;
use crate::omml::to_alphanumeric;

/// What's drawn: glyphs from the math font, filled rectangles, and lines.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    /// A glyph with its origin at (`x`, `y`), `scale` pixels per font unit.
    Glyph { x: f64, y: f64, gid: u16, scale: f64, color: Option<u32> },
    /// A filled rectangle with its top left at (`x`, `y`).
    Rect { x: f64, y: f64, w: f64, h: f64, color: Option<u32> },
    /// A straight line `width` thick.
    Line { x1: f64, y1: f64, x2: f64, y2: f64, width: f64, color: Option<u32> },
    /// An ellipse's outline `width` thick.
    Ellipse { cx: f64, cy: f64, rx: f64, ry: f64, width: f64, color: Option<u32> },
}

impl Prim {
    fn shift(&mut self, dx: f64, dy: f64) {
        match self {
            Prim::Glyph { x, y, .. } | Prim::Rect { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Prim::Line { x1, y1, x2, y2, .. } => {
                *x1 += dx;
                *x2 += dx;
                *y1 += dy;
                *y2 += dy;
            }
            Prim::Ellipse { cx, cy, .. } => {
                *cx += dx;
                *cy += dy;
            }
        }
    }
}

/// A laid-out equation: `width` wide, reaching `ascent` above its baseline and `descent` below.
/// `ink` is what the drawing covers (left, top, right, bottom), which can stick out of the box.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
    pub ink: [f64; 4],
    pub prims: Vec<Prim>,
}

#[derive(Clone, Debug, Default)]
struct MBox {
    w: f64,
    h: f64,
    d: f64,
    /// The italic correction of a box that is one glyph.
    italic: f64,
    /// Where an accent goes on a box that is one glyph, from its left.
    accent: Option<f64>,
    /// The glyph, when the box is one character, and whether it's a large shape.
    glyph: Option<(u16, bool)>,
    items: Vec<Prim>,
}

impl MBox {
    fn space(w: f64) -> MBox {
        MBox { w, ..MBox::default() }
    }

    /// Adds `other`'s drawing at (`dx`, `dy`).
    fn put(&mut self, other: MBox, dx: f64, dy: f64) {
        let mut items = other.items;
        for p in &mut items {
            p.shift(dx, dy);
        }
        self.items.extend(items);
    }

    fn plain(self) -> MBox {
        MBox { italic: 0.0, accent: None, glyph: None, ..self }
    }
}

#[derive(Copy, Clone)]
struct Ctx<'a> {
    f: &'a MathFont,
    style: MathStyle,
    cramped: bool,
    /// The text-style size in pixels.
    size: f64,
    color: Option<u32>,
}

impl Ctx<'_> {
    /// An em in pixels at this style.
    fn em(&self) -> f64 {
        self.size
            * match self.style {
                MathStyle::Display | MathStyle::Text => 1.0,
                MathStyle::Script => self.f.c.script_scale,
                MathStyle::ScriptScript => self.f.c.script_script_scale,
            }
    }

    /// Pixels per font unit at this style.
    fn u(&self) -> f64 {
        self.em() / self.f.upem
    }

    /// A font constant in pixels at this style.
    fn k(&self, v: f64) -> f64 {
        v * self.u()
    }

    fn display(&self) -> bool {
        self.style == MathStyle::Display
    }

    fn with_style(&self, style: MathStyle, cramped: bool) -> Self {
        Ctx { style, cramped, ..*self }
    }

    fn sup(&self) -> Self {
        let s = if self.style <= MathStyle::Text { MathStyle::Script } else { MathStyle::ScriptScript };
        self.with_style(s, self.cramped)
    }

    fn sub(&self) -> Self {
        Ctx { cramped: true, ..self.sup() }
    }

    fn num(&self) -> Self {
        let s = match self.style {
            MathStyle::Display => MathStyle::Text,
            MathStyle::Text => MathStyle::Script,
            _ => MathStyle::ScriptScript,
        };
        self.with_style(s, self.cramped)
    }

    fn den(&self) -> Self {
        Ctx { cramped: true, ..self.num() }
    }

    fn axis(&self) -> f64 {
        self.k(self.f.c.axis_height)
    }
}

/// Lays out an equation at `size` pixels per em, or `None` before the font is given.
pub fn layout(math: &Math, size: f64) -> Option<Layout> {
    let f = crate::font::font()?;
    let ctx = Ctx { f, style: if math.display { MathStyle::Display } else { MathStyle::Text }, cramped: false, size, color: None };
    let mut b = node(&math.root, ctx);
    if let Some(tag) = &math.tag {
        let t = row(
            &[Node::Tok(Token::op("(", Class::Open)), tag.clone(), Node::Tok(Token::op(")", Class::Close))],
            ctx.with_style(MathStyle::Text, false),
        );
        let x = b.w + 2.0 * size;
        b.h = b.h.max(t.h);
        b.d = b.d.max(t.d);
        b.w = x + t.w;
        b.put(t, x, 0.0);
    }
    let ink = ink(f, &b.items).unwrap_or([0.0, -b.h, b.w, b.d]);
    Some(Layout { width: b.w, ascent: b.h.max(0.0), descent: b.d.max(0.0), ink, prims: b.items })
}

/// The extent of a drawing: (left, top, right, bottom).
fn ink(f: &MathFont, prims: &[Prim]) -> Option<[f64; 4]> {
    let mut r: Option<[f64; 4]> = None;
    let mut add = |x0: f64, y0: f64, x1: f64, y1: f64| {
        let b = r.get_or_insert([x0, y0, x1, y1]);
        b[0] = b[0].min(x0);
        b[1] = b[1].min(y0);
        b[2] = b[2].max(x1);
        b[3] = b[3].max(y1);
    };
    for p in prims {
        match *p {
            Prim::Glyph { x, y, gid, scale, .. } => {
                let i = f.ink(gid);
                if i.x_max > i.x_min {
                    add(x + i.x_min * scale, y - i.y_max * scale, x + i.x_max * scale, y - i.y_min * scale);
                }
            }
            Prim::Rect { x, y, w, h, .. } => add(x, y, x + w, y + h),
            Prim::Line { x1, y1, x2, y2, width, .. } => add(x1.min(x2) - width, y1.min(y2) - width, x1.max(x2) + width, y1.max(y2) + width),
            Prim::Ellipse { cx, cy, rx, ry, width, .. } => add(cx - rx - width, cy - ry - width, cx + rx + width, cy + ry + width),
        }
    }
    r
}

fn node(n: &Node, ctx: Ctx) -> MBox {
    match n {
        Node::Row(v) => row(v, ctx),
        Node::Tok(t) => token(t, ctx),
        Node::Space(em) => MBox::space(em * ctx.em()),
        Node::Frac { num, den, rule, style, open, close } => fraction(num, den, *rule, *style, *open, *close, ctx),
        Node::Root { body, index } => radical(body, index.as_deref(), ctx),
        Node::Scripts { base, sub, sup, limits } => scripts(base, sub.as_deref(), sup.as_deref(), *limits, ctx),
        Node::PreScripts { base, sub, sup } => prescripts(base, sub.as_deref(), sup.as_deref(), ctx),
        Node::UnderOver { base, under, over } => {
            let b = node(base, ctx);
            limits_box(b, under.as_deref().map(|u| node(u, ctx.sub())), over.as_deref().map(|o| node(o, ctx.sup())), ctx)
        }
        Node::Accent { base, accent, over, stretchy } => accent_box(base, *accent, *over, *stretchy, ctx),
        Node::Bar { base, over } => bar(base, *over, ctx),
        Node::Fenced { open, close, parts, seps } => fenced(*open, *close, parts, seps, ctx),
        Node::BigDelim { delim, size, .. } => {
            let total = [1.2, 1.8, 2.4, 3.0][(*size).clamp(1, 4) as usize - 1] * ctx.size;
            delimiter(Some(*delim), total, ctx)
        }
        Node::XArrow { arrow, over, under } => xarrow(*arrow, over.as_deref(), under.as_deref(), ctx),
        Node::Class { body, .. } => node(body, ctx),
        Node::Table { rows, kind, align, col_lines, row_lines, tags, open, close, row_gap } => {
            table(rows, *kind, align, col_lines, row_lines, tags, *open, *close, *row_gap, ctx)
        }
        Node::Style { style, color, scale, body } => {
            let mut c = ctx;
            if let Some(s) = style {
                c.style = *s;
            }
            if color.is_some() {
                c.color = *color;
            }
            if let Some(s) = scale {
                c.size *= s;
            }
            node(body, c)
        }
        Node::Phantom { body, width, height } => {
            let b = node(body, ctx);
            MBox {
                w: if *width { b.w } else { 0.0 },
                h: if *height { b.h } else { 0.0 },
                d: if *height { b.d } else { 0.0 },
                ..MBox::default()
            }
        }
        Node::Smash { body, top, bottom } => {
            let mut b = node(body, ctx).plain();
            if *top {
                b.h = 0.0;
            }
            if *bottom {
                b.d = 0.0;
            }
            b
        }
        Node::Lap { body, align } => {
            let b = node(body, ctx);
            let dx = match align {
                ColAlign::Left => -b.w,
                ColAlign::Center => -b.w / 2.0,
                ColAlign::Right => 0.0,
            };
            let mut out = MBox { h: b.h, d: b.d, ..MBox::default() };
            out.put(b, dx, 0.0);
            out
        }
        Node::Raise { body, by } => {
            let b = node(body, ctx);
            let s = by * ctx.em();
            let mut out = MBox { w: b.w, h: b.h + s, d: b.d - s, ..MBox::default() };
            out.put(b, 0.0, -s);
            out
        }
        Node::Enclose { body, notations, color, background, pad, label } => {
            enclose(body, notations, *color, *background, *pad, label.as_deref(), ctx)
        }
        Node::Error(s) => {
            let c = Ctx { color: Some(0xCC0000), ..ctx };
            token(&Token::text(s.clone(), Variant::Normal), c)
        }
    }
}

// ---- rows and spacing ----

/// Space between two atoms in mu (eighteenths of an em), from TeX's table: 1 thin, 2 medium,
/// 3 thick; negative values only apply in display and text style.
fn spacing(left: Class, right: Class) -> i8 {
    use Class::*;
    let col = |c: Class| match c {
        Ord => 0,
        Op => 1,
        Bin => 2,
        Rel => 3,
        Open => 4,
        Close => 5,
        Punct => 6,
        Inner => 7,
    };
    const T: [[i8; 8]; 8] = [
        [0, 1, -2, -3, 0, 0, 0, -1],
        [1, 1, 0, -3, 0, 0, 0, -1],
        [-2, -2, 0, 0, -2, 0, 0, -2],
        [-3, -3, 0, 0, -3, 0, 0, -3],
        [0, 0, 0, 0, 0, 0, 0, 0],
        [0, 1, -2, -3, 0, 0, 0, -1],
        [-1, -1, 0, -1, -1, -1, -1, -1],
        [-1, 1, -2, -3, -1, 0, -1, -1],
    ];
    T[col(left)][col(right)]
}

fn row(nodes: &[Node], ctx: Ctx) -> MBox {
    // Classes, with TeX's rule that a binary operator with nothing to join is ordinary.
    let mut classes: Vec<Option<Class>> = nodes.iter().map(|n| if matches!(n, Node::Space(_)) { None } else { Some(n.class()) }).collect();
    let mut prev: Option<usize> = None;
    for i in 0..classes.len() {
        let Some(c) = classes[i] else { continue };
        if c == Class::Bin
            && prev.is_none_or(|p| matches!(classes[p], Some(Class::Bin | Class::Op | Class::Rel | Class::Open | Class::Punct)))
        {
            classes[i] = Some(Class::Ord);
        }
        if matches!(c, Class::Rel | Class::Close | Class::Punct) {
            if let Some(p) = prev.filter(|p| classes[*p] == Some(Class::Bin)) {
                classes[p] = Some(Class::Ord);
            }
        }
        prev = Some(i);
    }
    if let Some(p) = prev.filter(|p| classes[*p] == Some(Class::Bin)) {
        classes[p] = Some(Class::Ord);
    }

    let mu = ctx.em() / 18.0;
    let tight = ctx.style >= MathStyle::Script;
    let mut out = MBox::default();
    let mut last: Option<Class> = None;
    let mut only: Option<MBox> = None;
    let mut count = 0;
    for (n, class) in nodes.iter().zip(&classes) {
        let mut b = node(n, ctx);
        if let (Some(l), Some(r)) = (last, class) {
            let s = spacing(l, *r);
            if s > 0 || (s < 0 && !tight) {
                out.w += [0.0, 3.0, 4.0, 5.0][s.unsigned_abs() as usize] * mu;
            }
        }
        // A letter in math italic leans past its box; TeX adds its italic correction.
        if let Node::Tok(t) = n {
            if t.kind != TokKind::Operator
                && matches!(t.variant, Variant::Italic | Variant::BoldItalic | Variant::SansItalic | Variant::SansBoldItalic)
            {
                b.w += b.italic;
            }
        }
        out.h = out.h.max(b.h);
        out.d = out.d.max(b.d);
        let x = out.w;
        out.w += b.w;
        if class.is_some() {
            last = *class;
            count += 1;
        }
        if nodes.len() == 1 {
            only = Some(MBox { items: Vec::new(), ..b.clone() });
        }
        out.put(b, x, 0.0);
    }
    // One atom keeps what scripts and accents need to know about it.
    if let (Some(o), 1) = (only, count) {
        out.italic = o.italic;
        out.accent = o.accent;
        out.glyph = o.glyph;
    }
    out
}

// ---- glyphs ----

fn glyph_box(gid: u16, ctx: Ctx, scale: f64) -> MBox {
    let f = ctx.f;
    let ink = f.ink(gid);
    MBox {
        w: f.advance(gid) * scale,
        h: ink.y_max.max(0.0) * scale,
        d: (-ink.y_min).max(0.0) * scale,
        italic: f.italic_correction(gid) * scale,
        accent: f.top_accent(gid).map(|a| a * scale),
        glyph: Some((gid, f.is_extended_shape(gid))),
        items: vec![Prim::Glyph { x: 0.0, y: 0.0, gid, scale, color: ctx.color }],
    }
}

/// The glyph for `ch` drawn in `variant`, or the plain character if the font lacks the styled one.
fn glyph_for(f: &MathFont, ch: char, variant: Variant) -> Option<u16> {
    if variant != Variant::Normal {
        let styled = to_alphanumeric(ch, variant);
        if let Some(g) = f.glyph(styled) {
            return Some(g);
        }
    }
    f.glyph(ch).or_else(|| f.glyph(fallback_char(ch)))
}

/// A character to draw instead of one the font doesn't have.
fn fallback_char(ch: char) -> char {
    match ch {
        '-' => '\u{2212}',
        '\u{2016}' => '\u{2225}',
        '\u{2329}' => '\u{27E8}',
        '\u{232A}' => '\u{27E9}',
        '\u{2223}' => '|',
        _ => ch,
    }
}

fn token(t: &Token, ctx: Ctx) -> MBox {
    let f = ctx.f;
    if t.large && t.text.chars().count() == 1 {
        return large_op(t, ctx);
    }
    let scale = ctx.u();
    let mut out = MBox::default();
    let mut count = 0;
    let mut last_glyph = None;
    for ch in t.text.chars() {
        let Some(gid) = glyph_for(f, ch, t.variant) else {
            // Nothing to draw it with: leave an em-wide gap rather than nothing.
            out.w += if ch == ' ' { ctx.em() / 3.0 } else { ctx.em() * 0.5 };
            continue;
        };
        if ch == ' ' && f.advance(gid) == 0.0 {
            out.w += ctx.em() / 3.0;
            continue;
        }
        let b = glyph_box(gid, ctx, scale);
        out.h = out.h.max(b.h);
        out.d = out.d.max(b.d);
        let x = out.w;
        out.w += b.w;
        count += 1;
        last_glyph = Some((b.italic, b.accent, b.glyph));
        out.put(b, x, 0.0);
    }
    if let (1, Some((italic, accent, glyph))) = (count, last_glyph) {
        out.italic = italic;
        out.accent = accent;
        out.glyph = glyph;
    } else if let Some((italic, _, _)) = last_glyph {
        out.italic = italic;
    }
    out
}

/// A large operator: a bigger variant in display style, centred on the axis.
fn large_op(t: &Token, ctx: Ctx) -> MBox {
    let f = ctx.f;
    let ch = t.text.chars().next().unwrap_or('∑');
    let Some(mut gid) = f.glyph(ch) else { return token(&Token { large: false, ..t.clone() }, ctx) };
    if ctx.display() {
        let base_h = {
            let i = f.ink(gid);
            i.y_max - i.y_min
        };
        let want = f.c.display_operator_min_height.max(base_h * 1.3);
        if let Some(Stretched::Glyph(g)) = f.stretch(gid, want, true) {
            gid = g;
        }
    }
    let mut b = glyph_box(gid, ctx, ctx.u());
    let shift = (b.h - b.d) / 2.0 - ctx.axis();
    for p in &mut b.items {
        p.shift(0.0, shift);
    }
    b.h -= shift;
    b.d += shift;
    b.glyph = Some((gid, true));
    b
}

/// A delimiter at least `total` pixels tall, centred on the axis. `None` is TeX's null
/// delimiter: an empty space.
fn delimiter(ch: Option<char>, total: f64, ctx: Ctx) -> MBox {
    let f = ctx.f;
    let Some(ch) = ch else { return MBox::space(0.12 * ctx.size) };
    let Some(gid) = f.glyph(ch).or_else(|| f.glyph(fallback_char(ch))) else { return MBox::space(0.12 * ctx.size) };
    let u = ctx.u();
    let base = f.ink(gid);
    let mut b = if (base.y_max - base.y_min) * u >= total {
        glyph_box(gid, ctx, u)
    } else {
        match f.stretch(gid, total / u, true) {
            Some(Stretched::Glyph(g)) => glyph_box(g, ctx, u),
            Some(Stretched::Assembly { pieces, size, .. }) => {
                let mut b = MBox::default();
                for p in pieces {
                    let ink = f.ink(p.gid);
                    // Pieces stack bottom to top; each one's ink starts at its offset.
                    let y = -(p.offset - ink.y_min) * u;
                    b.w = b.w.max(f.advance(p.gid) * u);
                    b.items.push(Prim::Glyph { x: 0.0, y, gid: p.gid, scale: u, color: ctx.color });
                }
                b.h = size * u;
                b.d = 0.0;
                b
            }
            None => glyph_box(gid, ctx, u),
        }
    };
    let shift = (b.h - b.d) / 2.0 - ctx.axis();
    for p in &mut b.items {
        p.shift(0.0, shift);
    }
    b.h -= shift;
    b.d += shift;
    b.plain()
}

/// A glyph stretched sideways to at least `width` pixels (braces, arrows, wide accents).
fn stretch_h(ch: char, width: f64, ctx: Ctx) -> MBox {
    let f = ctx.f;
    let Some(gid) = f.glyph(ch).or_else(|| f.glyph(fallback_char(ch))) else { return MBox::space(width) };
    let u = ctx.u();
    let base = glyph_box(gid, ctx, u);
    if base.w >= width {
        return base;
    }
    match f.stretch(gid, width / u, false) {
        Some(Stretched::Glyph(g)) => {
            let mut b = glyph_box(g, ctx, u);
            b.accent = None;
            b
        }
        Some(Stretched::Assembly { pieces, size, .. }) => {
            let mut b = MBox { w: size * u, ..MBox::default() };
            for p in pieces {
                let ink = f.ink(p.gid);
                b.h = b.h.max(ink.y_max * u);
                b.d = b.d.max(-ink.y_min * u);
                b.items.push(Prim::Glyph { x: p.offset * u, y: 0.0, gid: p.gid, scale: u, color: ctx.color });
            }
            b
        }
        None => base,
    }
}

// ---- fractions and radicals ----

fn fraction(
    num: &Node,
    den: &Node,
    rule: Option<f64>,
    style: Option<MathStyle>,
    open: Option<char>,
    close: Option<char>,
    ctx: Ctx,
) -> MBox {
    let ctx = match style {
        Some(s) => ctx.with_style(s, ctx.cramped),
        None => ctx,
    };
    let c = &ctx.f.c;
    let n = node(num, ctx.num());
    let d = node(den, ctx.den());
    let t = match rule {
        Some(em) => em * ctx.em(),
        None => ctx.k(c.fraction_rule_thickness),
    };
    let axis = ctx.axis();
    let display = ctx.display();
    let (mut up, mut down);
    if t > 0.0 {
        up = ctx.k(if display { c.fraction_numerator_display_style_shift_up } else { c.fraction_numerator_shift_up });
        down = ctx.k(if display { c.fraction_denominator_display_style_shift_down } else { c.fraction_denominator_shift_down });
        let gap_n = ctx.k(if display { c.fraction_num_display_style_gap_min } else { c.fraction_numerator_gap_min });
        let gap_d = ctx.k(if display { c.fraction_denom_display_style_gap_min } else { c.fraction_denominator_gap_min });
        up = up.max(gap_n + t / 2.0 + axis + n.d);
        down = down.max(gap_d + t / 2.0 - axis + d.h);
    } else {
        up = ctx.k(if display { c.stack_top_display_style_shift_up } else { c.stack_top_shift_up });
        down = ctx.k(if display { c.stack_bottom_display_style_shift_down } else { c.stack_bottom_shift_down });
        let gap = ctx.k(if display { c.stack_display_style_gap_min } else { c.stack_gap_min });
        let have = (up - n.d) - (d.h - down);
        if have < gap {
            up += (gap - have) / 2.0;
            down += (gap - have) / 2.0;
        }
    }
    // TeX's null delimiter space on each side.
    let pad = if open.is_some() || close.is_some() { 0.0 } else { 0.12 * ctx.size };
    let inner = n.w.max(d.w);
    let mut b = MBox { w: inner + 2.0 * pad, h: up + n.h, d: down + d.d, ..MBox::default() };
    let (nw, dw) = (n.w, d.w);
    b.put(n, pad + (inner - nw) / 2.0, -up);
    b.put(d, pad + (inner - dw) / 2.0, down);
    if t > 0.0 {
        b.items.push(Prim::Rect { x: pad, y: -(axis + t / 2.0), w: inner, h: t, color: ctx.color });
    }
    if open.is_none() && close.is_none() {
        return b;
    }
    // \binom's parentheses: TeX's delim1 or delim2 size, or more if the stack is taller.
    let total = (2.0 * (b.h - axis).max(b.d + axis)).max(if display { 2.39 } else { 1.01 } * ctx.em());
    let l = delimiter(open, total, ctx);
    let r = delimiter(close, total, ctx);
    let mut out = MBox { w: l.w + b.w + r.w, h: b.h.max(l.h).max(r.h), d: b.d.max(l.d).max(r.d), ..MBox::default() };
    let (lw, bw) = (l.w, b.w);
    out.put(l, 0.0, 0.0);
    out.put(b, lw, 0.0);
    out.put(r, lw + bw, 0.0);
    out
}

fn radical(body: &Node, index: Option<&Node>, ctx: Ctx) -> MBox {
    let f = ctx.f;
    let c = &f.c;
    let b = node(body, Ctx { cramped: true, ..ctx });
    let t = ctx.k(c.radical_rule_thickness);
    let mut gap = ctx.k(if ctx.display() { c.radical_display_style_vertical_gap } else { c.radical_vertical_gap });
    let want = b.h + b.d + gap + t;
    let u = ctx.u();
    let surd_gid = f.glyph('√').unwrap_or(0);
    let mut surd = if f.ink(surd_gid).y_max * u - f.ink(surd_gid).y_min * u >= want {
        glyph_box(surd_gid, ctx, u)
    } else {
        match f.stretch(surd_gid, want / u, true) {
            Some(Stretched::Glyph(g)) => glyph_box(g, ctx, u),
            Some(Stretched::Assembly { pieces, size, .. }) => {
                let mut s = MBox { h: size * u, ..MBox::default() };
                for p in pieces {
                    let ink = f.ink(p.gid);
                    s.w = s.w.max(f.advance(p.gid) * u);
                    s.items.push(Prim::Glyph { x: 0.0, y: -(p.offset - ink.y_min) * u, gid: p.gid, scale: u, color: ctx.color });
                }
                s
            }
            None => glyph_box(surd_gid, ctx, u),
        }
    };
    // Extra height in the surd goes half above and half below the body.
    let extra = surd.h + surd.d - want;
    if extra > 0.0 {
        gap += extra / 2.0;
    }
    let top = b.h + gap + t;
    // Lift the surd so its top meets the rule's top.
    let lift = top - surd.h;
    for p in &mut surd.items {
        p.shift(0.0, -lift);
    }
    let surd_d = surd.d - lift;
    let surd_total = surd.h + surd.d;
    let mut out = MBox::default();
    let mut x = 0.0;
    if let Some(ix) = index {
        let ib = node(ix, ctx.with_style(MathStyle::ScriptScript, false));
        let before = ctx.k(c.radical_kern_before_degree);
        let after = ctx.k(c.radical_kern_after_degree);
        let raise = c.radical_degree_bottom_raise * surd_total;
        let iy = surd_d - raise;
        out.h = out.h.max(-iy + ib.h);
        let iw = ib.w;
        out.put(ib, before.max(0.0), iy);
        x = (before + iw + after).max(0.0);
    }
    let sw = surd.w;
    out.put(surd.plain(), x, 0.0);
    x += sw;
    out.items.push(Prim::Rect { x, y: -top, w: b.w, h: t, color: ctx.color });
    out.h = out.h.max(top + ctx.k(c.radical_extra_ascender));
    out.d = surd_d.max(b.d);
    let bw = b.w;
    out.put(b, x, 0.0);
    out.w = x + bw;
    out
}

// ---- scripts and limits ----

/// Whether a base takes limits above and below in display style.
fn movable_limits(n: &Node) -> bool {
    match n {
        Node::Tok(t) => t.large && !is_integral(t),
        Node::Class { limits, .. } => *limits,
        Node::Style { body, .. } => movable_limits(body),
        Node::Row(v) if v.len() == 1 => movable_limits(&v[0]),
        _ => false,
    }
}

fn is_integral(t: &Token) -> bool {
    t.text.chars().next().is_some_and(|c| ('\u{222B}'..='\u{2233}').contains(&c) || ('\u{2A0B}'..='\u{2A1C}').contains(&c))
}

fn scripts(base: &Node, sub: Option<&Node>, sup: Option<&Node>, limits: Limits, ctx: Ctx) -> MBox {
    let b = node(base, ctx);
    let use_limits = match limits {
        Limits::Limits => true,
        Limits::NoLimits => false,
        Limits::Auto => ctx.display() && movable_limits(base),
    };
    if use_limits {
        return limits_box(b, sub.map(|n| node(n, ctx.sub())), sup.map(|n| node(n, ctx.sup())), ctx);
    }
    let c = &ctx.f.c;
    let sup_b = sup.map(|n| node(n, ctx.sup()));
    let sub_b = sub.map(|n| node(n, ctx.sub()));
    // A plain character's scripts sit at fixed heights; anything taller pushes them out.
    let is_char = matches!(b.glyph, Some((_, false)));
    let mut sup_shift = 0.0;
    let mut sub_shift = 0.0;
    if let Some(s) = &sup_b {
        let up = ctx.k(if ctx.cramped { c.superscript_shift_up_cramped } else { c.superscript_shift_up });
        let drop = if is_char { 0.0 } else { b.h - ctx.sup().k(c.superscript_baseline_drop_max) };
        sup_shift = up.max(drop).max(s.d + ctx.k(c.superscript_bottom_min));
    }
    if let Some(s) = &sub_b {
        let drop = if is_char { 0.0 } else { b.d + ctx.sub().k(c.subscript_baseline_drop_min) };
        sub_shift = ctx.k(c.subscript_shift_down).max(drop).max(s.h - ctx.k(c.subscript_top_max));
    }
    if let (Some(p), Some(s)) = (&sup_b, &sub_b) {
        let gap = (sup_shift - p.d) - (s.h - sub_shift);
        let min = ctx.k(c.sub_superscript_gap_min);
        if gap < min {
            sub_shift += min - gap;
            let psi = ctx.k(c.superscript_bottom_max_with_subscript) - (sup_shift - p.d);
            if psi > 0.0 {
                sup_shift += psi;
                sub_shift -= psi;
            }
        }
    }
    // A letter's superscript moves right by its italic correction; a large operator's
    // subscript moves left by it instead.
    let (sup_x, sub_x) = if matches!(b.glyph, Some((_, true))) { (b.w, b.w - b.italic) } else { (b.w + b.italic, b.w) };
    let mut out = MBox { w: b.w, h: b.h, d: b.d, ..MBox::default() };
    let bw = b.w;
    out.put(b, 0.0, 0.0);
    let after = ctx.k(c.space_after_script);
    let mut right = bw;
    if let Some(s) = sup_b {
        out.h = out.h.max(sup_shift + s.h);
        right = right.max(sup_x + s.w);
        out.put(s, sup_x, -sup_shift);
    }
    if let Some(s) = sub_b {
        out.d = out.d.max(sub_shift + s.d);
        right = right.max(sub_x + s.w);
        out.put(s, sub_x, sub_shift);
    }
    out.w = right + after;
    out
}

fn prescripts(base: &Node, sub: Option<&Node>, sup: Option<&Node>, ctx: Ctx) -> MBox {
    let c = &ctx.f.c;
    let b = node(base, ctx);
    let sup_b = sup.map(|n| node(n, ctx.sup()));
    let sub_b = sub.map(|n| node(n, ctx.sub()));
    let up = ctx.k(if ctx.cramped { c.superscript_shift_up_cramped } else { c.superscript_shift_up });
    let sup_shift = sup_b
        .as_ref()
        .map_or(0.0, |s| up.max(b.h - ctx.sup().k(c.superscript_baseline_drop_max)).max(s.d + ctx.k(c.superscript_bottom_min)));
    let sub_shift = sub_b.as_ref().map_or(0.0, |s| {
        ctx.k(c.subscript_shift_down).max(b.d + ctx.sub().k(c.subscript_baseline_drop_min)).max(s.h - ctx.k(c.subscript_top_max))
    });
    let lead = sup_b.as_ref().map_or(0.0, |s| s.w).max(sub_b.as_ref().map_or(0.0, |s| s.w)) + ctx.k(c.space_after_script);
    let mut out = MBox { w: lead + b.w, h: b.h, d: b.d, ..MBox::default() };
    if let Some(s) = sup_b {
        out.h = out.h.max(sup_shift + s.h);
        let w = s.w;
        out.put(s, lead - w - ctx.k(c.space_after_script), -sup_shift);
    }
    if let Some(s) = sub_b {
        out.d = out.d.max(sub_shift + s.d);
        let w = s.w;
        out.put(s, lead - w - ctx.k(c.space_after_script), sub_shift);
    }
    out.put(b, lead, 0.0);
    out
}

/// Limits centred above and below a base (a large operator in display style, `\overset`).
fn limits_box(b: MBox, under: Option<MBox>, over: Option<MBox>, ctx: Ctx) -> MBox {
    let c = &ctx.f.c;
    let w = b.w.max(under.as_ref().map_or(0.0, |u| u.w)).max(over.as_ref().map_or(0.0, |o| o.w));
    let italic = b.italic;
    let mut out = MBox { w, h: b.h, d: b.d, ..MBox::default() };
    if let Some(o) = over {
        let shift = ctx.k(c.upper_limit_baseline_rise_min).max(ctx.k(c.upper_limit_gap_min) + o.d);
        out.h = b.h + shift + o.h;
        let ow = o.w;
        out.put(o, (w - ow) / 2.0 + italic / 2.0, -(b.h + shift));
    }
    if let Some(un) = under {
        let shift = ctx.k(c.lower_limit_baseline_drop_min).max(ctx.k(c.lower_limit_gap_min) + un.h);
        out.d = b.d + shift + un.d;
        let uw = un.w;
        out.put(un, (w - uw) / 2.0 - italic / 2.0, b.d + shift);
    }
    let bw = b.w;
    out.put(b, (w - bw) / 2.0, 0.0);
    out
}

// ---- accents, bars and arrows ----

/// The combining form a math font draws over a base, for the spacing accents TeX names.
fn combining(ch: char) -> char {
    match ch {
        '^' | '\u{02C6}' => '\u{0302}',
        '~' | '\u{02DC}' => '\u{0303}',
        '\u{00AF}' | '\u{02C9}' => '\u{0304}',
        '\u{02D8}' => '\u{0306}',
        '\u{02D9}' => '\u{0307}',
        '\u{00A8}' => '\u{0308}',
        '\u{02DA}' => '\u{030A}',
        '\u{02C7}' => '\u{030C}',
        '\u{00B4}' => '\u{0301}',
        '`' => '\u{0300}',
        c => c,
    }
}

/// Braces, brackets and arrows over or under something sit a gap away, rather than on its
/// x-height as an accent does.
fn is_stack_char(ch: char) -> bool {
    matches!(ch, '\u{23DC}'..='\u{23E1}' | '\u{23B4}' | '\u{23B5}' | '\u{2190}'..='\u{21FF}' | '\u{27F5}'..='\u{27FF}' | '\u{2961}'..='\u{2970}')
}

fn accent_box(base: &Node, accent: char, over: bool, stretchy: bool, ctx: Ctx) -> MBox {
    let f = ctx.f;
    let b = node(base, Ctx { cramped: true, ..ctx });
    let ch = combining(accent);
    let ch = if f.glyph(ch).is_some() { ch } else { accent };
    let a =
        if stretchy || is_stack_char(ch) { stretch_h(ch, b.w, ctx) } else { node(&Node::Tok(Token::op(ch.to_string(), Class::Ord)), ctx) };
    let a_ink = a.glyph.map(|(g, _)| f.ink(g)).unwrap_or_default();
    // Centre the accent's attachment point on the base's.
    let base_at = b.accent.unwrap_or(b.w / 2.0);
    let acc_at = match a.glyph {
        Some((g, _)) => f.top_accent(g).map(|v| v * ctx.u()).unwrap_or((a_ink.x_min + a_ink.x_max) / 2.0 * ctx.u()),
        None => a.w / 2.0,
    };
    let x = if a.glyph.is_some() { base_at - acc_at } else { (b.w - a.w) / 2.0 };
    let mut out = MBox { w: b.w, h: b.h, d: b.d, italic: b.italic, ..MBox::default() };
    let gap = ctx.k(f.c.overbar_vertical_gap) / 2.0;
    if over {
        let dy = if is_stack_char(ch) {
            // Its ink bottom a gap above the base.
            -(b.h + gap + a.d)
        } else {
            -(b.h - ctx.k(f.c.accent_base_height)).max(0.0)
        };
        out.h = out.h.max(-dy + a.h);
        out.put(a, x, dy);
    } else {
        let dy = b.d + gap + a.h;
        out.d = out.d.max(dy + a.d);
        out.put(a, x, dy);
    }
    out.put(b, 0.0, 0.0);
    out
}

fn bar(base: &Node, over: bool, ctx: Ctx) -> MBox {
    let c = &ctx.f.c;
    let b = node(base, Ctx { cramped: over || ctx.cramped, ..ctx });
    let mut out = MBox { w: b.w, h: b.h, d: b.d, ..MBox::default() };
    if over {
        let t = ctx.k(c.overbar_rule_thickness);
        let top = b.h + ctx.k(c.overbar_vertical_gap) + t;
        out.items.push(Prim::Rect { x: 0.0, y: -top, w: b.w, h: t, color: ctx.color });
        out.h = top + ctx.k(c.overbar_extra_ascender);
    } else {
        let t = ctx.k(c.underbar_rule_thickness);
        let y = b.d + ctx.k(c.underbar_vertical_gap);
        out.items.push(Prim::Rect { x: 0.0, y, w: b.w, h: t, color: ctx.color });
        out.d = y + t + ctx.k(c.underbar_extra_descender);
    }
    out.put(b, 0.0, 0.0);
    out
}

fn xarrow(arrow: char, over: Option<&Node>, under: Option<&Node>, ctx: Ctx) -> MBox {
    let o = over.map(|n| node(n, ctx.sup()));
    let u = under.map(|n| node(n, ctx.sub()));
    let label = o.as_ref().map_or(0.0, |b| b.w).max(u.as_ref().map_or(0.0, |b| b.w));
    let pad = 0.5 * ctx.em();
    let mut a = stretch_h(arrow, (label + 2.0 * pad).max(ctx.em() * 1.5), ctx);
    // Centre the arrow on the axis.
    let mid = (a.h - a.d) / 2.0;
    let shift = mid - ctx.axis();
    for p in &mut a.items {
        p.shift(0.0, shift);
    }
    a.h -= shift;
    a.d += shift;
    let w = a.w.max(label + 2.0 * pad);
    let gap = 0.15 * ctx.em();
    let mut out = MBox { w, h: a.h, d: a.d, ..MBox::default() };
    if let Some(b) = o {
        let y = -(a.h + gap + b.d);
        out.h = out.h.max(-y + b.h);
        let bw = b.w;
        out.put(b, (w - bw) / 2.0, y);
    }
    if let Some(b) = u {
        let y = a.d + gap + b.h;
        out.d = out.d.max(y + b.d);
        let bw = b.w;
        out.put(b, (w - bw) / 2.0, y);
    }
    let aw = a.w;
    out.put(a, (w - aw) / 2.0, 0.0);
    out
}

// ---- fences ----

fn fenced(open: Option<char>, close: Option<char>, parts: &[Node], seps: &[char], ctx: Ctx) -> MBox {
    let boxes: Vec<MBox> = parts.iter().map(|p| node(p, ctx)).collect();
    let h = boxes.iter().map(|b| b.h).fold(0.0, f64::max);
    let d = boxes.iter().map(|b| b.d).fold(0.0, f64::max);
    // TeX's rule: cover at least 90% of the content, and come within 0.5 em of covering it.
    let axis = ctx.axis();
    let reach = (h - axis).max(d + axis);
    let total = (2.0 * reach * 0.901).max(2.0 * reach - 0.5 * ctx.em());
    let mut out = MBox::default();
    let push = |out: &mut MBox, b: MBox| {
        out.h = out.h.max(b.h);
        out.d = out.d.max(b.d);
        let x = out.w;
        out.w += b.w;
        out.put(b, x, 0.0);
    };
    push(&mut out, delimiter(open, total, ctx));
    let n = boxes.len();
    for (i, b) in boxes.into_iter().enumerate() {
        push(&mut out, b);
        if i + 1 < n {
            let sep = seps.get(i).or(seps.last()).copied();
            if let Some(s) = sep {
                push(&mut out, delimiter(Some(s), total, ctx));
            }
        }
    }
    push(&mut out, delimiter(close, total, ctx));
    out
}

// ---- tables ----

#[allow(clippy::too_many_arguments)]
fn table(
    rows: &[Vec<Node>],
    kind: TableKind,
    align: &[ColAlign],
    col_lines: &[Line],
    row_lines: &[Line],
    tags: &[Option<Node>],
    open: Option<char>,
    close: Option<char>,
    row_gap: f64,
    ctx: Ctx,
) -> MBox {
    let cell_ctx = match kind {
        TableKind::Align | TableKind::Gather => ctx.with_style(MathStyle::Display, false),
        TableKind::Small => ctx.with_style(MathStyle::Script, false),
        _ => ctx.with_style(if ctx.style == MathStyle::Display { MathStyle::Text } else { ctx.style }, false),
    };
    let em = cell_ctx.em();
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let cells: Vec<Vec<MBox>> = rows
        .iter()
        .map(|r| {
            r.iter()
                .enumerate()
                .map(|(i, n)| {
                    // An aligned equation's right-hand side starts after an empty atom, so `&=`
                    // spaces its relation as `x =` would.
                    if kind == TableKind::Align && i % 2 == 1 {
                        let mut v = vec![Node::Row(Vec::new())];
                        match n {
                            Node::Row(items) => v.extend(items.iter().cloned()),
                            n => v.push(n.clone()),
                        }
                        node(&Node::Row(v), cell_ctx)
                    } else {
                        node(n, cell_ctx)
                    }
                })
                .collect()
        })
        .collect();
    let mut widths = vec![0.0f64; cols];
    for r in &cells {
        for (i, c) in r.iter().enumerate() {
            widths[i] = widths[i].max(c.w);
        }
    }
    let col_align = |i: usize| -> ColAlign {
        match kind {
            TableKind::Align => {
                if i.is_multiple_of(2) {
                    ColAlign::Right
                } else {
                    ColAlign::Left
                }
            }
            TableKind::Cases => ColAlign::Left,
            _ => align.get(i).or(align.last()).copied().unwrap_or(ColAlign::Center),
        }
    };
    let gap_after = |i: usize| -> f64 {
        match kind {
            TableKind::Align => {
                if i.is_multiple_of(2) {
                    0.0
                } else {
                    2.0 * em
                }
            }
            TableKind::Small => 0.3 * em,
            TableKind::Diagram => 1.5 * em,
            _ => em,
        }
    };
    let (strut_h, strut_d, jot) = match kind {
        TableKind::Align | TableKind::Gather => (0.85 * em, 0.35 * em, 0.3 * em),
        TableKind::Diagram => (0.85 * em, 0.35 * em, 0.8 * em),
        _ => (0.84 * em, 0.36 * em, 0.0),
    };
    let extra = jot + row_gap * em;
    let line_pad = if col_lines.iter().any(|l| *l != Line::None) { 0.5 * em } else { 0.0 };
    // Column positions.
    let mut xs = Vec::with_capacity(cols);
    let mut x = if col_lines.first().is_some_and(|l| *l != Line::None) { line_pad } else { 0.0 };
    for (i, w) in widths.iter().enumerate() {
        xs.push(x);
        x += w;
        if i + 1 < cols {
            x += gap_after(i);
        }
    }
    if col_lines.get(cols).is_some_and(|l| *l != Line::None) {
        x += line_pad;
    }
    let width = x;
    // Rows, top to bottom.
    let mut out = MBox::default();
    let mut y = 0.0;
    let mut baselines = Vec::with_capacity(rows.len());
    let mut row_tops = Vec::with_capacity(rows.len() + 1);
    for (ri, r) in cells.into_iter().enumerate() {
        let h = r.iter().map(|c| c.h).fold(strut_h, f64::max);
        let d = r.iter().map(|c| c.d).fold(strut_d, f64::max);
        if ri > 0 {
            y += extra;
        }
        row_tops.push(y);
        y += h;
        baselines.push(y);
        for (ci, c) in r.into_iter().enumerate() {
            let dx = match col_align(ci) {
                ColAlign::Left => 0.0,
                ColAlign::Center => (widths[ci] - c.w) / 2.0,
                ColAlign::Right => widths[ci] - c.w,
            };
            out.put(c, xs[ci] + dx, y);
        }
        y += d;
    }
    row_tops.push(y);
    let total = y;
    // Lines between columns and rows.
    let t = 0.06 * em;
    for (i, l) in col_lines.iter().enumerate().take(cols + 1) {
        if *l == Line::None {
            continue;
        }
        let lx = if i == 0 {
            0.0
        } else if i >= cols {
            width - t
        } else {
            xs[i] - gap_after(i - 1) / 2.0
        };
        rule_v(&mut out, lx, 0.0, total, t, *l == Line::Dashed, ctx.color);
    }
    for (i, l) in row_lines.iter().enumerate().take(rows.len() + 1) {
        if *l == Line::None {
            continue;
        }
        let ly = if i == 0 || i >= rows.len() { row_tops[i.min(rows.len())] } else { row_tops[i] - extra / 2.0 };
        rule_h(&mut out, 0.0, ly, width, t, *l == Line::Dashed, ctx.color);
    }
    // Centre the table on the axis.
    let shift = -(ctx.axis() + total / 2.0);
    for p in &mut out.items {
        p.shift(0.0, shift);
    }
    out.w = width;
    out.h = -shift;
    out.d = total + shift;
    let mut out = if open.is_some() || close.is_some() {
        let size = out.h + out.d;
        let l = delimiter(open, size, ctx);
        let r = delimiter(close, size, ctx);
        let mut f = MBox { w: l.w + out.w + r.w, h: out.h.max(l.h).max(r.h), d: out.d.max(l.d).max(r.d), ..MBox::default() };
        let (lw, ow) = (l.w, out.w);
        f.put(l, 0.0, 0.0);
        f.put(out, lw + 0.1 * em, 0.0);
        f.put(r, lw + ow + 0.2 * em, 0.0);
        f.w += 0.2 * em;
        f
    } else {
        out
    };
    // Numbered rows show their numbers at the right.
    if tags.iter().any(Option::is_some) {
        let tx = out.w + 2.0 * em;
        for (i, tag) in tags.iter().enumerate() {
            let (Some(tag), Some(base)) = (tag, baselines.get(i)) else { continue };
            let t = row(
                &[Node::Tok(Token::op("(", Class::Open)), tag.clone(), Node::Tok(Token::op(")", Class::Close))],
                ctx.with_style(MathStyle::Text, false),
            );
            let w = t.w;
            out.put(t, tx, base + shift);
            out.w = out.w.max(tx + w);
        }
    }
    out
}

fn rule_v(out: &mut MBox, x: f64, y0: f64, y1: f64, t: f64, dashed: bool, color: Option<u32>) {
    if !dashed {
        out.items.push(Prim::Rect { x, y: y0, w: t, h: y1 - y0, color });
        return;
    }
    let mut y = y0;
    while y < y1 {
        out.items.push(Prim::Rect { x, y, w: t, h: (t * 4.0).min(y1 - y), color });
        y += t * 7.0;
    }
}

fn rule_h(out: &mut MBox, x0: f64, y: f64, x1: f64, t: f64, dashed: bool, color: Option<u32>) {
    if !dashed {
        out.items.push(Prim::Rect { x: x0, y: y - t / 2.0, w: x1 - x0, h: t, color });
        return;
    }
    let mut x = x0;
    while x < x1 {
        out.items.push(Prim::Rect { x, y: y - t / 2.0, w: (t * 4.0).min(x1 - x), h: t, color });
        x += t * 7.0;
    }
}

// ---- boxes, circles and strikes ----

fn enclose(
    body: &Node,
    notations: &[Notation],
    color: Option<u32>,
    background: Option<u32>,
    pad: f64,
    label: Option<&Node>,
    ctx: Ctx,
) -> MBox {
    let b = node(body, ctx);
    let em = ctx.em();
    let strikes_only = notations.iter().all(|n| {
        matches!(n, Notation::UpStrike | Notation::DownStrike | Notation::HorizontalStrike | Notation::VerticalStrike | Notation::UpArrow)
    });
    let p = if strikes_only { 0.0 } else { pad * em };
    let t = 0.067 * em;
    let line = color.or(ctx.color);
    let (w, top, bottom) = (b.w + 2.0 * p, b.h + p, b.d + p);
    let mut out = MBox { w, h: top, d: bottom, ..MBox::default() };
    if let Some(bg) = background {
        out.items.push(Prim::Rect { x: 0.0, y: -top, w, h: top + bottom, color: Some(bg) });
    }
    let bw = b.w;
    out.put(b, p, 0.0);
    for n in notations {
        match n {
            Notation::Box | Notation::RoundedBox => {
                out.items.push(Prim::Rect { x: 0.0, y: -top, w, h: t, color: line });
                out.items.push(Prim::Rect { x: 0.0, y: bottom - t, w, h: t, color: line });
                out.items.push(Prim::Rect { x: 0.0, y: -top, w: t, h: top + bottom, color: line });
                out.items.push(Prim::Rect { x: w - t, y: -top, w: t, h: top + bottom, color: line });
            }
            Notation::Top => out.items.push(Prim::Rect { x: 0.0, y: -top, w, h: t, color: line }),
            Notation::Bottom => out.items.push(Prim::Rect { x: 0.0, y: bottom - t, w, h: t, color: line }),
            Notation::Left => out.items.push(Prim::Rect { x: 0.0, y: -top, w: t, h: top + bottom, color: line }),
            Notation::Right => out.items.push(Prim::Rect { x: w - t, y: -top, w: t, h: top + bottom, color: line }),
            Notation::Circle => {
                let (rx, ry) = (w / 2.0 * 1.2, (top + bottom) / 2.0 * 1.2);
                out.items.push(Prim::Ellipse { cx: w / 2.0, cy: (bottom - top) / 2.0, rx, ry, width: t, color: line });
                out.h = out.h.max(top + (ry - (top + bottom) / 2.0));
                out.d = out.d.max(bottom + (ry - (top + bottom) / 2.0));
            }
            Notation::UpStrike | Notation::UpArrow => {
                out.items.push(Prim::Line { x1: p, y1: bottom, x2: p + bw, y2: -top, width: t, color: line })
            }
            Notation::DownStrike => out.items.push(Prim::Line { x1: p, y1: -top, x2: p + bw, y2: bottom, width: t, color: line }),
            Notation::HorizontalStrike => out.items.push(Prim::Rect { x: 0.0, y: -ctx.axis() - t / 2.0, w, h: t, color: line }),
            Notation::VerticalStrike => out.items.push(Prim::Rect { x: w / 2.0 - t / 2.0, y: -top, w: t, h: top + bottom, color: line }),
        }
    }
    if notations.contains(&Notation::UpArrow) {
        // \cancelto: an arrowhead at the top right and the value beyond it.
        let (tx, ty) = (p + bw, -top);
        let head = 0.25 * em;
        let ang = (top + bottom).atan2(bw.max(0.01));
        for da in [0.45f64, -0.45] {
            let a = std::f64::consts::PI + ang + da;
            out.items.push(Prim::Line { x1: tx, y1: ty, x2: tx + head * a.cos(), y2: ty - head * a.sin(), width: t, color: line });
        }
        if let Some(l) = label {
            let lb = node(l, ctx.sup());
            let (lw, lh) = (lb.w, lb.h);
            out.put(lb, tx + 0.05 * em, ty - 0.05 * em);
            out.w = out.w.max(tx + 0.05 * em + lw);
            out.h = out.h.max(-ty + 0.05 * em + lh);
        }
    }
    out
}

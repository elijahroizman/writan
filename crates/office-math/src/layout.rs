//! Lays out the math tree with the font's MATH table, the way TeX does (The TeXbook, appendix G)
//! with OpenType's constants in place of TeX's font parameters, as MathML Core describes.
//!
//! Lengths are pixels. A box's origin is the left end of its baseline, with y growing down.

use crate::font::{GlyphCache, MathFont, Stretched};
use crate::node::*;
use crate::omml::{is_integral, to_alphanumeric};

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
    /// A character the math font lacks, for the host to draw in a text font `size` pixels big, on a
    /// baseline starting at (`x`, `y`) and `w` wide.
    Text { x: f64, y: f64, w: f64, ch: char, size: f64, color: Option<u32> },
}

impl Prim {
    #[inline]
    fn shift(&mut self, dx: f64, dy: f64) {
        match self {
            Prim::Glyph { x, y, .. } | Prim::Rect { x, y, .. } | Prim::Text { x, y, .. } => {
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

/// Metrics of a laid-out box whose primitives live at `prims[start..end]` in the shared buffer.
#[derive(Copy, Clone, Debug, Default)]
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
    start: usize,
    end: usize,
}

impl MBox {
    #[inline]
    fn space(w: f64, at: usize) -> MBox {
        MBox { w, start: at, end: at, ..MBox::default() }
    }

    #[inline]
    fn plain(self) -> MBox {
        MBox { italic: 0.0, accent: None, glyph: None, ..self }
    }
}

#[derive(Copy, Clone)]
struct Ctx {
    style: MathStyle,
    cramped: bool,
    /// The text-style size in pixels.
    size: f64,
    color: Option<u32>,
}

impl Ctx {
    /// An em in pixels at this style.
    #[inline]
    fn em(&self, f: &MathFont) -> f64 {
        self.size
            * match self.style {
                MathStyle::Display | MathStyle::Text => 1.0,
                MathStyle::Script => f.c.script_scale,
                MathStyle::ScriptScript => f.c.script_script_scale,
            }
    }

    /// Pixels per font unit at this style.
    #[inline]
    fn u(&self, f: &MathFont) -> f64 {
        self.em(f) / f.upem
    }

    /// A font constant in pixels at this style.
    #[inline]
    fn k(&self, f: &MathFont, v: f64) -> f64 {
        v * self.u(f)
    }

    #[inline]
    fn display(&self) -> bool {
        self.style == MathStyle::Display
    }

    #[inline]
    fn with_style(&self, style: MathStyle, cramped: bool) -> Self {
        Ctx { style, cramped, ..*self }
    }

    #[inline]
    fn sup(&self) -> Self {
        let s = if self.style <= MathStyle::Text { MathStyle::Script } else { MathStyle::ScriptScript };
        self.with_style(s, self.cramped)
    }

    #[inline]
    fn sub(&self) -> Self {
        Ctx { cramped: true, ..self.sup() }
    }

    #[inline]
    fn num(&self) -> Self {
        let s = match self.style {
            MathStyle::Display => MathStyle::Text,
            MathStyle::Text => MathStyle::Script,
            _ => MathStyle::ScriptScript,
        };
        self.with_style(s, self.cramped)
    }

    #[inline]
    fn den(&self) -> Self {
        Ctx { cramped: true, ..self.num() }
    }

    #[inline]
    fn axis(&self, f: &MathFont) -> f64 {
        self.k(f, f.c.axis_height)
    }
}

struct Lay<'a> {
    f: &'a MathFont,
    cache: &'a mut GlyphCache,
    prims: Vec<Prim>,
}

/// Lays out an equation at `size` pixels per em, or `None` before the font is given.
pub fn layout(math: &Math, size: f64) -> Option<Layout> {
    let f = crate::font::font()?;
    let mut cache = f.lock_cache();
    let mut lay = Lay { f, cache: &mut cache, prims: Vec::with_capacity(32) };
    let ctx = Ctx { style: if math.display { MathStyle::Display } else { MathStyle::Text }, cramped: false, size, color: None };
    let mut b = lay.node(&math.root, ctx);
    if let Some(tag) = &math.tag {
        let t = lay.tag_box(tag, ctx.with_style(MathStyle::Text, false));
        let x = b.w + 2.0 * size;
        lay.shift(t, x, 0.0);
        b.h = b.h.max(t.h);
        b.d = b.d.max(t.d);
        b.w = x + t.w;
    }
    let ink = lay.ink().unwrap_or([0.0, -b.h, b.w, b.d]);
    Some(Layout { width: b.w, ascent: b.h.max(0.0), descent: b.d.max(0.0), ink, prims: lay.prims })
}

impl Lay<'_> {
    #[inline]
    fn shift(&mut self, b: MBox, dx: f64, dy: f64) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        for p in &mut self.prims[b.start..b.end] {
            p.shift(dx, dy);
        }
    }

    /// The extent of the drawing: (left, top, right, bottom).
    fn ink(&mut self) -> Option<[f64; 4]> {
        let mut r: Option<[f64; 4]> = None;
        let mut add = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let b = r.get_or_insert([x0, y0, x1, y1]);
            b[0] = b[0].min(x0);
            b[1] = b[1].min(y0);
            b[2] = b[2].max(x1);
            b[3] = b[3].max(y1);
        };
        for p in &self.prims {
            match *p {
                Prim::Glyph { x, y, gid, scale, .. } => {
                    let s = self.cache.slot(self.f, gid);
                    if s.has_ink() {
                        add(x + s.x_min as f64 * scale, y - s.y_max as f64 * scale, x + s.x_max as f64 * scale, y - s.y_min as f64 * scale);
                    }
                }
                Prim::Rect { x, y, w, h, .. } => add(x, y, x + w, y + h),
                Prim::Text { x, y, w, size, .. } => add(x, y - TEXT_ASCENT * size, x + w, y + TEXT_DESCENT * size),
                Prim::Line { x1, y1, x2, y2, width, .. } => {
                    add(x1.min(x2) - width, y1.min(y2) - width, x1.max(x2) + width, y1.max(y2) + width)
                }
                Prim::Ellipse { cx, cy, rx, ry, width, .. } => add(cx - rx - width, cy - ry - width, cx + rx + width, cy + ry + width),
            }
        }
        r
    }

    /// Lays out `(tag)` without cloning `tag`.
    fn tag_box(&mut self, tag: &Node, ctx: Ctx) -> MBox {
        let start = self.prims.len();
        let l = self.char_glyph('(', Variant::Normal, ctx);
        let t = self.node(tag, ctx);
        self.shift(t, l.w, 0.0);
        let r = self.char_glyph(')', Variant::Normal, ctx);
        self.shift(r, l.w + t.w, 0.0);
        MBox { w: l.w + t.w + r.w, h: l.h.max(t.h).max(r.h), d: l.d.max(t.d).max(r.d), start, end: self.prims.len(), ..MBox::default() }
    }

    fn node(&mut self, n: &Node, ctx: Ctx) -> MBox {
        match n {
            Node::Row(v) => self.row(v, ctx, false),
            Node::Tok(t) => self.token(t, ctx),
            Node::Space(em) => MBox::space(em * ctx.em(self.f), self.prims.len()),
            Node::Frac { num, den, rule, style, open, close } => self.fraction(num, den, *rule, *style, *open, *close, ctx),
            Node::Root { body, index } => self.radical(body, index.as_deref(), ctx),
            Node::Scripts { base, sub, sup, limits } => self.scripts(base, sub.as_deref(), sup.as_deref(), *limits, ctx),
            Node::PreScripts { base, sub, sup } => self.prescripts(base, sub.as_deref(), sup.as_deref(), ctx),
            Node::UnderOver { base, under, over } => {
                let start = self.prims.len();
                let b = self.node(base, ctx);
                let un = under.as_deref().map(|u| self.node(u, ctx.sub()));
                let ov = over.as_deref().map(|o| self.node(o, ctx.sup()));
                self.limits_box(start, b, un, ov, ctx)
            }
            Node::Accent { base, accent, over, stretchy } => self.accent_box(base, *accent, *over, *stretchy, ctx),
            Node::Bar { base, over } => self.bar(base, *over, ctx),
            Node::Fenced { open, close, parts, seps } => self.fenced(*open, *close, parts, seps, ctx),
            Node::BigDelim { delim, size, .. } => {
                let total = [1.2, 1.8, 2.4, 3.0][(*size).clamp(1, 4) as usize - 1] * ctx.size;
                self.delimiter(Some(*delim), total, ctx)
            }
            Node::XArrow { arrow, over, under } => self.xarrow(*arrow, over.as_deref(), under.as_deref(), ctx),
            Node::Class { body, .. } => self.node(body, ctx),
            Node::Table { rows, kind, align, col_lines, row_lines, tags, open, close, row_gap } => {
                self.table(rows, *kind, align, col_lines, row_lines, tags, *open, *close, *row_gap, ctx)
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
                self.node(body, c)
            }
            Node::Phantom { body, width, height } => {
                let mark = self.prims.len();
                let b = self.node(body, ctx);
                self.prims.truncate(mark);
                MBox {
                    w: if *width { b.w } else { 0.0 },
                    h: if *height { b.h } else { 0.0 },
                    d: if *height { b.d } else { 0.0 },
                    start: mark,
                    end: mark,
                    ..MBox::default()
                }
            }
            Node::Smash { body, top, bottom } => {
                let mut b = self.node(body, ctx).plain();
                if *top {
                    b.h = 0.0;
                }
                if *bottom {
                    b.d = 0.0;
                }
                b
            }
            Node::Lap { body, align } => {
                let b = self.node(body, ctx);
                let dx = match align {
                    ColAlign::Left => -b.w,
                    ColAlign::Center => -b.w / 2.0,
                    ColAlign::Right => 0.0,
                };
                self.shift(b, dx, 0.0);
                MBox { w: 0.0, h: b.h, d: b.d, start: b.start, end: b.end, ..MBox::default() }
            }
            Node::Raise { body, by } => {
                let b = self.node(body, ctx);
                let s = by * ctx.em(self.f);
                self.shift(b, 0.0, -s);
                MBox { w: b.w, h: b.h + s, d: b.d - s, start: b.start, end: b.end, ..MBox::default() }
            }
            Node::Enclose { body, notations, color, background, pad, label } => {
                self.enclose(body, notations, *color, *background, *pad, label.as_deref(), ctx)
            }
            Node::Error(s) => self.text_str(s, Variant::Normal, Ctx { color: Some(0xCC0000), ..ctx }),
        }
    }

    // ---- rows and spacing ----

    fn row(&mut self, nodes: &[Node], ctx: Ctx, leading_empty: bool) -> MBox {
        let start = self.prims.len();
        if nodes.is_empty() {
            return MBox::space(0.0, start);
        }
        // Stack buffer for short rows avoids a heap allocation on 99% of rows.
        let mut stack = [None; 16];
        let mut heap = Vec::new();
        let classes: &mut [Option<Class>] = if nodes.len() <= stack.len() {
            for (slot, n) in stack.iter_mut().zip(nodes) {
                *slot = if matches!(n, Node::Space(_)) { None } else { Some(n.class()) };
            }
            &mut stack[..nodes.len()]
        } else {
            heap.extend(nodes.iter().map(|n| if matches!(n, Node::Space(_)) { None } else { Some(n.class()) }));
            &mut heap
        };
        // TeX's rule: a binary operator with nothing to join is ordinary.
        let mut prev_idx: Option<usize> = None;
        let mut prev_is_ord = leading_empty;
        for i in 0..classes.len() {
            let Some(c) = classes[i] else { continue };
            if c == Class::Bin {
                let after_non_operand = match prev_idx {
                    Some(p) => matches!(classes[p], Some(Class::Bin | Class::Op | Class::Rel | Class::Open | Class::Punct)),
                    None => !prev_is_ord,
                };
                if after_non_operand {
                    classes[i] = Some(Class::Ord);
                }
            }
            if matches!(c, Class::Rel | Class::Close | Class::Punct) {
                if let Some(p) = prev_idx.filter(|&p| classes[p] == Some(Class::Bin)) {
                    classes[p] = Some(Class::Ord);
                }
            }
            prev_idx = Some(i);
            prev_is_ord = false;
        }
        if let Some(p) = prev_idx.filter(|&p| classes[p] == Some(Class::Bin)) {
            classes[p] = Some(Class::Ord);
        }

        let mu = ctx.em(self.f) / 18.0;
        let tight = ctx.style >= MathStyle::Script;
        let mut out = MBox { start, end: start, ..MBox::default() };
        let mut last: Option<Class> = if leading_empty { Some(Class::Ord) } else { None };
        let mut only: Option<MBox> = None;
        let mut count = usize::from(leading_empty);
        for (n, class) in nodes.iter().zip(classes.iter()) {
            let mut b = self.node(n, ctx);
            if let (Some(l), Some(r)) = (last, *class) {
                let s = spacing(l, r);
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
            if nodes.len() == 1 && !leading_empty {
                only = Some(b);
            }
            self.shift(b, x, 0.0);
        }
        out.end = self.prims.len();
        // One atom keeps what scripts and accents need to know about it.
        if let (Some(o), 1) = (only, count) {
            out.italic = o.italic;
            out.accent = o.accent;
            out.glyph = o.glyph;
        }
        out
    }

    // ---- glyphs ----

    #[inline]
    fn glyph_box(&mut self, gid: u16, ctx: Ctx, scale: f64) -> MBox {
        let s = self.cache.slot(self.f, gid);
        let start = self.prims.len();
        self.prims.push(Prim::Glyph { x: 0.0, y: 0.0, gid, scale, color: ctx.color });
        MBox {
            w: s.advance as f64 * scale,
            h: (s.y_max as f64).max(0.0) * scale,
            d: (-(s.y_min as f64)).max(0.0) * scale,
            italic: s.italic as f64 * scale,
            accent: s.top_accent().map(|a| a * scale),
            glyph: Some((gid, s.extended)),
            start,
            end: start + 1,
        }
    }

    fn char_glyph(&mut self, ch: char, variant: Variant, ctx: Ctx) -> MBox {
        match glyph_for(self.f, ch, variant) {
            Some(gid) => self.glyph_box(gid, ctx, ctx.u(self.f)),
            None => self.missing(ch, ctx),
        }
    }

    /// A character the font lacks: a raised or lowered digit from the digit it has, and anything
    /// else (Chinese, Cyrillic) as text for the host to draw.
    fn missing(&mut self, ch: char, ctx: Ctx) -> MBox {
        let em = ctx.em(self.f);
        if let Some((gid, up)) = script_char(ch).and_then(|(c, up)| Some((self.f.glyph(c)?, up))) {
            let mut b = self.glyph_box(gid, ctx, ctx.u(self.f) * self.f.c.script_scale);
            let dy = if up { -0.36 } else { 0.15 } * em;
            self.shift(b, 0.0, dy);
            (b.h, b.d, b.glyph) = ((b.h - dy).max(0.0), (b.d + dy).max(0.0), None);
            return b;
        }
        let start = self.prims.len();
        if ch.is_whitespace() || ch.is_control() {
            return MBox::space(em * 0.5, start);
        }
        let w = em * text_width(ch);
        self.prims.push(Prim::Text { x: 0.0, y: 0.0, w, ch, size: em, color: ctx.color });
        MBox { w, h: TEXT_ASCENT * em, d: TEXT_DESCENT * em, start, end: start + 1, ..MBox::default() }
    }

    fn text_str(&mut self, text: &str, variant: Variant, ctx: Ctx) -> MBox {
        let start = self.prims.len();
        let scale = ctx.u(self.f);
        let em = ctx.em(self.f);
        let mut out = MBox { start, end: start, ..MBox::default() };
        let mut count = 0usize;
        let mut last = MBox::default();
        for ch in text.chars() {
            let Some(gid) = glyph_for(self.f, ch, variant) else {
                if ch == ' ' {
                    out.w += em / 3.0;
                    continue;
                }
                let b = self.missing(ch, ctx);
                self.shift(b, out.w, 0.0);
                out.w += b.w;
                out.h = out.h.max(b.h);
                out.d = out.d.max(b.d);
                last = b;
                count += 1;
                continue;
            };
            let slot = self.cache.slot(self.f, gid);
            if ch == ' ' && slot.advance == 0.0 {
                out.w += em / 3.0;
                continue;
            }
            let x = out.w;
            let h = (slot.y_max as f64).max(0.0) * scale;
            let d = (-(slot.y_min as f64)).max(0.0) * scale;
            self.prims.push(Prim::Glyph { x, y: 0.0, gid, scale, color: ctx.color });
            out.h = out.h.max(h);
            out.d = out.d.max(d);
            out.w += slot.advance as f64 * scale;
            count += 1;
            last = MBox {
                italic: slot.italic as f64 * scale,
                accent: slot.top_accent().map(|a| a * scale),
                glyph: Some((gid, slot.extended)),
                ..MBox::default()
            };
        }
        out.end = self.prims.len();
        if count == 1 {
            out.italic = last.italic;
            out.accent = last.accent;
            out.glyph = last.glyph;
        } else if count > 1 {
            out.italic = last.italic;
        }
        out
    }

    fn token(&mut self, t: &Token, ctx: Ctx) -> MBox {
        if t.large && t.text.chars().count() == 1 {
            return self.large_op(t, ctx);
        }
        self.text_str(&t.text, t.variant, ctx)
    }

    /// A large operator: a bigger variant in display style, centred on the axis.
    fn large_op(&mut self, t: &Token, ctx: Ctx) -> MBox {
        let ch = t.text.chars().next().unwrap_or('∑');
        let Some(mut gid) = self.f.glyph(ch) else { return self.text_str(&t.text, t.variant, ctx) };
        if ctx.display() {
            let s = self.cache.slot(self.f, gid);
            let base_h = (s.y_max - s.y_min) as f64;
            let want = self.f.c.display_operator_min_height.max(base_h * 1.3);
            if let Some(Stretched::Glyph(g)) = self.f.stretch(gid, want, true) {
                gid = g;
            }
        }
        let mut b = self.glyph_box(gid, ctx, ctx.u(self.f));
        let shift = (b.h - b.d) / 2.0 - ctx.axis(self.f);
        self.shift(b, 0.0, shift);
        b.h -= shift;
        b.d += shift;
        b.glyph = Some((gid, true));
        b
    }

    /// A delimiter at least `total` pixels tall, centred on the axis. `None` is TeX's null
    /// delimiter: an empty space.
    fn delimiter(&mut self, ch: Option<char>, total: f64, ctx: Ctx) -> MBox {
        let Some(ch) = ch else { return MBox::space(0.12 * ctx.size, self.prims.len()) };
        let Some(gid) = self.f.glyph(ch).or_else(|| self.f.glyph(fallback_char(ch))) else {
            return MBox::space(0.12 * ctx.size, self.prims.len());
        };
        let u = ctx.u(self.f);
        let base = self.cache.slot(self.f, gid);
        let mut b = if (base.y_max - base.y_min) as f64 * u >= total {
            self.glyph_box(gid, ctx, u)
        } else {
            match self.f.stretch(gid, total / u, true) {
                Some(Stretched::Glyph(g)) => self.glyph_box(g, ctx, u),
                Some(Stretched::Assembly { pieces, size, .. }) => self.vertical_assembly(&pieces, size, ctx, u),
                None => self.glyph_box(gid, ctx, u),
            }
        };
        let shift = (b.h - b.d) / 2.0 - ctx.axis(self.f);
        self.shift(b, 0.0, shift);
        b.h -= shift;
        b.d += shift;
        b.plain()
    }

    fn vertical_assembly(&mut self, pieces: &[crate::font::Piece], size: f64, ctx: Ctx, u: f64) -> MBox {
        let start = self.prims.len();
        let mut w = 0.0f64;
        for p in pieces {
            let slot = self.cache.slot(self.f, p.gid);
            let y = -(p.offset - slot.y_min as f64) * u;
            w = w.max(slot.advance as f64 * u);
            self.prims.push(Prim::Glyph { x: 0.0, y, gid: p.gid, scale: u, color: ctx.color });
        }
        MBox { w, h: size * u, d: 0.0, start, end: self.prims.len(), ..MBox::default() }
    }

    /// A glyph stretched sideways to at least `width` pixels (braces, arrows, wide accents).
    fn stretch_h(&mut self, ch: char, width: f64, ctx: Ctx) -> MBox {
        let Some(gid) = self.f.glyph(ch).or_else(|| self.f.glyph(fallback_char(ch))) else {
            return MBox::space(width, self.prims.len());
        };
        let u = ctx.u(self.f);
        let base_slot = self.cache.slot(self.f, gid);
        if base_slot.advance as f64 * u >= width {
            return self.glyph_box(gid, ctx, u);
        }
        match self.f.stretch(gid, width / u, false) {
            Some(Stretched::Glyph(g)) => {
                let mut b = self.glyph_box(g, ctx, u);
                b.accent = None;
                b
            }
            Some(Stretched::Assembly { pieces, size, .. }) => {
                let start = self.prims.len();
                let mut h = 0.0f64;
                let mut d = 0.0f64;
                for p in pieces {
                    let slot = self.cache.slot(self.f, p.gid);
                    h = h.max(slot.y_max as f64 * u);
                    d = d.max(-(slot.y_min as f64) * u);
                    self.prims.push(Prim::Glyph { x: p.offset * u, y: 0.0, gid: p.gid, scale: u, color: ctx.color });
                }
                MBox { w: size * u, h, d, start, end: self.prims.len(), ..MBox::default() }
            }
            None => self.glyph_box(gid, ctx, u),
        }
    }

    // ---- fractions and radicals ----

    #[allow(clippy::too_many_arguments)]
    fn fraction(
        &mut self,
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
        let start = self.prims.len();
        let n = self.node(num, ctx.num());
        let d = self.node(den, ctx.den());
        let c = &self.f.c;
        let t = match rule {
            Some(em) => em * ctx.em(self.f),
            None => ctx.k(self.f, c.fraction_rule_thickness),
        };
        let axis = ctx.axis(self.f);
        let display = ctx.display();
        let (mut up, mut down);
        if t > 0.0 {
            up = ctx.k(self.f, if display { c.fraction_numerator_display_style_shift_up } else { c.fraction_numerator_shift_up });
            down = ctx.k(self.f, if display { c.fraction_denominator_display_style_shift_down } else { c.fraction_denominator_shift_down });
            let gap_n = ctx.k(self.f, if display { c.fraction_num_display_style_gap_min } else { c.fraction_numerator_gap_min });
            let gap_d = ctx.k(self.f, if display { c.fraction_denom_display_style_gap_min } else { c.fraction_denominator_gap_min });
            up = up.max(gap_n + t / 2.0 + axis + n.d);
            down = down.max(gap_d + t / 2.0 - axis + d.h);
        } else {
            up = ctx.k(self.f, if display { c.stack_top_display_style_shift_up } else { c.stack_top_shift_up });
            down = ctx.k(self.f, if display { c.stack_bottom_display_style_shift_down } else { c.stack_bottom_shift_down });
            let gap = ctx.k(self.f, if display { c.stack_display_style_gap_min } else { c.stack_gap_min });
            let have = (up - n.d) - (d.h - down);
            if have < gap {
                up += (gap - have) / 2.0;
                down += (gap - have) / 2.0;
            }
        }
        // TeX's null delimiter space on each side.
        let pad = if open.is_some() || close.is_some() { 0.0 } else { 0.12 * ctx.size };
        let inner = n.w.max(d.w);
        self.shift(n, pad + (inner - n.w) / 2.0, -up);
        self.shift(d, pad + (inner - d.w) / 2.0, down);
        if t > 0.0 {
            self.prims.push(Prim::Rect { x: pad, y: -(axis + t / 2.0), w: inner, h: t, color: ctx.color });
        }
        let b = MBox { w: inner + 2.0 * pad, h: up + n.h, d: down + d.d, start, end: self.prims.len(), ..MBox::default() };
        if open.is_none() && close.is_none() {
            return b;
        }
        // \binom's parentheses: TeX's delim1 or delim2 size, or more if the stack is taller.
        let total = (2.0 * (b.h - axis).max(b.d + axis)).max(if display { 2.39 } else { 1.01 } * ctx.em(self.f));
        let l = self.delimiter(open, total, ctx);
        self.shift(b, l.w, 0.0);
        let r = self.delimiter(close, total, ctx);
        self.shift(r, l.w + b.w, 0.0);
        MBox { w: l.w + b.w + r.w, h: b.h.max(l.h).max(r.h), d: b.d.max(l.d).max(r.d), start, end: self.prims.len(), ..MBox::default() }
    }

    fn radical(&mut self, body: &Node, index: Option<&Node>, ctx: Ctx) -> MBox {
        let start = self.prims.len();
        let b = self.node(body, Ctx { cramped: true, ..ctx });
        let c = &self.f.c;
        let t = ctx.k(self.f, c.radical_rule_thickness);
        let mut gap = ctx.k(self.f, if ctx.display() { c.radical_display_style_vertical_gap } else { c.radical_vertical_gap });
        let want = b.h + b.d + gap + t;
        let u = ctx.u(self.f);
        let surd_gid = self.f.glyph('√').unwrap_or(0);
        let surd_slot = self.cache.slot(self.f, surd_gid);
        let surd = if (surd_slot.y_max - surd_slot.y_min) as f64 * u >= want {
            self.glyph_box(surd_gid, ctx, u)
        } else {
            match self.f.stretch(surd_gid, want / u, true) {
                Some(Stretched::Glyph(g)) => self.glyph_box(g, ctx, u),
                Some(Stretched::Assembly { pieces, size, .. }) => self.vertical_assembly(&pieces, size, ctx, u),
                None => self.glyph_box(surd_gid, ctx, u),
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
        let surd_d = surd.d - lift;
        let surd_total = surd.h + surd.d;
        let mut h = (top + ctx.k(self.f, c.radical_extra_ascender)).max(0.0);
        let mut x = 0.0;
        if let Some(ix) = index {
            let ib = self.node(ix, ctx.with_style(MathStyle::ScriptScript, false));
            let before = ctx.k(self.f, c.radical_kern_before_degree);
            let after = ctx.k(self.f, c.radical_kern_after_degree);
            let raise = c.radical_degree_bottom_raise * surd_total;
            let iy = surd_d - raise;
            h = h.max(-iy + ib.h);
            self.shift(ib, before.max(0.0), iy);
            x = (before + ib.w + after).max(0.0);
        }
        self.shift(surd, x, -lift);
        x += surd.w;
        self.prims.push(Prim::Rect { x, y: -top, w: b.w, h: t, color: ctx.color });
        self.shift(b, x, 0.0);
        MBox { w: x + b.w, h, d: surd_d.max(b.d), start, end: self.prims.len(), ..MBox::default() }
    }

    // ---- scripts and limits ----

    fn scripts(&mut self, base: &Node, sub: Option<&Node>, sup: Option<&Node>, limits: Limits, ctx: Ctx) -> MBox {
        let start = self.prims.len();
        let b = self.node(base, ctx);
        let use_limits = match limits {
            Limits::Limits => true,
            Limits::NoLimits => false,
            Limits::Auto => ctx.display() && movable_limits(base),
        };
        if use_limits {
            let un = sub.map(|n| self.node(n, ctx.sub()));
            let ov = sup.map(|n| self.node(n, ctx.sup()));
            return self.limits_box(start, b, un, ov, ctx);
        }
        let sup_b = sup.map(|n| self.node(n, ctx.sup()));
        let sub_b = sub.map(|n| self.node(n, ctx.sub()));
        let c = &self.f.c;
        // A plain character's scripts sit at fixed heights; anything taller pushes them out.
        let is_char = matches!(b.glyph, Some((_, false)));
        let mut sup_shift = 0.0;
        let mut sub_shift = 0.0;
        if let Some(s) = sup_b {
            let up = ctx.k(self.f, if ctx.cramped { c.superscript_shift_up_cramped } else { c.superscript_shift_up });
            let drop = if is_char { 0.0 } else { b.h - ctx.sup().k(self.f, c.superscript_baseline_drop_max) };
            sup_shift = up.max(drop).max(s.d + ctx.k(self.f, c.superscript_bottom_min));
        }
        if let Some(s) = sub_b {
            let drop = if is_char { 0.0 } else { b.d + ctx.sub().k(self.f, c.subscript_baseline_drop_min) };
            sub_shift = ctx.k(self.f, c.subscript_shift_down).max(drop).max(s.h - ctx.k(self.f, c.subscript_top_max));
        }
        if let (Some(p), Some(s)) = (sup_b, sub_b) {
            let gap = (sup_shift - p.d) - (s.h - sub_shift);
            let min = ctx.k(self.f, c.sub_superscript_gap_min);
            if gap < min {
                sub_shift += min - gap;
                let psi = ctx.k(self.f, c.superscript_bottom_max_with_subscript) - (sup_shift - p.d);
                if psi > 0.0 {
                    sup_shift += psi;
                    sub_shift -= psi;
                }
            }
        }
        // A letter's superscript moves right by its italic correction; a large operator's
        // subscript moves left by it instead.
        let (sup_x, sub_x) = if matches!(b.glyph, Some((_, true))) { (b.w, b.w - b.italic) } else { (b.w + b.italic, b.w) };
        let after = ctx.k(self.f, c.space_after_script);
        let mut h = b.h;
        let mut d = b.d;
        let mut right = b.w;
        if let Some(s) = sup_b {
            h = h.max(sup_shift + s.h);
            right = right.max(sup_x + s.w);
            self.shift(s, sup_x, -sup_shift);
        }
        if let Some(s) = sub_b {
            d = d.max(sub_shift + s.d);
            right = right.max(sub_x + s.w);
            self.shift(s, sub_x, sub_shift);
        }
        MBox { w: right + after, h, d, start, end: self.prims.len(), ..MBox::default() }
    }

    fn prescripts(&mut self, base: &Node, sub: Option<&Node>, sup: Option<&Node>, ctx: Ctx) -> MBox {
        let start = self.prims.len();
        let b = self.node(base, ctx);
        let sup_b = sup.map(|n| self.node(n, ctx.sup()));
        let sub_b = sub.map(|n| self.node(n, ctx.sub()));
        let c = &self.f.c;
        let up = ctx.k(self.f, if ctx.cramped { c.superscript_shift_up_cramped } else { c.superscript_shift_up });
        let sup_shift = sup_b.map_or(0.0, |s| {
            up.max(b.h - ctx.sup().k(self.f, c.superscript_baseline_drop_max)).max(s.d + ctx.k(self.f, c.superscript_bottom_min))
        });
        let sub_shift = sub_b.map_or(0.0, |s| {
            ctx.k(self.f, c.subscript_shift_down)
                .max(b.d + ctx.sub().k(self.f, c.subscript_baseline_drop_min))
                .max(s.h - ctx.k(self.f, c.subscript_top_max))
        });
        let space = ctx.k(self.f, c.space_after_script);
        let lead = sup_b.map_or(0.0, |s| s.w).max(sub_b.map_or(0.0, |s| s.w)) + space;
        let mut h = b.h;
        let mut d = b.d;
        if let Some(s) = sup_b {
            h = h.max(sup_shift + s.h);
            self.shift(s, lead - s.w - space, -sup_shift);
        }
        if let Some(s) = sub_b {
            d = d.max(sub_shift + s.d);
            self.shift(s, lead - s.w - space, sub_shift);
        }
        self.shift(b, lead, 0.0);
        MBox { w: lead + b.w, h, d, start, end: self.prims.len(), ..MBox::default() }
    }

    /// Limits centred above and below a base (a large operator in display style, `\overset`).
    fn limits_box(&mut self, start: usize, b: MBox, under: Option<MBox>, over: Option<MBox>, ctx: Ctx) -> MBox {
        let c = &self.f.c;
        let w = b.w.max(under.map_or(0.0, |u| u.w)).max(over.map_or(0.0, |o| o.w));
        let mut h = b.h;
        let mut d = b.d;
        if let Some(o) = over {
            let shift = ctx.k(self.f, c.upper_limit_baseline_rise_min).max(ctx.k(self.f, c.upper_limit_gap_min) + o.d);
            h = b.h + shift + o.h;
            self.shift(o, (w - o.w) / 2.0 + b.italic / 2.0, -(b.h + shift));
        }
        if let Some(un) = under {
            let shift = ctx.k(self.f, c.lower_limit_baseline_drop_min).max(ctx.k(self.f, c.lower_limit_gap_min) + un.h);
            d = b.d + shift + un.d;
            self.shift(un, (w - un.w) / 2.0 - b.italic / 2.0, b.d + shift);
        }
        self.shift(b, (w - b.w) / 2.0, 0.0);
        MBox { w, h, d, start, end: self.prims.len(), ..MBox::default() }
    }

    // ---- accents, bars and arrows ----

    fn accent_box(&mut self, base: &Node, accent: char, over: bool, stretchy: bool, ctx: Ctx) -> MBox {
        let start = self.prims.len();
        let b = self.node(base, Ctx { cramped: true, ..ctx });
        let ch = if is_stack_char(accent) { accent } else { crate::omml::combining(accent) };
        let ch = if self.f.glyph(ch).is_some() { ch } else { accent };
        let a = if stretchy || is_stack_char(ch) { self.stretch_h(ch, b.w, ctx) } else { self.char_glyph(ch, Variant::Normal, ctx) };
        let u = ctx.u(self.f);
        // Centre the accent's attachment point on the base's.
        let base_at = b.accent.unwrap_or(b.w / 2.0);
        let acc_at = match a.glyph {
            Some((g, _)) => {
                let s = self.cache.slot(self.f, g);
                s.top_accent().map(|v| v * u).unwrap_or((s.x_min as f64 + s.x_max as f64) / 2.0 * u)
            }
            None => a.w / 2.0,
        };
        let x = if a.glyph.is_some() { base_at - acc_at } else { (b.w - a.w) / 2.0 };
        let mut h = b.h;
        let mut d = b.d;
        let gap = ctx.k(self.f, self.f.c.overbar_vertical_gap) / 2.0;
        if over {
            let dy = if is_stack_char(ch) { -(b.h + gap + a.d) } else { -(b.h - ctx.k(self.f, self.f.c.accent_base_height)).max(0.0) };
            h = h.max(-dy + a.h);
            self.shift(a, x, dy);
        } else {
            let dy = b.d + gap + a.h;
            d = d.max(dy + a.d);
            self.shift(a, x, dy);
        }
        MBox { w: b.w, h, d, italic: b.italic, start, end: self.prims.len(), ..MBox::default() }
    }

    fn bar(&mut self, base: &Node, over: bool, ctx: Ctx) -> MBox {
        let start = self.prims.len();
        let b = self.node(base, Ctx { cramped: over || ctx.cramped, ..ctx });
        let c = &self.f.c;
        let mut h = b.h;
        let mut d = b.d;
        if over {
            let t = ctx.k(self.f, c.overbar_rule_thickness);
            let top = b.h + ctx.k(self.f, c.overbar_vertical_gap) + t;
            self.prims.push(Prim::Rect { x: 0.0, y: -top, w: b.w, h: t, color: ctx.color });
            h = top + ctx.k(self.f, c.overbar_extra_ascender);
        } else {
            let t = ctx.k(self.f, c.underbar_rule_thickness);
            let y = b.d + ctx.k(self.f, c.underbar_vertical_gap);
            self.prims.push(Prim::Rect { x: 0.0, y, w: b.w, h: t, color: ctx.color });
            d = y + t + ctx.k(self.f, c.underbar_extra_descender);
        }
        MBox { w: b.w, h, d, start, end: self.prims.len(), ..MBox::default() }
    }

    fn xarrow(&mut self, arrow: char, over: Option<&Node>, under: Option<&Node>, ctx: Ctx) -> MBox {
        let start = self.prims.len();
        let o = over.map(|n| self.node(n, ctx.sup()));
        let u = under.map(|n| self.node(n, ctx.sub()));
        let label = o.map_or(0.0, |b| b.w).max(u.map_or(0.0, |b| b.w));
        let em = ctx.em(self.f);
        let pad = 0.5 * em;
        let mut a = self.stretch_h(arrow, (label + 2.0 * pad).max(em * 1.5), ctx);
        // Centre the arrow on the axis.
        let shift = (a.h - a.d) / 2.0 - ctx.axis(self.f);
        a.h -= shift;
        a.d += shift;
        let w = a.w.max(label + 2.0 * pad);
        let gap = 0.15 * em;
        let mut h = a.h;
        let mut d = a.d;
        if let Some(b) = o {
            let y = -(a.h + gap + b.d);
            h = h.max(-y + b.h);
            self.shift(b, (w - b.w) / 2.0, y);
        }
        if let Some(b) = u {
            let y = a.d + gap + b.h;
            d = d.max(y + b.d);
            self.shift(b, (w - b.w) / 2.0, y);
        }
        self.shift(a, (w - a.w) / 2.0, shift);
        MBox { w, h, d, start, end: self.prims.len(), ..MBox::default() }
    }

    // ---- fences ----

    fn fenced(&mut self, open: Option<char>, close: Option<char>, parts: &[Node], seps: &[char], ctx: Ctx) -> MBox {
        let start = self.prims.len();
        let boxes: Vec<MBox> = parts.iter().map(|p| self.node(p, ctx)).collect();
        let h = boxes.iter().map(|b| b.h).fold(0.0, f64::max);
        let d = boxes.iter().map(|b| b.d).fold(0.0, f64::max);
        // TeX's rule: cover at least 90% of the content, and come within 0.5 em of covering it.
        let axis = ctx.axis(self.f);
        let reach = (h - axis).max(d + axis);
        let total = (2.0 * reach * 0.901).max(2.0 * reach - 0.5 * ctx.em(self.f));
        let l = self.delimiter(open, total, ctx);
        let mut w = l.w;
        let mut oh = l.h;
        let mut od = l.d;
        let n = boxes.len();
        for (i, b) in boxes.into_iter().enumerate() {
            oh = oh.max(b.h);
            od = od.max(b.d);
            self.shift(b, w, 0.0);
            w += b.w;
            if i + 1 < n {
                if let Some(s) = seps.get(i).or(seps.last()).copied() {
                    let sb = self.delimiter(Some(s), total, ctx);
                    oh = oh.max(sb.h);
                    od = od.max(sb.d);
                    self.shift(sb, w, 0.0);
                    w += sb.w;
                }
            }
        }
        let r = self.delimiter(close, total, ctx);
        oh = oh.max(r.h);
        od = od.max(r.d);
        self.shift(r, w, 0.0);
        w += r.w;
        MBox { w, h: oh, d: od, start, end: self.prims.len(), ..MBox::default() }
    }

    // ---- tables ----

    #[allow(clippy::too_many_arguments)]
    fn table(
        &mut self,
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
        let start = self.prims.len();
        let cell_ctx = match kind {
            TableKind::Align | TableKind::Gather => ctx.with_style(MathStyle::Display, false),
            TableKind::Small => ctx.with_style(MathStyle::Script, false),
            _ => ctx.with_style(if ctx.style == MathStyle::Display { MathStyle::Text } else { ctx.style }, false),
        };
        let em = cell_ctx.em(self.f);
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        let cells: Vec<Vec<MBox>> = rows
            .iter()
            .map(|r| {
                r.iter()
                    .enumerate()
                    .map(|(i, n)| {
                        // An aligned equation's right-hand side starts after an empty atom, so `&=`
                        // spaces its relation as `x =` would.
                        if kind == TableKind::Align && i % 2 == 1 {
                            match n {
                                Node::Row(items) => self.row(items, cell_ctx, true),
                                n => self.row(std::slice::from_ref(n), cell_ctx, true),
                            }
                        } else {
                            self.node(n, cell_ctx)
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
                self.shift(c, xs[ci] + dx, y);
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
            rule_v(&mut self.prims, lx, 0.0, total, t, *l == Line::Dashed, ctx.color);
        }
        for (i, l) in row_lines.iter().enumerate().take(rows.len() + 1) {
            if *l == Line::None {
                continue;
            }
            let ly = if i == 0 || i >= rows.len() { row_tops[i.min(rows.len())] } else { row_tops[i] - extra / 2.0 };
            rule_h(&mut self.prims, 0.0, ly, width, t, *l == Line::Dashed, ctx.color);
        }
        // Centre the table on the axis.
        let shift = -(ctx.axis(self.f) + total / 2.0);
        let body = MBox { w: width, h: -shift, d: total + shift, start, end: self.prims.len(), ..MBox::default() };
        self.shift(body, 0.0, shift);
        let mut out = if open.is_some() || close.is_some() {
            let size = body.h + body.d;
            let l = self.delimiter(open, size, ctx);
            self.shift(body, l.w + 0.1 * em, 0.0);
            let r = self.delimiter(close, size, ctx);
            self.shift(r, l.w + body.w + 0.2 * em, 0.0);
            MBox {
                w: l.w + body.w + r.w + 0.2 * em,
                h: body.h.max(l.h).max(r.h),
                d: body.d.max(l.d).max(r.d),
                start,
                end: self.prims.len(),
                ..MBox::default()
            }
        } else {
            body
        };
        // Numbered rows show their numbers at the right.
        if tags.iter().any(Option::is_some) {
            let tx = out.w + 2.0 * em;
            for (i, tag) in tags.iter().enumerate() {
                let (Some(tag), Some(base)) = (tag, baselines.get(i)) else { continue };
                let t = self.tag_box(tag, ctx.with_style(MathStyle::Text, false));
                self.shift(t, tx, base + shift);
                out.w = out.w.max(tx + t.w);
            }
            out.end = self.prims.len();
        }
        out
    }

    // ---- boxes, circles and strikes ----

    #[allow(clippy::too_many_arguments)]
    fn enclose(
        &mut self,
        body: &Node,
        notations: &[Notation],
        color: Option<u32>,
        background: Option<u32>,
        pad: f64,
        label: Option<&Node>,
        ctx: Ctx,
    ) -> MBox {
        let start = self.prims.len();
        // Reserve a slot before the body so the background always paints underneath its content.
        let bg_slot = background.map(|bg| {
            let idx = self.prims.len();
            self.prims.push(Prim::Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0, color: Some(bg) });
            idx
        });
        let b = self.node(body, ctx);
        let em = ctx.em(self.f);
        let strikes_only = notations.iter().all(|n| {
            matches!(
                n,
                Notation::UpStrike | Notation::DownStrike | Notation::HorizontalStrike | Notation::VerticalStrike | Notation::UpArrow
            )
        });
        let p = if strikes_only { 0.0 } else { pad * em };
        let t = 0.067 * em;
        let line = color.or(ctx.color);
        let (mut w, top, bottom) = (b.w + 2.0 * p, b.h + p, b.d + p);
        let mut h = top;
        let mut d = bottom;
        if let Some(idx) = bg_slot {
            self.prims[idx] = Prim::Rect { x: 0.0, y: -top, w, h: top + bottom, color: background };
        }
        self.shift(b, p, 0.0);
        for n in notations {
            match n {
                Notation::Box | Notation::RoundedBox => {
                    self.prims.push(Prim::Rect { x: 0.0, y: -top, w, h: t, color: line });
                    self.prims.push(Prim::Rect { x: 0.0, y: bottom - t, w, h: t, color: line });
                    self.prims.push(Prim::Rect { x: 0.0, y: -top, w: t, h: top + bottom, color: line });
                    self.prims.push(Prim::Rect { x: w - t, y: -top, w: t, h: top + bottom, color: line });
                }
                Notation::Top => self.prims.push(Prim::Rect { x: 0.0, y: -top, w, h: t, color: line }),
                Notation::Bottom => self.prims.push(Prim::Rect { x: 0.0, y: bottom - t, w, h: t, color: line }),
                Notation::Left => self.prims.push(Prim::Rect { x: 0.0, y: -top, w: t, h: top + bottom, color: line }),
                Notation::Right => self.prims.push(Prim::Rect { x: w - t, y: -top, w: t, h: top + bottom, color: line }),
                Notation::Circle => {
                    let (rx, ry) = (w / 2.0 * 1.2, (top + bottom) / 2.0 * 1.2);
                    self.prims.push(Prim::Ellipse { cx: w / 2.0, cy: (bottom - top) / 2.0, rx, ry, width: t, color: line });
                    h = h.max(top + (ry - (top + bottom) / 2.0));
                    d = d.max(bottom + (ry - (top + bottom) / 2.0));
                }
                Notation::UpStrike | Notation::UpArrow => {
                    self.prims.push(Prim::Line { x1: p, y1: bottom, x2: p + b.w, y2: -top, width: t, color: line })
                }
                Notation::DownStrike => self.prims.push(Prim::Line { x1: p, y1: -top, x2: p + b.w, y2: bottom, width: t, color: line }),
                Notation::HorizontalStrike => self.prims.push(Prim::Rect { x: 0.0, y: -ctx.axis(self.f) - t / 2.0, w, h: t, color: line }),
                Notation::VerticalStrike => {
                    self.prims.push(Prim::Rect { x: w / 2.0 - t / 2.0, y: -top, w: t, h: top + bottom, color: line })
                }
            }
        }
        if notations.contains(&Notation::UpArrow) {
            // \cancelto: an arrowhead at the top right rotated ±0.45 rad from the strike direction,
            // computed via unit vectors to avoid pulling in libm trig tables.
            const COS_A: f64 = 0.900_447_102_352_676_9; // cos(0.45)
            const SIN_A: f64 = 0.434_965_534_111_230_2; // sin(0.45)
            let (tx, ty) = (p + b.w, -top);
            let head = 0.25 * em;
            let dx = b.w.max(0.01);
            let dy = top + bottom;
            let inv = 1.0 / (dx * dx + dy * dy).sqrt();
            let (ux, uy) = (dx * inv, dy * inv);
            for sgn in [1.0, -1.0] {
                let s = sgn * SIN_A;
                self.prims.push(Prim::Line {
                    x1: tx,
                    y1: ty,
                    x2: tx - head * (ux * COS_A - uy * s),
                    y2: ty + head * (uy * COS_A + ux * s),
                    width: t,
                    color: line,
                });
            }
            if let Some(l) = label {
                let lb = self.node(l, ctx.sup());
                self.shift(lb, tx + 0.05 * em, ty - 0.05 * em);
                w = w.max(tx + 0.05 * em + lb.w);
                h = h.max(-ty + 0.05 * em + lb.h);
            }
        }
        MBox { w, h, d, start, end: self.prims.len(), ..MBox::default() }
    }
}

/// Space between two atoms in mu (eighteenths of an em), from TeX's table: 1 thin, 2 medium,
/// 3 thick; negative values only apply in display and text style.
#[inline]
fn spacing(left: Class, right: Class) -> i8 {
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
    T[left as usize][right as usize]
}

/// The glyph for `ch` drawn in `variant`, or the plain character if the font lacks the styled one.
#[inline]
fn glyph_for(f: &MathFont, ch: char, variant: Variant) -> Option<u16> {
    if variant == Variant::Italic {
        if let Some(g) = f.italic_ascii_glyph(ch) {
            return Some(g);
        }
    }
    if variant != Variant::Normal {
        let styled = to_alphanumeric(ch, variant);
        if let Some(g) = f.glyph(styled) {
            return Some(g);
        }
    }
    f.glyph(ch).or_else(|| f.glyph(fallback_char(ch)))
}

/// A character to draw instead of one the font doesn't have.
#[inline]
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

/// How far text the host draws reaches above and below its baseline, in ems.
const TEXT_ASCENT: f64 = 0.85;
const TEXT_DESCENT: f64 = 0.2;

/// About how wide a text font draws `ch`, in ems: the host lays nothing out, so the room is a guess
/// (exact for Chinese, Japanese and Korean, which fill a square).
fn text_width(ch: char) -> f64 {
    match ch as u32 {
        0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0x1F300.. => 1.0,
        _ if ch.is_uppercase() => 0.7,
        _ => 0.55,
    }
}

/// The character a superscript or subscript one is a small form of, and whether it's raised.
fn script_char(ch: char) -> Option<(char, bool)> {
    let digit = |n: u32| char::from_digit(n, 10);
    Some(match ch {
        '¹' => ('1', true),
        '²' => ('2', true),
        '³' => ('3', true),
        'ⁿ' => ('n', true),
        'ⁱ' => ('i', true),
        '⁰' | '⁴'..='⁹' => (digit(ch as u32 - 0x2070)?, true),
        '₀'..='₉' => (digit(ch as u32 - 0x2080)?, false),
        '⁺'..='⁾' => (['+', '\u{2212}', '=', '(', ')'][(ch as usize) - 0x207A], true),
        '₊'..='₎' => (['+', '\u{2212}', '=', '(', ')'][(ch as usize) - 0x208A], false),
        _ => return None,
    })
}

/// Whether a base takes limits above and below in display style.
fn movable_limits(n: &Node) -> bool {
    match n {
        Node::Tok(t) => t.large && !t.text.chars().next().is_some_and(is_integral),
        Node::Class { limits, .. } => *limits,
        Node::Style { body, .. } => movable_limits(body),
        Node::Row(v) if v.len() == 1 => movable_limits(&v[0]),
        _ => false,
    }
}

/// Braces, brackets and arrows over or under something sit a gap away, rather than on its
/// x-height as an accent does.
fn is_stack_char(ch: char) -> bool {
    matches!(ch, '\u{23DC}'..='\u{23E1}' | '\u{23B4}' | '\u{23B5}' | '\u{2190}'..='\u{21FF}' | '\u{27F5}'..='\u{27FF}' | '\u{2961}'..='\u{2970}')
}

fn rule_v(prims: &mut Vec<Prim>, x: f64, y0: f64, y1: f64, t: f64, dashed: bool, color: Option<u32>) {
    if !dashed {
        prims.push(Prim::Rect { x, y: y0, w: t, h: y1 - y0, color });
        return;
    }
    let mut y = y0;
    while y < y1 {
        prims.push(Prim::Rect { x, y, w: t, h: (t * 4.0).min(y1 - y), color });
        y += t * 7.0;
    }
}

fn rule_h(prims: &mut Vec<Prim>, x0: f64, y: f64, x1: f64, t: f64, dashed: bool, color: Option<u32>) {
    if !dashed {
        prims.push(Prim::Rect { x: x0, y: y - t / 2.0, w: x1 - x0, h: t, color });
        return;
    }
    let mut x = x0;
    while x < x1 {
        prims.push(Prim::Rect { x, y: y - t / 2.0, w: (t * 4.0).min(x1 - x), h: t, color });
        x += t * 7.0;
    }
}

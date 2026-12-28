//! Makes a table look like the PDF's. However its cells were found, this reads the row and
//! column boundaries, borders, shading and text positions off the page, and sets the text in
//! each cell at the offset it had there.
use super::{
    absorb, grid_edges, inside, is_marker, lines, median, overlap_x, overlap_y, union, BBox, BorderSpec, PageBox, Piece, Rule, TableBuild,
};
use office_core::drawing::Rgb;
use office_core::model::Align;

/// Word and LibreOffice set text on an exact line four fifths of the way down it.
const ASCENT: f64 = 0.8;
const WHITE: Rgb = Rgb(255, 255, 255);
/// The most cell margin to write; the rest of an offset becomes the paragraph's indent.
const MARGIN: f64 = 5.4;

/// How a cell's text is set, in points.
#[derive(Clone, Debug)]
pub(super) struct CellLook {
    pub line: f64,
    pub after: f64,
    pub align: Option<Align>,
    pub paragraphs: Vec<CellParagraph>,
}

#[derive(Clone, Debug)]
pub(super) struct CellParagraph {
    /// Its lines, as a range of the cell's.
    pub from: usize,
    pub to: usize,
    pub before: f64,
    pub start: f64,
    pub end: f64,
    /// How much further in its first line starts than the others.
    pub first: f64,
    /// Whether each line ends in a line break. The others wrap there by themselves.
    pub breaks: Vec<bool>,
}

/// The lines a table can take borders from: drawn rules, and the outlines of boxes.
pub(super) fn strokes(rules: &[Rule], boxes: &[PageBox], paint: &[PageBox]) -> Vec<Rule> {
    let mut out: Vec<Rule> = rules.iter().copied().filter(|r| r.b.w.min(r.b.h) <= 4.0 && r.b.w.max(r.b.h) >= 4.0).collect();
    // White lines, which show only between shaded cells.
    out.extend(paint.iter().filter(|p| p.b.w.min(p.b.h) <= 4.0 && p.fill == Some(WHITE)).map(|p| Rule { b: p.b, color: p.fill }));
    for x in boxes.iter().filter(|x| x.stroke.is_some()) {
        let (b, t) = (x.b, x.stroke_width);
        if b.w.min(b.h) <= 4.0 {
            out.push(Rule { b, color: x.stroke });
            continue;
        }
        let mut side = |x, y, w, h| out.push(Rule { b: BBox { x, y, w, h }, color: None });
        side(b.x, b.y - t / 2.0, b.w, t);
        side(b.x, b.bottom() - t / 2.0, b.w, t);
        side(b.x - t / 2.0, b.y, t, b.h);
        side(b.right() - t / 2.0, b.y, t, b.h);
        for r in out.iter_mut().rev().take(4) {
            r.color = x.stroke;
        }
    }
    out
}

pub(super) fn horizontal(r: &Rule) -> bool {
    r.b.w > r.b.h
}
pub(super) fn mid_y(r: &Rule) -> f64 {
    r.b.y + r.b.h * 0.5
}
fn mid_x(r: &Rule) -> f64 {
    r.b.x + r.b.w * 0.5
}
fn top(p: &Piece) -> f64 {
    p.baseline - p.size * 0.78
}
fn bottom(p: &Piece) -> f64 {
    p.baseline + p.size * 0.22
}

/// The pieces of a cell as one piece per line, wide gaps kept as spaces.
fn cell_lines(mut pieces: Vec<Piece>, gaps: &mut usize) -> Vec<Piece> {
    // A bullet can be drawn larger, or off the baseline of the text it's beside.
    let text: Vec<(BBox, f64)> = pieces.iter().filter(|p| !is_marker(&p.text())).map(|p| (p.b, p.baseline)).collect();
    for p in pieces.iter_mut().filter(|p| p.text().trim().chars().count() == 1 && is_marker(&p.text())) {
        let y = p.b.y + p.b.h * 0.5;
        let beside = text.iter().filter(|(b, _)| b.x >= p.b.right() - 1.0 && y > b.y - 2.0 && y < b.bottom() + 2.0);
        if let Some((_, baseline)) = beside.min_by(|a, b| (a.0.y + a.0.h * 0.5 - y).abs().total_cmp(&(b.0.y + b.0.h * 0.5 - y).abs())) {
            p.baseline = *baseline;
        }
    }
    let mut rows = lines(pieces, &[]);
    for p in rows.iter_mut().flatten().filter(|p| p.text_at.is_some()) {
        // The line is its text's size, not the marker's.
        if let Some(s) = p.spans.last() {
            (p.size, p.baseline) = (s.size, s.baseline);
        }
    }
    rows.into_iter()
        .filter_map(|mut line| {
            if line.iter().filter(|p| p.rtl).count() * 2 > line.len() {
                line.reverse();
            }
            let mut line = line.into_iter();
            let mut first = line.next()?;
            for piece in line {
                let gap = if first.rtl { first.b.x - piece.b.right() } else { piece.b.x - first.b.right() };
                let start = piece.b.x;
                if first.text_at.is_none() && is_marker(&first.text()) && !first.rtl {
                    // `absorb` puts a tab after a marker.
                    let size = piece.size;
                    let baseline = piece.baseline;
                    absorb(&mut first, piece, gap.max(size), true);
                    (first.text_at, first.size, first.baseline) = (Some(start), size, baseline);
                    continue;
                }
                let extra = (gap / (first.size.max(1.0) * 0.27)).round().clamp(1.0, 60.0) as usize - 1;
                let before = first.text();
                if gap > first.size * 1.2 && !before.trim_end().ends_with(['$', '€', '£', '.', ':', '_', '…', '%']) {
                    *gaps += 1;
                }
                if let Some(last) = first.spans.last_mut() {
                    last.text.extend(std::iter::repeat_n('\u{A0}', extra));
                    last.text.push(' ');
                }
                absorb(&mut first, piece, gap, false);
            }
            Some(first)
        })
        .collect()
}

/// Painted areas in the order they were painted, found by height: a page can have thousands.
struct Shades<'a> {
    top: f64,
    /// Those that reach into each `BAND` of height from `top` on.
    bands: Vec<Vec<&'a PageBox>>,
}

impl<'a> Shades<'a> {
    const BAND: f64 = 8.0;

    fn new(shades: &[&'a PageBox]) -> Self {
        let wide = || shades.iter().copied().filter(|s| s.b.w.min(s.b.h) > 2.5);
        let (top, bottom) = wide().fold((f64::MAX, f64::MIN), |(t, b), s| (t.min(s.b.y), b.max(s.b.bottom())));
        // (Nothing is drawn past the longest page a PDF can have.)
        let count = if top <= bottom { ((bottom - top) / Self::BAND).min(4000.0) as usize + 1 } else { 0 };
        let at = |y: f64| (((y - top) / Self::BAND) as usize).min(count.saturating_sub(1));
        // Many areas as high as a very long page would fill every band: look through them all instead.
        let held: usize = wide().map(|s| at(s.b.bottom()) - at(s.b.y) + 1).sum();
        let count = if held > 200_000 { 1 } else { count };
        let at = |y: f64| at(y).min(count.saturating_sub(1));
        let mut bands = vec![Vec::new(); count];
        for s in wide() {
            for band in &mut bands[at(s.b.y)..=at(s.b.bottom())] {
                band.push(s);
            }
        }
        Self { top, bands }
    }

    /// The color on top at a point.
    fn at(&self, x: f64, y: f64) -> Option<Rgb> {
        let band = ((y - self.top) / Self::BAND).max(0.0) as usize;
        self.bands.get(band.min(self.bands.len().checked_sub(1)?))?.iter().rev().find(|s| inside(s.b, x, y))?.fill
    }

    /// The color most of a cell is painted, however many boxes it took: whichever box lies on top
    /// at points spread over it. White is the page's own.
    fn of(&self, cell: BBox) -> Option<Rgb> {
        const SIDE: usize = 5;
        let mut found: Vec<(Rgb, usize)> = Vec::new();
        for i in 0..SIDE * SIDE {
            let x = cell.x + cell.w * ((i % SIDE) as f64 + 0.5) / SIDE as f64;
            let y = cell.y + cell.h * ((i / SIDE) as f64 + 0.5) / SIDE as f64;
            let Some(color) = self.at(x, y) else { continue };
            match found.iter_mut().find(|f| f.0 == color) {
                Some(f) => f.1 += 1,
                None => found.push((color, 1)),
            }
        }
        found.into_iter().max_by_key(|f| f.1).filter(|f| f.1 * 2 > SIDE * SIDE).map(|f| f.0).filter(|c| c.hex() != "FFFFFF")
    }
}

/// The value most of `values` share, to within a point, and how many do.
fn shared(values: &[f64]) -> (f64, usize) {
    values
        .iter()
        .map(|v| (*v, values.iter().filter(|w| (*w - v).abs() <= 1.0).count()))
        .fold((0.0, 0), |best, x| if x.1 > best.1 { x } else { best })
}

/// The boundary between two rows (or columns) of text ending at `lo` and starting at `hi`: the
/// longest line drawn between them, or else an edge of some shading, or else halfway.
fn boundary(lo: f64, hi: f64, drawn: &[(f64, f64)], edges: &[f64]) -> f64 {
    let mid = (lo + hi) * 0.5;
    let (a, b) = (lo.min(mid) - 2.0, hi.max(mid) + 2.0);
    let mut best: Option<(f64, f64)> = None;
    for &(at, len) in drawn.iter().filter(|d| d.0 >= a && d.0 <= b) {
        if best.is_none_or(|(_, l)| len > l + 0.5) {
            best = Some((at, len));
        }
    }
    if let Some((at, _)) = best {
        return at;
    }
    edges.iter().copied().filter(|&e| e >= a && e <= b).min_by(|x, y| (x - mid).abs().total_cmp(&(y - mid).abs())).unwrap_or(mid)
}

/// Total length drawn at each height (or, for uprights, at each position across).
fn drawn(rules: &[Rule], flat: bool, within: BBox) -> Vec<(f64, f64)> {
    let mut at: Vec<(f64, f64)> = rules
        .iter()
        .filter(|r| horizontal(r) == flat)
        .filter_map(|r| {
            let len = if flat { overlap_x(r.b, within) } else { overlap_y(r.b, within) };
            (len > 0.0).then(|| (if flat { mid_y(r) } else { mid_x(r) }, len))
        })
        .collect();
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (p, len) in at {
        match out.last_mut() {
            Some(last) if p - last.0 <= 1.0 => last.1 += len,
            _ => out.push((p, len)),
        }
    }
    out
}

/// Keeps boundaries in order, at least `gap` apart.
fn spread(v: &mut [f64], gap: f64) {
    for i in 1..v.len() {
        v[i] = v[i].max(v[i - 1] + gap);
    }
}

/// Fills in the extents of rows or columns with nothing of their own from their neighbors.
fn fill_gaps(ext: Vec<Option<(f64, f64)>>) -> Option<Vec<(f64, f64)>> {
    let known: Vec<usize> = (0..ext.len()).filter(|&i| ext[i].is_some()).collect();
    if known.is_empty() {
        return None;
    }
    Some(
        (0..ext.len())
            .map(|i| {
                if let Some(e) = ext[i] {
                    return e;
                }
                let before = known.iter().rev().find(|&&k| k < i);
                let after = known.iter().find(|&&k| k > i);
                match (before, after) {
                    (Some(&a), Some(&b)) => {
                        let (lo, hi) = (ext[a].unwrap().1, ext[b].unwrap().0);
                        let step = (hi - lo) / (b - a - 1) as f64;
                        (lo + step * (i - a - 1) as f64, lo + step * (i - a) as f64)
                    }
                    (Some(&a), None) => (ext[a].unwrap().1 + 12.0 * (i - a - 1) as f64, ext[a].unwrap().1 + 12.0 * (i - a) as f64),
                    (None, Some(&b)) => (ext[b].unwrap().0 - 12.0 * (b - i) as f64, ext[b].unwrap().0 - 12.0 * (b - i - 1) as f64),
                    _ => (0.0, 0.0),
                }
            })
            .collect(),
    )
}

/// Reads the table's looks off the page. `ys` are its row boundaries when a drawn grid gave them.
pub(super) fn dress(table: &mut TableBuild, ys: Option<Vec<f64>>, strokes: &[Rule], boxes: &[PageBox]) {
    let (nr, nc) = (table.rows.len(), table.edges.len() - 1);
    let mut typed = Vec::new();
    for cell in table.rows.iter_mut().flatten() {
        cell.pieces.retain(|p| {
            let text = p.text();
            let line = p.b.w >= 12.0 && text.trim().len() >= 3 && text.trim().chars().all(|c| c == '_');
            if line {
                typed.push(Rule { b: BBox { x: p.b.x, y: p.baseline + p.size * 0.1, w: p.b.w, h: 0.5 }, color: None });
            }
            !line
        });
    }
    let mut gaps = 0;
    typed.extend_from_slice(strokes);
    let strokes = &typed[..];
    for cell in table.rows.iter_mut().flatten() {
        if cell.text_direction.is_none() {
            cell.pieces = cell_lines(std::mem::take(&mut cell.pieces), &mut gaps);
        }
    }
    let mut cells = Vec::new();
    for (r, row) in table.rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if !cell.covered && !cell.pieces.is_empty() {
                cells.push((r, c, cell.row_span.max(1) as usize, cell.col_span.max(1) as usize, &cell.pieces));
            }
        }
    }
    let Some(text) = cells.iter().flat_map(|c| c.4).map(|p| BBox { y: top(p), h: p.size, ..p.b }).reduce(union) else { return };
    let size = median(cells.iter().flat_map(|c| c.4).map(|p| p.size)).unwrap_or(10.0);
    let near = |b: BBox| {
        b.right() > text.x - 24.0 && b.x < text.right() + 24.0 && b.bottom() > text.y - size * 1.6 && b.y < text.bottom() + size * 1.6
    };
    // A line right under one piece of text, as wide as it, underlines it.
    let hugs = |r: &Rule, p: &Piece| {
        horizontal(r)
            && mid_y(r) > p.baseline
            && mid_y(r) - p.baseline <= p.size * 0.22
            && (r.b.x - p.b.x).abs() <= p.size * 0.5
            && (r.b.right() - p.b.right()).abs() <= p.size * 0.5
    };
    let pieces: Vec<&Piece> = cells.iter().flat_map(|c| c.4).collect();
    let shades: Vec<&PageBox> = boxes.iter().filter(|x| x.fill.is_some() && near(x.b)).collect();
    let shaded = Shades::new(&shades);
    // A sliver of a cell's own shading isn't a line.
    let blends = |r: &Rule| {
        if r.color == Some(WHITE) {
            // It parts shaded cells, unless more white lies on top.
            // Look beside it: cells painted one by one can leave a gap under the line.
            let shown = |x: f64, y: f64| shaded.at(x, y).is_some_and(|fill| Some(fill) != r.color);
            let (x, y, off) = (r.b.x, r.b.y, 2.0 + r.b.w.min(r.b.h));
            // White padding has shading on one side at most.
            return (1..8)
                .filter(|i| {
                    let t = *i as f64 / 8.0;
                    if horizontal(r) {
                        shown(x + r.b.w * t, y - off + r.b.h) && shown(x + r.b.w * t, y + off)
                    } else {
                        shown(x - off + r.b.w, y + r.b.h * t) && shown(x + off, y + r.b.h * t)
                    }
                })
                .count()
                < 4;
        }
        let slack = BBox { x: r.b.x - 1.0, y: r.b.y - 1.0, w: r.b.w + 2.0, h: r.b.h + 2.0 };
        r.color.is_some() && shades.iter().any(|s| s.fill == r.color && overlap_x(s.b, slack) > 0.0 && overlap_y(s.b, slack) > 0.0)
    };
    let rules: Vec<Rule> = strokes.iter().copied().filter(|r| near(r.b) && !pieces.iter().any(|p| hugs(r, p)) && !blends(r)).collect();

    let flat = drawn(&rules, true, text);
    let grid = ys.is_some();
    let ys = match ys {
        Some(ys) => ys,
        None => {
            let rows = (0..nr)
                .map(|r| {
                    let extent = |all: bool| {
                        let from = cells.iter().filter(|c| c.0 == r && (all || c.2 == 1)).flat_map(|c| c.4.first()).map(top);
                        let to = cells.iter().filter(|c| c.0 + c.2 == r + 1 && (all || c.2 == 1)).flat_map(|c| c.4.last()).map(bottom);
                        Some((from.reduce(f64::min)?, to.reduce(f64::max)?))
                    };
                    extent(false).or_else(|| extent(true).filter(|e| e.1 > e.0))
                })
                .collect();
            let Some(rows) = fill_gaps(rows) else { return };
            let wide: Vec<(f64, f64)> = flat.iter().copied().filter(|d| d.1 >= text.w * 0.5).collect();
            let edges: Vec<f64> = shades.iter().flat_map(|x| [x.b.y, x.b.bottom()]).collect();
            let outer = |at: f64, above: bool| {
                let reach = |v: &f64| if above { *v <= at + 1.5 && *v >= at - size * 1.5 } else { *v >= at - 1.5 && *v <= at + size * 1.5 };
                let closest = |it: &mut dyn Iterator<Item = f64>| it.filter(reach).min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
                closest(&mut wide.iter().map(|d| d.0)).or_else(|| closest(&mut edges.iter().copied())).unwrap_or(if above {
                    at - 1.0
                } else {
                    at + 1.0
                })
            };
            let mut ys = vec![outer(rows[0].0, true)];
            ys.extend(rows.windows(2).map(|w| boundary(w[0].1, w[1].0, &flat, &edges)));
            ys.push(outer(rows[nr - 1].1, false));
            spread(&mut ys, 1.0);
            ys
        }
    };
    // Text set hard against the bottom of its row makes Word's row a little taller. Move that
    // boundary down instead, so that the rows after it stay in place.
    let mut ys = ys;
    #[allow(clippy::needless_range_loop)]
    for r in 1..nr {
        let line = |ps: &[Piece]| ps.windows(2).map(|w| w[1].baseline - w[0].baseline).filter(|p| *p > size * 0.7).reduce(f64::min);
        let need = cells
            .iter()
            .filter(|c| c.0 + c.2 == r)
            .filter_map(|c| Some(c.4.last()?.baseline + (1.0 - ASCENT) * line(c.4)?))
            .reduce(f64::max);
        let limit = cells.iter().filter(|c| c.0 == r).filter_map(|c| c.4.first()).map(|p| p.baseline - p.size * 0.75).reduce(f64::min);
        if let Some(need) = need {
            ys[r] = ys[r].max(need.min(limit.unwrap_or(f64::MAX)).min(ys[r] + 1.5));
        }
        // Lines set close together leave no room above the first: take it from the row before.
        let first = |c: &(usize, usize, usize, usize, &Vec<Piece>)| Some(c.4.first()?.baseline - ASCENT * line(c.4)? - 0.5);
        if let Some(from) = cells.iter().filter(|c| c.0 == r).filter_map(first).reduce(f64::min) {
            ys[r] = ys[r].min(from.max(need.unwrap_or(f64::MIN)).max(ys[r] - 2.5));
        }
    }
    let frame = BBox { y: ys[0], h: ys[nr] - ys[0], ..text };

    if !grid {
        let cols = (0..nc)
            .map(|c| {
                cells
                    .iter()
                    .filter(|k| k.1 == c && k.3 == 1)
                    .flat_map(|k| k.4)
                    .map(|p| (p.b.x, p.b.right()))
                    .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            })
            .collect();
        let Some(cols) = fill_gaps(cols) else { return };
        let up = drawn(&rules, false, frame);
        let within = |r: &&Rule| horizontal(r) && mid_y(r) >= ys[0] - 3.0 && mid_y(r) <= ys[nr] + 3.0;
        // Where shading or a line under some of the columns starts and stops.
        let mut stops: Vec<f64> = rules.iter().filter(within).flat_map(|r| [r.b.x, r.b.right()]).collect();
        stops.extend(shades.iter().filter(|x| overlap_y(x.b, frame) > 0.0).flat_map(|x| [x.b.x, x.b.right()]));
        let left = stops.iter().chain(up.iter().map(|u| &u.0)).copied().filter(|&x| x <= cols[0].0 + 1.5 && x > cols[0].0 - 40.0);
        let right =
            stops.iter().chain(up.iter().map(|u| &u.0)).copied().filter(|&x| x >= cols[nc - 1].1 - 1.5 && x < cols[nc - 1].1 + 40.0);
        let mut xs = vec![left.reduce(f64::min).unwrap_or(cols[0].0 - 1.0)];
        xs.extend((1..nc).map(|c| {
            // Where the fewest cells stick out over the edge: one wide heading doesn't move it.
            let ends: Vec<f64> = cells.iter().filter(|k| k.1 + k.3 == c).flat_map(|k| k.4).map(|p| p.b.right()).collect();
            let starts: Vec<f64> = cells.iter().filter(|k| k.1 == c).flat_map(|k| k.4).map(|p| p.b.x).collect();
            if ends.is_empty() || starts.is_empty() || cols[c - 1].1 <= cols[c].0 {
                return boundary(cols[c - 1].1, cols[c].0, &up, &stops);
            }
            let over = |x: f64| ends.iter().filter(|e| **e > x + 0.5).count() + starts.iter().filter(|s| **s < x - 0.5).count();
            let mut tries: Vec<f64> = ends.iter().chain(&starts).copied().collect();
            tries.sort_by(f64::total_cmp);
            let least = tries.iter().map(|x| over(*x)).min().unwrap_or(0);
            let best = |x: &&f64| over(**x) == least;
            match (tries.iter().find(best), tries.iter().rev().find(best)) {
                (Some(lo), Some(hi)) => boundary(*lo, *hi, &up, &stops),
                _ => boundary(cols[c - 1].1, cols[c].0, &up, &stops),
            }
        }));
        xs.push(right.reduce(f64::max).unwrap_or(cols[nc - 1].1 + 1.0));
        spread(&mut xs, 2.0);
        table.edges = xs;
    }
    let xs = &table.edges;
    let borders = |flat: bool| {
        let some: Vec<Rule> = rules.iter().copied().filter(|r| horizontal(r) == flat).collect();
        if flat {
            grid_edges(&some, &ys, xs, true)
        } else {
            grid_edges(&some, xs, &ys, false)
        }
    };
    let (across, down) = (borders(true), borders(false));

    // Where most of each column's cells line up: by their left edges, right edges or middles.
    let modes: Vec<[(f64, usize); 3]> = (0..nc)
        .map(|c| {
            let col: Vec<&Piece> = cells.iter().filter(|k| k.1 == c && k.3 == 1).flat_map(|k| k.4).collect();
            let at = |f: &dyn Fn(&Piece) -> f64| shared(&col.iter().map(|p| f(p)).collect::<Vec<_>>());
            [at(&|p| p.b.x), at(&|p| p.b.right()), at(&|p| p.b.x + p.b.w * 0.5)]
        })
        .collect();
    // A label merged over rows shaded differently would paint them all one color. Its text fits its
    // first row, and nothing is drawn under it, so the rows can be cells of their own.
    let tall: Vec<(usize, usize, usize, usize, f64, f64)> =
        cells.iter().filter(|c| c.2 > 1).filter_map(|c| Some((c.0, c.1, c.2, c.3, top(c.4.first()?), bottom(c.4.last()?)))).collect();
    for (r, c, rs, cs, from, to) in tall {
        let row = |k: usize| BBox { x: xs[c], y: ys[k], w: xs[c + cs] - xs[c], h: ys[k + 1] - ys[k] };
        let Some(at) = (r..r + rs).find(|&k| from >= ys[k] - 2.0 && to <= ys[k + 1] + 2.0) else { continue };
        let own = shaded.of(row(at));
        if (r..r + rs).all(|k| shaded.of(row(k)) == own) {
            continue;
        }
        let pieces = std::mem::take(&mut table.rows[r][c].pieces);
        for row in &mut table.rows[r..r + rs] {
            for (d, cell) in row[c..c + cs].iter_mut().enumerate() {
                cell.covered = d > 0;
                cell.row_span = 1;
                cell.col_span = if d == 0 { cs as u32 } else { 1 };
            }
        }
        table.rows[at][c].pieces = pieces;
    }
    let bounds = BBox { x: xs[0], y: ys[0], w: xs[nc] - xs[0], h: ys[nr] - ys[0] };
    // Word adds the border over a row to its least height, so ask for the height without it.
    let tops: Vec<f64> = (0..nr).map(|r| across[r].iter().flatten().map(|s| s.width_pt).fold(0.0, f64::max)).collect();
    // A border lies below its row's edge, where the PDF's line lies across it.
    for (y, top) in ys.iter_mut().zip(&tops) {
        *y -= top * 0.5;
    }
    for r in 0..nr {
        for c in 0..nc {
            let cell = &mut table.rows[r][c];
            if cell.covered {
                continue;
            }
            let (rs, cs) = (cell.row_span.max(1) as usize, cell.col_span.max(1) as usize);
            let (r1, c1) = ((r + rs).min(nr), (c + cs).min(nc));
            let b = BBox { x: xs[c], y: ys[r], w: xs[c1] - xs[c], h: ys[r1] - ys[r] };
            // Word draws a side whole, so it needs a line along at least half of it.
            let most = |v: Vec<Option<BorderSpec>>| {
                let some = v.iter().flatten().count();
                let half = some * 2 >= v.len();
                v.into_iter().flatten().next().filter(|_| half)
            };
            cell.borders = Some([
                most((c..c1).map(|k| across[r][k]).collect()),
                most((r..r1).map(|k| down[c1][k]).collect()),
                most((c..c1).map(|k| across[r1][k]).collect()),
                most((r..r1).map(|k| down[c][k]).collect()),
            ]);
            cell.fill = shaded.of(b);
            if cell.text_direction.is_some() {
                continue;
            }
            for p in &mut cell.pieces {
                let line = strokes.iter().any(|r| hugs(r, p));
                for s in p.spans.iter_mut().filter(|s| s.underline) {
                    s.underline = line
                        || rules
                            .iter()
                            .any(|r| horizontal(r) && r.b.w < p.b.w * 0.9 && mid_y(r) > p.baseline && mid_y(r) - p.baseline < p.size * 0.2);
                }
            }
            place(cell, b, tops[r], if cs == 1 { Some(&modes[c]) } else { None });
        }
    }
    // The rows a cell runs on into carry its sides and shading.
    for r in 0..nr {
        for c in 0..nc {
            let (rs, fill, borders) = (table.rows[r][c].row_span as usize, table.rows[r][c].fill, table.rows[r][c].borders);
            if table.rows[r][c].covered || rs < 2 {
                continue;
            }
            let (end, wide) = ((r + rs).min(nr), table.rows[r][c].col_span.max(1) as usize);
            for (k, row) in table.rows.iter_mut().enumerate().take(end).skip(r + 1) {
                let below = &mut row[c];
                below.fill = fill;
                below.col_span = wide as u32;
                below.borders = borders.map(|[_, right, bottom, left]| [None, right, bottom.filter(|_| k + 1 == end), left]);
            }
            if let Some(b) = &mut table.rows[r][c].borders {
                b[2] = None;
            }
        }
    }
    table.row_heights = ys.windows(2).zip(&tops).map(|(w, top)| Some((w[1] - w[0] - top).max(1.0))).collect();
    table.explicit_borders = true;
    table.bbox = bounds;
    table.strain = Strain::of(table, &ys, &rules, gaps);
}

/// How wide Word will draw a line, if its font's widths are known.
fn will_be(line: &Piece) -> Option<f64> {
    let last = line.spans.last()?;
    let tail = last.text.chars().rev().take_while(|c| c.is_whitespace()).count() as f64;
    let all: Option<f64> = line.spans.iter().map(|s| Some(super::fonts::natural(s)? + s.spacing * s.text.chars().count() as f64)).sum();
    Some(all? - tail * (last.size * 0.25 + last.spacing))
}

/// Spaces a cell's letters so that its lines come out as wide as they are on the page.
fn track(lines: &mut [Piece]) {
    let (mut wide, mut drawn, mut letters) = (0.0, 0.0, 0);
    for line in lines.iter() {
        for (i, s) in line.spans.iter().enumerate() {
            let Some(w) = super::fonts::natural(s) else { return };
            let text = if i + 1 == line.spans.len() { s.text.trim_end() } else { &s.text };
            // The space after the last word isn't drawn.
            wide += w - (s.text.chars().count() - text.chars().count()) as f64 * s.size * 0.25;
            letters += text.chars().count();
        }
        drawn += line.b.w;
    }
    let size = lines[0].size;
    if letters < 3 || drawn <= 0.0 {
        return;
    }
    // Letters set much narrower than they are: smaller ones, before they run into each other.
    let mut scale = 1.0;
    if drawn - wide < size * -0.05 * letters as f64 {
        scale = ((drawn + size * 0.03 * letters as f64) / wide).clamp(0.7, 1.0);
        scale = (size * scale * 2.0).floor() / 2.0 / size;
    }
    let mut gap = (drawn - wide * scale) / letters as f64;
    let right = lines.iter().map(|l| l.b.right()).fold(f64::MIN, f64::max);
    let mut justified = false;
    if scale == 1.0
        && lines.len() >= 3
        && lines[..lines.len() - 1].iter().filter(|l| (l.b.right() - right).abs() <= 1.0).count() * 4 >= (lines.len() - 1) * 3
    {
        justified = true;
        // Justified lines are stretched between words; the tightest one shows the letters' own spacing.
        let each = lines.iter().filter_map(|l| {
            let wide: f64 = l.spans.iter().filter_map(super::fonts::natural).sum();
            let n = l.spans.iter().map(|s| s.text.chars().count()).sum::<usize>();
            (n >= 4).then_some((l.b.w - wide) / n as f64)
        });
        gap = each.reduce(f64::min).unwrap_or(0.0).max(size * -0.03);
    }
    if gap.abs() >= size * 0.15 {
        return;
    }
    for s in lines.iter_mut().flat_map(|l| &mut l.spans) {
        s.spacing = gap;
        s.size *= scale;
    }
    if justified || lines.len() < 2 {
        return;
    }
    // In another font some lines come out wider and some narrower. Where that shows, each line
    // gets the spacing that gives it its own width.
    let each: Vec<Option<f64>> = lines
        .iter()
        .map(|l| {
            let last = l.spans.last()?;
            let wide: Option<f64> = l.spans.iter().map(super::fonts::natural).sum();
            let tail = last.text.chars().rev().take_while(|c| c.is_whitespace()).count();
            let n = l.spans.iter().map(|s| s.text.chars().count()).sum::<usize>().checked_sub(tail).filter(|n| *n >= 4)?;
            Some((l.b.w - wide? + tail as f64 * last.size * 0.25) / n as f64)
        })
        .collect();
    let off = |g: &f64| (g - gap).abs();
    if each.iter().flatten().map(off).fold(0.0, f64::max) > size * 0.012 {
        for (l, g) in lines.iter_mut().zip(each) {
            if let Some(g) = g.filter(|g| off(g) < size * 0.08) {
                l.spans.iter_mut().for_each(|s| s.spacing = g);
            }
        }
    }
}

/// How badly a table explains the part of the page it covers. Of two readings of the same table,
/// the one with less strain is likelier to look like the page.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Strain {
    /// The length of the lines drawn there, and of those no border of the table follows.
    pub drawn: f64,
    pub lost: f64,
    /// Wide gaps between words of one cell.
    pub gaps: usize,
    /// Rows of numbers sharing one row of the table.
    pub joined: usize,
    /// Rows that hold only the rest of a sentence.
    pub torn: usize,
    pub words: usize,
}

impl Strain {
    fn of(table: &TableBuild, ys: &[f64], rules: &[Rule], gaps: usize) -> Strain {
        let (nr, nc, xs) = (table.rows.len(), table.edges.len() - 1, &table.edges);
        let mut owner = vec![(0, 0); nr * nc];
        for (r, row) in table.rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate().filter(|(_, cell)| !cell.covered) {
                for y in r..(r + cell.row_span.max(1) as usize).min(nr) {
                    for x in c..(c + cell.col_span.max(1) as usize).min(nc) {
                        owner[y * nc + x] = (r, c);
                    }
                }
            }
        }
        let at = |v: &[f64], x: f64| v[1..v.len() - 1].partition_point(|e| *e <= x);
        let near = |v: &[f64], x: f64| {
            (0..v.len()).filter(|&i| (v[i] - x).abs() <= 3.5).min_by(|&i, &j| (v[i] - x).abs().total_cmp(&(v[j] - x).abs()))
        };
        let mut s = Strain { gaps, ..Strain::default() };
        for rule in rules {
            let flat = horizontal(rule);
            let (along, across) = if flat { (&xs[..], ys) } else { (ys, &xs[..]) };
            let (first, last) = (across[0], across[across.len() - 1]);
            let (start, stop, place) =
                if flat { (rule.b.x, rule.b.right(), mid_y(rule)) } else { (rule.b.y, rule.b.bottom(), mid_x(rule)) };
            let (from, to) = (start.max(along[0]), stop.min(along[along.len() - 1]));
            if to - from < 3.0 || place < first - 3.5 || place > last + 3.5 {
                continue;
            }
            s.drawn += to - from;
            let line = near(across, place);
            let steps = ((to - from) / 6.0).ceil().clamp(1.0, 400.0);
            let missed = (0..steps as usize).filter(|k| {
                let Some(line) = line else { return true };
                if line == 0 || line + 1 == across.len() {
                    return false;
                }
                let k = at(along, from + (to - from) * (*k as f64 + 0.5) / steps);
                let (a, b) = if flat { ((line - 1) * nc + k, line * nc + k) } else { (k * nc + line - 1, k * nc + line) };
                owner[a] == owner[b]
            });
            s.lost += missed.count() as f64 / steps * (to - from);
        }
        for row in &table.rows {
            let digits = |p: &Piece| p.spans.iter().any(|s| s.text.contains(|c: char| c.is_ascii_digit()));
            let mut numbers: Vec<(usize, f64)> = Vec::new();
            for (i, cell) in row.iter().enumerate().filter(|(_, c)| c.row_span <= 1 && c.text_direction.is_none()) {
                numbers.extend(cell.pieces.iter().filter(|p| digits(p)).map(|p| (i, p.baseline)));
            }
            let mut shared: Vec<f64> = Vec::new();
            for &(c, y) in &numbers {
                if !shared.iter().any(|v| (v - y).abs() <= 1.5) && numbers.iter().any(|l| l.0 != c && (l.1 - y).abs() <= 1.5) {
                    shared.push(y);
                }
            }
            s.joined += shared.len().saturating_sub(1);
            let mut full = row.iter().filter(|c| !c.pieces.is_empty());
            if let (Some(one), None) = (full.next(), full.next()) {
                s.torn += one.pieces[0].text().trim().starts_with(char::is_lowercase) as usize;
            }
            s.words += row.iter().flat_map(|c| &c.pieces).map(|p| p.text().split_whitespace().count()).sum::<usize>();
        }
        s
    }

    pub(super) fn score(&self) -> f64 {
        let n = (self.words as f64).sqrt().max(1.0);
        self.lost / self.drawn.max(60.0) + (self.gaps as f64 * 0.5 + self.joined as f64 + self.torn as f64) / n
    }
}

/// Sets a cell's text at the offset from the cell's corner that it has on the page.
fn place(cell: &mut super::CellBuild, b: BBox, border: f64, column: Option<&[(f64, usize); 3]>) {
    if cell.pieces.is_empty() {
        cell.margins = Some([0.0; 4]);
        let one = CellParagraph { from: 0, to: 0, before: 0.0, start: 0.0, end: 0.0, first: 0.0, breaks: vec![] };
        cell.look = Some(CellLook { line: (b.h - 3.0).clamp(1.0, 10.0), after: 0.0, align: None, paragraphs: vec![one] });
        return;
    }
    track(&mut cell.pieces);
    let ps = &cell.pieces;
    let first = &ps[0];
    // Not the largest: a bullet can be drawn at twice the size of its text.
    let size = median(ps.iter().map(|p| p.size)).unwrap_or(10.0);
    let rtl = ps.iter().filter(|p| p.rtl).count() * 2 > ps.len();
    let (left, right) = ps.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.b.x), a.1.max(p.b.right())));
    let (mid, middle) = ((left + right) * 0.5, b.x + b.w * 0.5);
    let range = |f: &dyn Fn(&Piece) -> f64| {
        let v = ps.iter().map(f).fold((f64::MAX, f64::MIN), |a, x| (a.0.min(x), a.1.max(x)));
        v.1 - v.0
    };
    let mut ragged = [range(&|p| p.b.x), range(&|p| p.b.right()), range(&|p| p.b.x + p.b.w * 0.5)];
    if ps.len() >= 3 {
        // The first line of a paragraph on the left can start further in or out than the rest.
        let rest = ps[1..].iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.b.x), a.1.max(p.b.x)));
        if rest.1 - rest.0 <= 1.0 && ragged[2].min(ragged[1]) > 0.8 {
            ragged[0] = 0.0;
        }
    }
    // 0 is left, 1 right, 2 centered. Several lines show it themselves; otherwise the column does.
    let own = (ps.len() > 1)
        .then(|| (0..3).min_by(|&i, &j| ragged[i].total_cmp(&ragged[j])).unwrap())
        .filter(|&i| ragged[i] <= 1.5 && ragged.iter().any(|v| *v > 3.0));
    let by_column = column.and_then(|m| {
        let at = [left, right, mid];
        let fits: Vec<usize> = (0..3).filter(|&i| m[i].1 >= 2 && (m[i].0 - at[i]).abs() <= 1.0).collect();
        fits.into_iter().max_by(|&i, &j| m[i].1.cmp(&m[j].1).then(j.cmp(&i)))
    });
    let listed = ps.iter().any(|p| p.text_at.is_some());
    let centered = (mid - middle).abs() <= 2.0 && left - b.x > 2.0 && !listed;
    let kind = if listed {
        0
    } else {
        own.or(by_column).unwrap_or(if centered {
            2
        } else if b.right() - right < (left - b.x) * 0.5 {
            1
        } else {
            0
        })
    };

    let steps: Vec<f64> = ps.windows(2).map(|w| w[1].baseline - w[0].baseline).collect();
    let pitch = steps.iter().copied().filter(|p| *p > size * 0.7 && *p < size * 1.7).reduce(f64::min);
    // The room a line and the next word would take. A line ends in a break when they fit the cell.
    // Word also wraps after a dash.
    let head = |p: &Piece| {
        let text = p.text();
        let word = text.split_whitespace().next().unwrap_or("");
        let upto = word.char_indices().find(|(i, c)| *i > 0 && matches!(c, '-' | '–' | '—')).map_or(word.len(), |(i, c)| i + c.len_utf8());
        p.first_word_width() * word[..upto].chars().count() as f64 / word.chars().count().max(1) as f64
    };
    let will: Vec<f64> = ps.iter().map(|p| will_be(p).unwrap_or(p.b.w)).collect();
    let most: Vec<f64> = ps.windows(2).enumerate().map(|(i, w)| will[i] + size * 0.25 + head(&w[1])).collect();
    let closed = cell.borders.is_some_and(|b| b[1].is_some() && b[3].is_some());
    let justified = kind == 0 && !rtl && ps.len() >= 3 && {
        let own = &ps[..ps.len() - 1];
        own.iter().filter(|p| (p.b.right() - right).abs() <= 1.0).count() * 4 >= own.len() * 3
    };
    let ends = |i: usize| {
        if justified {
            // Stretched to the edge, unless its paragraph ends there.
            return right - ps[i].b.right() > 2.0;
        }
        // By the page's own widths. Only a drawn side says how wide the cell was.
        let took = ps[i].b.w + size * 0.25 + head(&ps[i + 1]);
        let widest = ps.iter().map(|p| p.b.w).fold(0.0, f64::max);
        let inside = if kind == 0 { b.right() - ps[i].b.x - 6.0 } else { b.w - 8.0 };
        took < (widest * 1.06).max(if closed { inside * 0.95 } else { 0.0 })
    };
    // Where paragraphs start: after a wider gap, at a list marker, or at a new indent.
    let mut starts = vec![0];
    for i in 1..ps.len() {
        let from = *starts.last().unwrap();
        let body = if i - 1 == from { ps[from].text_at.unwrap_or(ps[i].b.x) } else { ps[i - 1].b.x };
        let moved = kind == 0
            && !rtl
            && ((ps[i].b.x - body).abs() > 1.5
                || (i - 1 == from && ps[from].text_at.is_none() && (ps[i].b.x - ps[from].b.x).abs() > 1.5 && ends(from)));
        if steps[i - 1] > pitch.unwrap_or(0.0) + 0.6 || ps[i].text_at.is_some() || moved {
            starts.push(i);
        }
    }
    let above = first.baseline - b.y - border;
    let below = b.bottom() - ps.last().unwrap().baseline;
    let line = pitch.unwrap_or_else(|| (size * 1.15).min(above / ASCENT).min(below.max(0.0) / (1.0 - ASCENT)).max(size * 0.9));

    let widest = ps.iter().filter(|p| !p.text().trim().contains(' ')).map(|p| p.b.w).fold(0.0, f64::max);
    let mut paragraphs = Vec::new();
    for (n, &from) in starts.iter().enumerate() {
        let to = starts.get(n + 1).copied().unwrap_or(ps.len());
        let own = &ps[from..to];
        let mut breaks: Vec<bool> = (from..to - 1).map(&ends).collect();
        let head = own[0].b.x;
        let body = if kind != 0 || rtl {
            own.iter().map(|p| p.b.x).fold(f64::MAX, f64::min)
        } else {
            own.get(1).map_or(own[0].text_at.unwrap_or(head), |p| p.b.x)
        };
        let edge = own.iter().map(|p| p.b.right()).fold(f64::MIN, f64::max);
        let shift = |i: usize| if kind == 0 && !rtl { ps[i].b.x - body } else { 0.0 };
        let need = if justified { edge - body } else { (from..to).map(|i| will[i] + shift(i)).fold(0.0, f64::max) };
        // A line whose next word would fit in the room the others need has to be told to end.
        if !justified {
            for i in from..to - 1 {
                breaks[i - from] |= most[i] + shift(i) < need * 1.04 + 1.0;
            }
        }
        let limit = (from..to - 1).zip(&breaks).filter(|(_, ends)| !**ends).map(|(i, _)| most[i] + shift(i)).reduce(f64::min);
        // Between the room the lines need and the most they can have before a word moves up a line;
        // a line on its own spills past the cell's edge rather than wrap in a wider font.
        let room = match limit {
            // Justified text reaches the cell's edge, so its room is exactly its width.
            Some(_) if justified => need.max(widest * 1.06) + 0.5,
            Some(limit) => need + (limit - need).clamp(0.0, need * 0.12) * 0.5,
            None => need * 1.08 + 1.0,
        };
        let wraps = limit.is_some();
        let fit = |v: f64| if wraps { v } else { v.min(0.0) };
        let mid = own.iter().map(|p| p.b.x + p.b.w * 0.5).sum::<f64>() / own.len() as f64;
        let (start, end) = match kind {
            0 => (body - b.x, fit(b.right() - body - room)),
            1 => (fit(right - b.x - room), b.right() - right),
            _ => {
                let shift = if (mid - middle).abs() < 0.6 { 0.0 } else { (mid - middle) * 2.0 };
                let slack = fit((b.w - shift.abs() - room) * 0.5);
                (shift.max(0.0) + slack, (-shift).max(0.0) + slack)
            }
        };
        let before = if n == 0 { (above - line * ASCENT).max(0.0) } else { (steps[from - 1] - line).max(0.0) };
        paragraphs.push(CellParagraph { from, to, before, start, end, first: if kind == 0 && !rtl { head - body } else { 0.0 }, breaks });
    }
    let least = |f: &dyn Fn(&CellParagraph) -> f64| paragraphs.iter().map(f).fold(MARGIN, f64::min).max(0.0);
    let margins = [least(&|p| p.start + p.first.min(0.0)), least(&|p| p.end)];
    for p in &mut paragraphs {
        p.start -= margins[0];
        p.end -= margins[1];
    }
    let align = match kind {
        0 if justified => Some(Align::Justify),
        0 => rtl.then_some(Align::Left),
        1 => Some(Align::Right),
        _ => Some(Align::Center),
    };
    cell.margins = Some([0.0, margins[1], 0.0, margins[0]]);
    cell.look = Some(CellLook { line, after: (below - line * (1.0 - ASCENT) - 0.25).max(0.0), align, paragraphs });
}

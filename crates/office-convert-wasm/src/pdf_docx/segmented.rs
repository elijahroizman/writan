//! Some PDFs draw a separate horizontal stroke for each column but omit the vertical
//! lines. Use repeated stroke endpoints to recover column boundaries before joining
//! adjacent text. Only take a region when the text and the strokes agree.
use super::{BBox, CellBuild, Piece, Rule, TableBuild, TableHint};

pub(super) fn extract(pieces: &mut Vec<Piece>, hints: &[TableHint], rules: &[Rule]) -> Vec<TableBuild> {
    let mut out = Vec::new();
    for hint in hints.iter().filter(|h| !h.drawn && h.rows.len() >= 4).take(64) {
        let [left, top, right, bottom] = hint.bbox;
        let mut strokes: Vec<_> = rules
            .iter()
            .map(|r| r.b)
            .filter(|b| {
                b.w >= 5.0
                    && b.h <= 4.0
                    && b.w > b.h * 2.0
                    && b.y >= top - 30.0
                    && b.y <= bottom + 10.0
                    && b.right() >= left
                    && b.x <= right
            })
            .collect();
        if strokes.len() < 8 {
            continue;
        }
        strokes.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        let mut bands: Vec<Vec<BBox>> = Vec::new();
        for b in strokes {
            if bands.last().is_none_or(|row| b.y - row[0].y > 0.75) {
                bands.push(Vec::new())
            }
            bands.last_mut().unwrap().push(b);
        }
        for band in &mut bands {
            band.sort_by(|a, b| a.x.total_cmp(&b.x))
        }
        let full = |row: &&Vec<BBox>| {
            row[0].x <= left + 3.0
                && row.last().unwrap().right() >= right - 3.0
                && row.windows(2).all(|w| (w[0].right() - w[1].x).abs() <= 4.0)
        };
        let lines: Vec<_> = bands.iter().filter(full).collect();
        if !(3..=5).contains(&lines.len()) {
            continue;
        }
        let (first, sep) = (lines[0], lines[1]);
        let Some(last) = lines[2..].iter().rev().find(|z| {
            z.len() == sep.len() && z.iter().zip(sep).all(|(a, b)| (a.x - b.x).abs() < 3.0 && (a.right() - b.right()).abs() < 3.0)
        }) else {
            continue;
        };
        let y0 = first[0].y;
        let y1 = sep[0].y;
        let y2 = last[0].y + last[0].h;
        if !(3..=32).contains(&sep.len())
            || (y0 - top).abs() > 28.0
            || !(8.0..=84.0).contains(&(y1 - y0))
            || y2 - y1 < 25.0
            || (y2 - bottom).abs() > (bottom - top) * 0.5 + 6.0
        {
            continue;
        }
        let mut edges = vec![sep[0].x];
        edges.extend(sep.windows(2).map(|w| (w[0].right() + w[1].x) * 0.5));
        edges.push(sep.last().unwrap().right());
        if edges.windows(2).any(|w| w[1] - w[0] < 4.0) {
            continue;
        }
        let bbox = BBox { x: edges[0], y: y0, w: edges.last().unwrap() - edges[0], h: y2 - y0 };
        let inside = |p: &Piece| super::inside(bbox, p.b.x + p.b.w * 0.5, p.baseline);
        let mut selected: Vec<_> = pieces.iter().filter(|p| inside(p)).collect();
        if selected.iter().any(|p| p.rtl || p.ocr || p.b.x < bbox.x - 3.0 || p.b.right() > bbox.right() + 3.0) {
            continue;
        }
        selected.sort_by(|a, b| a.baseline.total_cmp(&b.baseline).then(a.b.x.total_cmp(&b.b.x)));
        let split = selected.partition_point(|p| p.baseline <= y1 + sep[0].h);
        let (header, body) = selected.split_at(split);
        let mut groups: Vec<_> = bands.iter().filter(|z| z[0].y > y0 + 3.0 && z[0].y < y1 - 3.0).map(Vec::as_slice).collect();
        let parent: Vec<BBox>;
        if groups.is_empty() && first.len() < sep.len() && first.len() >= 2 {
            // A parent cell may be indicated only by the length of its top border.
            let first_row_end = header.first().map_or(y0, |p| p.baseline + 1.0);
            parent = first
                .iter()
                .filter(|b| column(&edges, b.x + 3.0) < column(&edges, b.right() - 3.0))
                .map(|b| BBox { y: first_row_end, h: 0.0, ..*b })
                .collect();
            if parent.is_empty() {
                continue;
            }
            groups.push(&parent);
        }
        if groups.len() > 3 {
            continue;
        }
        if let Some(tables) = rebuild(header, body, edges, bbox, &groups, rules, hint) {
            pieces.retain(|p| !inside(p));
            out.extend(tables);
        }
    }
    out
}

fn column(edges: &[f64], x: f64) -> usize {
    edges.partition_point(|&e| e <= x).saturating_sub(1).min(edges.len() - 2)
}

fn rebuild(
    header: &[&Piece],
    body: &[&Piece],
    mut edges: Vec<f64>,
    bbox: BBox,
    groups: &[&[BBox]],
    rules: &[Rule],
    hint: &TableHint,
) -> Option<Vec<TableBuild>> {
    // A narrow gutter between column groups sometimes has a stroke of its own.
    let center = |p: &Piece| p.b.x + p.b.w * 0.5;
    for c in (1..edges.len() - 2).rev() {
        if !body.iter().chain(header).any(|p| column(&edges, center(p)) == c) && edges[c + 1] - edges[c] <= bbox.w * 0.065 {
            edges[c] = (edges[c] + edges[c + 1]) * 0.5;
            edges.remove(c + 1);
        }
    }
    let n = edges.len() - 1;
    if n < 3 || header.len() < n {
        return None;
    }
    let mut rows: Vec<Vec<CellBuild>> = Vec::new();
    let mut base = f64::NEG_INFINITY;
    for &p in body {
        if p.baseline - base > p.size * 0.35 {
            if rows.len() >= 4096 / n {
                return None;
            }
            rows.push(vec![CellBuild::empty(); n]);
            base = p.baseline;
        }
        let a = column(&edges, (p.b.x + 3.0).min(center(p)));
        let z = column(&edges, (p.b.right() - 3.0).max(center(p)));
        let row = rows.last_mut()?;
        if row[a..=z].iter().any(|cell| !cell.pieces.is_empty()) {
            return None;
        }
        if a == z {
            row[a].pieces.push(p.clone());
            continue;
        }
        // PDFium can put adjacent right-aligned values in a single run. Only split
        // a single styled span with exactly one numeric token per crossed cell.
        if p.spans.len() != 1 {
            return None;
        }
        let values: Vec<_> = p.spans[0].text.split_whitespace().collect();
        if values.len() != z - a + 1 {
            return None;
        }
        for (c, value) in (a..=z).zip(values) {
            if !value.contains(|ch: char| ch.is_ascii_digit()) || value.contains(char::is_alphabetic) {
                return None;
            }
            let mut part = p.clone();
            part.spans[0].text = value.to_string();
            part.b.x = p.b.x.max(edges[c]);
            part.b.w = p.b.right().min(edges[c + 1]) - part.b.x;
            row[c].pieces.push(part);
        }
    }
    // A wrapped label can look like a section title. Require independent agreement
    // on the complete row text, including the label continuation.
    let mut joined: Vec<Vec<CellBuild>> = Vec::new();
    for row in rows {
        if let Some(prev) = joined.last_mut() {
            if row.iter().filter(|c| !c.pieces.is_empty()).count() == 1 && prev.iter().filter(|c| !c.pieces.is_empty()).count() >= 2 {
                let key: String = prev
                    .iter()
                    .zip(&row)
                    .flat_map(|(a, b)| a.pieces.iter().chain(&b.pieces))
                    .flat_map(|p| &p.spans)
                    .flat_map(|s| s.text.chars())
                    .filter(|c| !c.is_whitespace())
                    .collect();
                // Short labels leave space for more words and often introduce a new section.
                let wraps = prev.iter().zip(&row).enumerate().any(|(c, (a, b))| {
                    a.pieces
                        .last()
                        .zip(b.pieces.first())
                        .is_some_and(|(x, y)| y.baseline - x.baseline <= 1.5 * y.size && x.b.w >= (edges[c + 1] - edges[c]) * 0.6)
                });
                if wraps && hint.rows.contains(&key) {
                    for (a, b) in prev.iter_mut().zip(row) {
                        a.pieces.extend(b.pieces)
                    }
                    continue;
                }
            }
        }
        joined.push(row);
    }
    let mut rows = joined;
    let dense = rows.iter().filter(|r| r.iter().filter(|c| !c.pieces.is_empty()).count() * 4 >= n * 3).count();
    if dense < 3 || dense * 2 < rows.len() || rows.len() > hint.rows.len() * 2 + 4 {
        return None;
    }

    // The short rules under group titles delimit the parent cells. A label outside
    // these groups (often the first column) spans all remaining header levels.
    let mut headings = vec![vec![CellBuild::empty(); n]; groups.len() + 1];
    let mut pending = header.to_vec();
    for (i, band) in groups.iter().enumerate() {
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut end = f64::NEG_INFINITY;
        for b in *band {
            let a = column(&edges, b.x + 3.0);
            let z = column(&edges, b.right() - 3.0);
            if let Some(prev) = ranges.last_mut() {
                if prev.1 + 1 == a && a == z && b.x - end < 3.0 {
                    prev.1 = z;
                    end = b.right();
                    continue;
                }
            }
            ranges.push((a, z));
            end = b.right();
        }
        for (a, z) in ranges {
            if a >= z || headings[i][a..=z].iter().any(|c| c.covered || !c.pieces.is_empty()) {
                return None;
            }
            let cell = &mut headings[i][a];
            pending.retain(|&p| {
                if p.baseline <= band[0].bottom() && (a..=z).contains(&column(&edges, center(p))) {
                    cell.pieces.push(p.clone());
                    false
                } else {
                    true
                }
            });
            if cell.pieces.is_empty() {
                return None;
            }
            cell.col_span = (z - a + 1) as u32;
            for c in &mut headings[i][a + 1..=z] {
                c.covered = true
            }
        }
    }
    for c in 0..n {
        let start = headings.iter().rposition(|r| r[c].covered || !r[c].pieces.is_empty()).map_or(0, |i| i + 1);
        let cell = &mut headings[start][c];
        cell.pieces = pending.iter().filter(|p| column(&edges, center(p)) == c).map(|p| (**p).clone()).collect();
        if cell.pieces.is_empty() {
            return None;
        }
        cell.row_span = (groups.len() + 1 - start) as u32;
        for r in &mut headings[start + 1..] {
            r[c].covered = true
        }
    }
    // Split repeated panels only when the same header repeats across a vertical divider.
    let titles: Vec<String> = headings[0].iter().map(|c| c.pieces.iter().map(Piece::text).collect()).collect();
    let width = (2..=n / 2).find(|&k| {
        n.is_multiple_of(k)
            && groups.is_empty()
            && titles.chunks(k).all(|part| part == &titles[..k])
            && (k..n).step_by(k).all(|c| {
                rules
                    .iter()
                    .any(|r| r.b.h > r.b.w * 2.0 && (r.b.x - edges[c]).abs() < 3.0 && r.b.y >= bbox.y - 1.0 && r.b.y < bbox.bottom())
            })
    });
    if width.is_none() && groups.is_empty() && header.len() == n {
        return None;
    }
    headings.append(&mut rows);
    let width = width.unwrap_or(n);
    Some(
        (0..n)
            .step_by(width)
            .map(|c| TableBuild {
                edges: edges[c..=c + width].to_vec(),
                rows: headings.iter().map(|r| r[c..c + width].to_vec()).collect(),
                row_heights: Vec::new(),
                ruled_h: false,
                ruled_v: false,
                explicit_borders: false,
                bbox: BBox { x: edges[c], w: edges[c + width] - edges[c], ..bbox },
                strain: Default::default(),
            })
            .collect(),
    )
}

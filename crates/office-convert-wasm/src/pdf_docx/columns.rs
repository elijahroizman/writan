//! Columns of text side by side, for pages followed line by line ([`set_lines`]): each stretch of a
//! page with other columns than the one above it is a section, as in a document made in Word.
use office_word::Section;

use super::*;

/// How a stretch of the document is laid out: its page, and the columns its text runs down.
pub(super) struct Frame {
    pub page: Geometry,
    /// Each column's left and right edges.
    pub columns: Vec<(f64, f64)>,
    /// It starts under the one before, on the same page.
    pub continuous: bool,
    /// How far under it that is.
    pub gap: f64,
}

impl Frame {
    pub fn one(page: &Geometry) -> Frame {
        Frame { page: page.clone(), columns: vec![(page.left, page.width - page.right)], continuous: false, gap: 1.0 }
    }

    /// The page as if column `slot` was all of it.
    pub fn slot(&self, slot: usize) -> Geometry {
        let (left, right) = self.columns[slot];
        Geometry { left, right: self.page.width - right, ..self.page.clone() }
    }

    pub fn section(&self) -> Section {
        let mut section = self.page.section();
        if self.continuous {
            section.start = "continuous".into();
        }
        if self.columns.len() > 1 {
            section.columns = self.columns.len() as u32;
            let next = |i: usize| self.columns.get(i + 1).map_or(0.0, |n: &(f64, f64)| n.0 - self.columns[i].1);
            section.column_widths =
                self.columns.iter().enumerate().map(|(i, c)| (Emu::from_points(c.1 - c.0), Emu::from_points(next(i).max(0.0)))).collect();
        }
        section
    }

    fn like(&self, columns: &[(f64, f64)]) -> bool {
        self.columns.len() == columns.len()
            && self.columns.iter().zip(columns).all(|(a, b)| (a.0 - b.0).abs() < 3.0 && (a.1 - b.1).abs() < 3.0)
    }
}

/// How many lines of text there are in some items.
fn rows(items: &[&Item]) -> usize {
    items
        .iter()
        .map(|i| match &i.kind {
            ItemKind::Para(lines) => lines.len(),
            ItemKind::Table(table) => table.rows.len(),
            _ => 1,
        })
        .sum()
}

/// The columns a page's items sit in, left to right, or none.
fn find(items: &[&Item], min_gap: f64, depth: usize) -> Vec<(f64, f64)> {
    let boxes: Vec<(BBox, usize)> = items.iter().enumerate().map(|(i, item)| (item.b, i)).collect();
    let Some(cut) = (boxes.len() > 1 && depth < 2).then(|| column_cut(&boxes, min_gap)).flatten() else { return Vec::new() };
    let left: Vec<&Item> = items.iter().copied().filter(|i| i.b.right() <= cut).collect();
    let right: Vec<&Item> = items.iter().copied().filter(|i| i.b.x >= cut).collect();
    if left.is_empty() || right.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for side in [left, right] {
        // Parts of a column are columns only with some text in each.
        let parts = if rows(&side) >= 12 { find(&side, min_gap, depth + 1) } else { Vec::new() };
        // (By their middles: some lines go past where most of them end.)
        let few = |c: &(f64, f64)| {
            rows(
                &side
                    .iter()
                    .copied()
                    .filter(|i| (c.0..c.1).contains(&(i.b.x + i.b.w * 0.5)) && i.b.w < (c.1 - c.0) * 1.3)
                    .collect::<Vec<_>>(),
            ) < 6
        };
        if parts.is_empty() || parts.iter().any(few) {
            out.push(extent(&side));
        } else {
            out.extend(parts);
        }
    }
    out
}

/// From where most of some items' lines start to where most of them end.
fn extent(items: &[&Item]) -> (f64, f64) {
    let lines: Vec<BBox> =
        items.iter().flat_map(|i| if let ItemKind::Para(l) = &i.kind { l.iter().map(|p| p.b).collect() } else { vec![i.b] }).collect();
    let usual = |of: &dyn Fn(&BBox) -> f64, outer: &dyn Fn(f64, f64) -> f64| {
        let mut at: Vec<f64> = lines.iter().map(of).collect();
        at.sort_by(f64::total_cmp);
        let common =
            at.chunk_by(|a, b| b - a < 0.8).filter(|g| g.len() >= 4 && g.len() * 4 >= lines.len()).map(|g| g[g.len() / 2]).reduce(outer);
        common.or_else(|| at.iter().copied().reduce(outer)).unwrap_or(0.0)
    };
    (usual(&|b| b.x, &f64::min), usual(&|b| b.right(), &f64::max))
}

/// Puts a page's items in the order their columns are read, and gives them the frames and columns
/// they're in.
pub(super) fn arrange(items: Vec<Item>, page: &Geometry, body: f64, rtl: bool, frames: &mut Vec<Frame>) -> Vec<Item> {
    let min_gap = body * 0.9;
    let mut items = if rtl { items } else { level(items, page.width - page.right) };
    place_foot(&mut items, page, body);
    let whole = vec![(page.left, page.width - page.right)];
    let mut columns = if rtl { Vec::new() } else { find(&items.iter().collect::<Vec<_>>(), min_gap, 0) };
    if columns.len() > 1 {
        // From margin to margin, or past them where the columns go: a narrow one can be in the margin.
        let (last, right) = (columns.len() - 1, page.width - page.right);
        if columns[0].0 > page.left - 3.0 && columns[0].1 > page.left + 36.0 {
            columns[0].0 = page.left;
        }
        if columns[last].1 < right + 3.0 && columns[last].0 < right - 36.0 {
            columns[last].1 = right;
        }
    }
    let narrow = columns.windows(2).any(|w| w[1].0 - w[0].1 < 1.0) || columns.iter().any(|c| c.1 - c.0 < 30.0);
    if columns.len() < 2 || narrow {
        columns = Vec::new();
    }
    // Between two columns, in the middle of their gap: from the last that ends in the one to the first that
    // starts in the other, such as an entry's number, left of where most lines do.
    let cut = |w: &[(f64, f64)]| {
        let middle = (w[0].1 + w[1].0) * 0.5;
        let near = |i: &&Item| i.b.w < (w[0].1 - w[0].0).max(w[1].1 - w[1].0) * 1.3;
        let ends = items.iter().filter(near).filter(|i| i.b.x + i.b.w * 0.5 < w[0].1).map(|i| i.b.right()).filter(|r| *r < w[1].0);
        let starts = items.iter().filter(near).filter(|i| i.b.x + i.b.w * 0.5 > w[1].0).map(|i| i.b.x).filter(|x| *x > w[0].1);
        let (end, start) = (ends.fold(w[0].1, f64::max), starts.fold(w[1].0, f64::min));
        if start > end {
            (start + end) * 0.5
        } else {
            middle
        }
    };
    let cuts: Vec<f64> = columns.windows(2).map(cut).collect();
    let slot = |b: BBox| -> Option<usize> {
        let n = cuts.iter().filter(|c| b.x + b.w * 0.5 > **c).count();
        let (from, to) = (if n > 0 { cuts[n - 1] } else { f64::MIN }, cuts.get(n).copied().unwrap_or(f64::MAX));
        (!columns.is_empty() && b.x > from - 2.0 && b.right() < to + 2.0).then_some(n)
    };
    // Pages of columns are that all the way down. On others, only what's side by side is in columns.
    let of = |n: usize| rows(&items.iter().filter(|i| slot(i.b) == Some(n)).collect::<Vec<_>>());
    let real = !columns.is_empty() && (0..columns.len()).all(|n| of(n) >= 8);

    // The bands of the page, from the top: what goes across it, and what's in columns.
    let mut bands: Vec<(bool, Vec<(usize, Item)>)> = Vec::new();
    let mut down: Vec<(Option<usize>, Item)> = items.into_iter().map(|i| (slot(i.b), i)).collect();
    if real {
        place_across(&mut down);
    }
    if !columns.is_empty() {
        down.sort_by(|a, b| a.1.b.y.total_cmp(&b.1.b.y));
    }
    for (slot, item) in down {
        let split = slot.is_some();
        match bands.last_mut() {
            Some(band) if band.0 == split => band.1.push((slot.unwrap_or(0), item)),
            _ => bands.push((split, vec![(slot.unwrap_or(0), item)])),
        }
    }
    if !real {
        bands = bands.into_iter().flat_map(|(split, items)| if split { beside(items) } else { vec![(split, items)] }).collect();
        // What goes across the page and is in one piece again.
        let mut joined: Vec<(bool, Vec<(usize, Item)>)> = Vec::new();
        for (split, items) in bands {
            match joined.last_mut() {
                Some(last) if last.0 == split && !split => last.1.extend(items),
                _ => joined.push((split, items)),
            }
        }
        bands = joined;
    }

    let mut out = Vec::new();
    for (n, (split, mut items)) in bands.into_iter().enumerate() {
        let wanted = if split { &columns } else { &whole };
        let same = frames.last().is_some_and(|f| f.like(wanted) && f.page.width == page.width && f.page.height == page.height);
        // (LibreOffice sets the pages after a stretch that starts partway down one between the margins that page
        // began with. So the next page starts a section too.)
        let partway = n == 0 && frames.last().is_some_and(|f| f.continuous);
        if !same || partway || (n > 0 && split) {
            let (left, right) = (wanted[0].0.max(0.0), (page.width - wanted[wanted.len() - 1].1).max(0.0));
            frames.push(Frame { page: Geometry { left, right, ..page.clone() }, columns: wanted.clone(), continuous: n > 0, gap: 1.0 });
        }
        let frame = frames.len() - 1;
        if !split {
            items.iter_mut().for_each(|(slot, _)| *slot = 0);
        }
        items.sort_by_key(|(slot, _)| *slot);
        for (slot, mut item) in items {
            (item.frame, item.slot) = (frame, slot);
            if split {
                item.column = frames[frame].columns[slot];
            }
            if let ItemKind::Para(lines) = &mut item.kind {
                lines.iter_mut().for_each(|l| l.col = item.column);
            }
            out.push(item);
        }
    }
    out
}

/// Places a page's foot where it is, so that a line more above it goes in the room between them and not
/// on to another page.
fn place_foot(items: &mut Vec<Item>, page: &Geometry, body: f64) {
    let Some(last) = (0..items.len()).max_by(|a, b| items[*a].b.y.total_cmp(&items[*b].b.y)) else { return };
    let ItemKind::Para(lines) = &items[last].kind else { return };
    let (b, size) = (items[last].b, lines[0].size);
    let above = items.iter().enumerate().filter(|(i, _)| *i != last).map(|(_, i)| i.b.bottom()).fold(0.0, f64::max);
    // (Not the last lines of the page's own text, which can run on to the next.)
    let apart = b.y - above > size * 2.5 || (size < body * 0.95 && b.y - above > size);
    let plain = lines.len() <= 2 && lines.iter().all(|l| !l.rtl && !l.is_equation() && !l.is_high());
    if !apart || !plain || b.y < page.height * 0.88 || !items[last].floats.is_empty() || !floats::can_place(&items[last]) {
        return;
    }
    let Some(host) = (0..items.len()).find(|i| *i != last && matches!(items[*i].kind, ItemKind::Para(_))) else { return };
    let mut placed = Vec::new();
    let host = if last < host { host - 1 } else { host };
    floats::whole(items.remove(last), &mut placed);
    items[host].floats.extend(placed);
}

/// Places text across some of a page's columns, such as a photo's caption, where it is when another column goes
/// on beside it: in between, it would stop that one too.
fn place_across(items: &mut Vec<(Option<usize>, Item)>) {
    let beside = |b: BBox| items.iter().any(|(slot, i)| slot.is_some() && overlap_y(b, i.b) > 3.0);
    let across: Vec<bool> = items.iter().map(|(slot, i)| slot.is_none() && floats::can_place(i) && beside(i.b)).collect();
    let text = |(slot, i): &(Option<usize>, Item)| slot.is_some() && matches!(i.kind, ItemKind::Para(_));
    if !across.contains(&true) || !items.iter().any(text) {
        return;
    }
    let mut placed = Vec::new();
    let mut across = across.into_iter();
    let mut kept = Vec::with_capacity(items.len());
    for (slot, item) in items.drain(..) {
        if across.next() == Some(true) {
            floats::whole(item, &mut placed);
        } else {
            kept.push((slot, item));
        }
    }
    *items = kept;
    if let Some((_, host)) = items.iter_mut().find(|i| text(i)) {
        host.floats.extend(placed);
    }
}

/// Puts a line after another, with a tab to where it starts, or to where it ends.
fn tab(into: &mut Piece, piece: Piece, to_right: bool) {
    into.tabs.push(if to_right { (piece.b.right(), true) } else { (piece.b.x, false) });
    if let Some(last) = into.spans.last_mut() {
        last.text = last.text.trim_end().to_string() + "\t";
    }
    into.b = union(into.b, piece.b);
    into.spans.extend(piece.spans);
}

/// Makes one line of each entry in a list of contents: its section's number, its title, the dots after that, and its
/// page. The numbers stand in line down the page, but aren't columns of text.
pub(super) fn contents(lines: &mut [Vec<Piece>]) {
    let plain = |p: &Piece| p.angle == 0.0 && !p.ocr && !p.rtl && p.cap.is_none() && p.tabs.is_empty() && !p.is_equation();
    let is_number = |p: &Piece| {
        let text = p.text();
        let text = text.trim();
        plain(p)
            && (1..=5).contains(&text.len())
            && (text.bytes().all(|b| b.is_ascii_digit()) || text.bytes().all(|b| matches!(b, b'i' | b'v' | b'x' | b'l')))
    };
    let is_title = |p: &Piece| plain(p) && p.text().chars().filter(|c| c.is_alphabetic()).count() >= 3;
    let is_dots = |p: &Piece| plain(p) && p.text().chars().all(|c| c.is_whitespace() || matches!(c, '.' | '…' | '·'));
    // `4`, `4.2` or `A.1`.
    let is_section = |p: &Piece| {
        let text = p.text();
        let text = text.trim();
        plain(p)
            && (1..=8).contains(&text.len())
            && text.bytes().all(|b| b == b'.' || b.is_ascii_alphanumeric())
            && text.split('.').all(|part| part.len() <= 1 || part.bytes().all(|b| b.is_ascii_digit()))
    };
    // Each entry: its line, its first and last pieces there, and its right edge.
    let mut found: Vec<(usize, usize, usize, f64)> = Vec::new();
    for (row, line) in lines.iter_mut().enumerate() {
        line.sort_by(|a, b| a.b.x.total_cmp(&b.b.x));
        // Entries side by side are each their own.
        let mut free = 0;
        for last in 1..line.len() {
            let number = &line[last];
            if !is_number(number) || line.get(last + 1).is_some_and(is_number) {
                continue;
            }
            let level = |p: &Piece| (p.baseline - number.baseline).abs() < number.size.min(p.size) * 0.3 && p.b.right() < number.b.x;
            let title = if last >= 2 && is_dots(&line[last - 1]) { last - 2 } else { last - 1 };
            if title < free || !is_title(&line[title]) || !line[title..last].iter().all(level) {
                continue;
            }
            // A section's number is close to its title: one further off belongs to what's before that.
            let is_its = |p: &Piece| is_section(p) && level(p) && line[title].b.x - p.b.right() < p.size * 3.5;
            let first = if title > free && is_its(&line[title - 1]) { title - 1 } else { title };
            free = last + 1;
            found.push((row, first, last, number.b.right()));
        }
    }
    let edges: Vec<f64> = found.iter().map(|f| f.3).collect();
    found.retain(|f| edges.iter().filter(|e| (*e - f.3).abs() < 2.0).count() >= 3);
    for (row, first, last, _) in found.into_iter().rev() {
        for i in first + 1..=last {
            let next = lines[row].remove(first + 1);
            tab(&mut lines[row][first], next, i == last);
        }
    }
}

/// Joins lines that are side by side with nothing else beside them, such as the parts of a page's
/// foot, into one line with tabs between them.
fn level(items: Vec<Item>, right: f64) -> Vec<Item> {
    let line = |i: &Item| match &i.kind {
        ItemKind::Para(l) if l.len() == 1 && l[0].angle == 0.0 && l[0].cap.is_none() && l[0].tabs.is_empty() => {
            Some((l[0].baseline, l[0].size))
        }
        _ => None,
    };
    if items.len() > 4000 {
        return items;
    }
    let mut taken = vec![false; items.len()];
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let Some((baseline, size)) = line(item).filter(|_| !taken[i]) else { continue };
        let near = |j: &usize| items[*j].b.y < item.b.bottom() + size * 0.5 && items[*j].b.bottom() > item.b.y - size * 0.5;
        let beside: Vec<usize> = (0..items.len()).filter(|j| *j != i).filter(near).collect();
        let same = |j: &usize| line(&items[*j]).is_some_and(|(b, s)| (b - baseline).abs() < size.min(s) * 0.3);
        if beside.is_empty() || !beside.iter().all(same) {
            continue;
        }
        let mut row = beside;
        row.push(i);
        row.sort_by(|&a, &b| items[a].b.x.total_cmp(&items[b].b.x));
        if row.windows(2).all(|w| items[w[1]].b.x > items[w[0]].b.right() + 1.0) && row.iter().all(|&j| !taken[j]) {
            row.iter().for_each(|&j| taken[j] = true);
            rows.push(row);
        }
    }
    // Lines that start at the same places in row after row are columns, each read down.
    let second = |row: &Vec<usize>| items[row[1]].b.x;
    let alike: Vec<usize> = rows.iter().map(|r| rows.iter().filter(|o| (second(o) - second(r)).abs() < 3.0).count()).collect();
    let mut alike = alike.into_iter();
    rows.retain(|_| alike.next().is_some_and(|n| n < 3));
    if rows.is_empty() {
        return items;
    }
    let mut items: Vec<Option<Item>> = items.into_iter().map(Some).collect();
    for row in rows {
        let Some(mut first) = items[row[0]].take() else { continue };
        for &j in &row[1..] {
            let Some(next) = items[j].take() else { continue };
            first.floats.extend(next.floats);
            first.b = union(first.b, next.b);
            first.column = (first.column.0.min(next.column.0), first.column.1.max(next.column.1));
            if let (ItemKind::Para(a), ItemKind::Para(mut b)) = (&mut first.kind, next.kind) {
                let piece = b.remove(0);
                let to_right = piece.b.right() >= right - piece.size;
                tab(&mut a[0], piece, to_right);
            }
        }
        items[row[0]] = Some(first);
    }
    items.into_iter().flatten().collect()
}

/// Takes what stands alone, above and below what's side by side, out of a band of columns.
fn beside(items: Vec<(usize, Item)>) -> Vec<(bool, Vec<(usize, Item)>)> {
    let mut out: Vec<(bool, Vec<(usize, Item)>)> = Vec::new();
    // Groups whose heights overlap.
    let mut group: Vec<(usize, Item)> = Vec::new();
    let mut end = f64::MIN;
    let mut close = |group: &mut Vec<(usize, Item)>| {
        let items = std::mem::take(group);
        if items.is_empty() {
            return;
        }
        let split = items.iter().any(|(slot, _)| *slot != items[0].0);
        match out.last_mut() {
            Some(last) if last.0 == split => last.1.extend(items),
            _ => out.push((split, items)),
        }
    };
    for (slot, item) in items {
        if item.b.y >= end - 1.0 {
            close(&mut group);
        }
        end = end.max(item.b.bottom());
        group.push((slot, item));
    }
    close(&mut group);
    out
}

/// Where a column starts to the right of another: its left edge, and from where to where down the page.
#[derive(Clone, Copy, Debug)]
pub(super) struct Gutter {
    x: f64,
    top: f64,
    bottom: f64,
}

impl Gutter {
    /// Whether it's between two pieces of a line.
    pub fn between(&self, left: &Piece, right: &Piece) -> bool {
        (self.top..=self.bottom).contains(&right.baseline) && left.b.right() < self.x && right.b.x > self.x - 1.5
    }
}

/// Finds where many lines start at the same place to the right of other text, with next to none
/// across it: however close together the columns are, their lines aren't one.
pub(super) fn gutters(pieces: &[Piece]) -> Vec<Gutter> {
    const LEAST: usize = 8;
    // Not in a drawing made of letters, of which there are more than a page has words.
    if pieces.len() > 20_000 {
        return Vec::new();
    }
    let mut starts: Vec<&Piece> = pieces.iter().filter(|p| p.chars() >= 3).collect();
    starts.sort_by(|a, b| a.b.x.total_cmp(&b.b.x));
    let mut out = Vec::new();
    for group in starts.chunk_by(|a, b| b.b.x - a.b.x < 0.7).filter(|g| g.len() >= LEAST) {
        let mut x = group[0].b.x;
        let (top, bottom) = group.iter().fold((f64::MAX, f64::MIN), |(t, b), p| (t.min(p.baseline - 1.0), b.max(p.baseline + 1.0)));
        let beside = || pieces.iter().filter(|p| (top..=bottom).contains(&p.baseline));
        // In a list, the column starts at its numbers.
        let marks = || beside().filter(|p| p.b.right() < x && x - p.b.right() < p.size * 3.0 && is_marker(&p.text()));
        if marks().count() >= 3 {
            x = marks().map(|p| p.b.x).fold(x, f64::min);
        }
        let left = beside().filter(|p| p.b.right() < x && p.b.w > p.size * 6.0).count();
        let across = beside().filter(|p| p.b.x < x - 1.5 && p.b.right() > x + 1.5).count();
        if left >= LEAST && across * 5 <= group.len() {
            out.push(Gutter { x, top, bottom });
        }
    }
    out
}

/// Those with running text on both sides, leftmost first. What's in one column is read apart from what's in
/// the next: a table in one has no cells in the other. Lines drawn across are of a table as wide as the page.
pub(super) fn of_prose(gutters: &[Gutter], pieces: &[Piece], rules: &[Rule], boxes: &[PageBox]) -> Vec<Gutter> {
    const LEAST: usize = 8;
    let long = |p: &&Piece| p.b.w > p.size * 12.0;
    let mut out: Vec<Gutter> = Vec::new();
    for g in gutters {
        let beside = || pieces.iter().filter(|p| (g.top..=g.bottom).contains(&p.baseline)).filter(long);
        let before = beside().filter(|p| p.b.right() < g.x && g.x - p.b.right() < p.size * 4.0).count();
        let after = beside().filter(|p| p.b.x > g.x - 1.5 && p.b.x - g.x < p.size * 3.0).count();
        if before < LEAST || after < LEAST || out.iter().any(|o| (o.x - g.x).abs() < 40.0 && o.top < g.bottom && g.top < o.bottom) {
            continue;
        }
        // It goes on past the lines that start at it, such as to a table under them, until something lies across it.
        let crosses = |b: &BBox| b.x < g.x - 1.5 && b.right() > g.x + 1.5;
        let drawn = || rules.iter().map(|r| r.b).chain(boxes.iter().map(|b| b.b)).filter(crosses);
        let crossing = || pieces.iter().filter(|p| crosses(&p.b)).map(|p| p.baseline).chain(drawn().flat_map(|b| [b.y, b.bottom()]));
        let (above, below) =
            (crossing().filter(|y| *y < g.top).fold(f64::MIN, f64::max), crossing().filter(|y| *y > g.bottom).fold(f64::MAX, f64::min));
        let reach = || pieces.iter().map(|p| p.baseline).filter(|y| *y > above && *y < below);
        let g = &Gutter { x: g.x, top: reach().fold(g.top, f64::min) - 1.0, bottom: reach().fold(g.bottom, f64::max) + 1.0 };
        let across = rules.iter().filter(|r| r.b.w > r.b.h * 4.0 && r.b.x < g.x - 20.0 && r.b.right() > g.x + 20.0);
        let ys = across.map(|r| r.b.y).filter(|y| (g.top..=g.bottom).contains(y));
        let (from, to) = ys.fold((f64::MAX, f64::MIN), |(l, h), y| (l.min(y), h.max(y)));
        if from > to {
            out.push(*g);
        } else {
            out.extend([Gutter { bottom: from, ..*g }, Gutter { top: to, ..*g }].into_iter().filter(|g| g.top < g.bottom));
        }
    }
    out.sort_by(|a, b| a.x.total_cmp(&b.x));
    out
}

/// Splits lines into those of each column, and those of the whole page.
pub(super) fn apart(lines: Vec<Vec<Piece>>, gutters: &[Gutter]) -> Vec<Vec<Vec<Piece>>> {
    let mut out: Vec<Vec<Vec<Piece>>> = vec![Vec::new(); gutters.len() + 2];
    for line in lines {
        let here = |p: &Piece| gutters.iter().any(|g| (g.top..=g.bottom).contains(&p.baseline));
        if !line.first().is_some_and(here) {
            out[0].push(line);
            continue;
        }
        let column = |p: &Piece| {
            1 + gutters.iter().rposition(|g| (g.top..=g.bottom).contains(&p.baseline) && p.b.x > g.x - 1.5).map_or(0, |i| i + 1)
        };
        let mut parts: Vec<(usize, Vec<Piece>)> = Vec::new();
        for piece in line {
            let column = column(&piece);
            match parts.iter_mut().find(|p| p.0 == column) {
                Some(part) => part.1.push(piece),
                None => parts.push((column, vec![piece])),
            }
        }
        parts.into_iter().for_each(|(column, part)| out[column].push(part));
    }
    out
}

/// From where to where across the page a group of [`apart`]'s goes.
pub(super) fn reach(gutters: &[Gutter], group: usize) -> (f64, f64) {
    let from = group.checked_sub(2).and_then(|i| gutters.get(i)).map_or(f64::MIN, |g| g.x - 2.0);
    // (One that stops for a table and goes on under it is there twice.)
    let to = gutters.iter().map(|g| g.x - 2.0).find(|x| *x > from + 20.0).filter(|_| group > 0).unwrap_or(f64::MAX);
    (from, to)
}

/// Puts the lines of columns beside one another again.
pub(super) fn together(groups: Vec<Vec<Vec<Piece>>>) -> Vec<Vec<Piece>> {
    let all = groups.into_iter().enumerate().flat_map(|(n, group)| group.into_iter().map(move |line| (n, line)));
    let mut all: Vec<(usize, Vec<Piece>)> = all.filter(|(_, l)| !l.is_empty()).collect();
    all.sort_by(|(_, a), (_, b)| a[0].baseline.total_cmp(&b[0].baseline).then(a[0].b.x.total_cmp(&b[0].b.x)));
    let mut out: Vec<Vec<Piece>> = Vec::new();
    // (Two lines of one column at the same height are apart for a reason.)
    let mut from: Vec<usize> = Vec::new();
    for (group, line) in all {
        match out.last_mut() {
            Some(last) if (last[0].baseline - line[0].baseline).abs() < 0.35 * last[0].size.min(line[0].size) && !from.contains(&group) => {
                last.extend(line);
                from.push(group);
            }
            _ => {
                out.push(line);
                from = vec![group];
            }
        }
    }
    out.iter_mut().for_each(|l| l.sort_by(|a, b| a.b.x.total_cmp(&b.b.x)));
    out
}

/// A big first letter that a paragraph's first lines go beside, and how many of them do.
#[derive(Clone, Debug)]
pub(super) struct DropCap {
    letter: Span,
    lines: usize,
    /// From where it starts to where the lines beside it do.
    room: f64,
}

/// Takes drop caps out of a page's text, and gives them to the first of the lines beside them.
pub(super) fn drop_caps(pieces: &mut Vec<Piece>, body: f64) {
    let is_cap = |s: &Span| {
        let text = s.text.trim();
        s.size >= body * 1.8 && text.chars().count() == 1 && text.chars().all(char::is_alphabetic)
    };
    let mut i = 0;
    while i < pieces.len() {
        let piece = &pieces[i];
        if piece.rtl || piece.ocr || !piece.spans.first().is_some_and(is_cap) || piece.spans.get(1).is_some_and(|s| s.size > body * 1.4) {
            i += 1;
            continue;
        }
        let mut letter = piece.spans[0].clone();
        letter.text = letter.text.trim().to_string();
        let (left, right) = (letter.x, letter.x + letter.w);
        let mut rest = piece.clone();
        rest.spans.remove(0);
        let own = rest.spans.first().map(|s| (s.size, s.baseline));
        if let Some((size, baseline)) = own {
            let x = rest.spans[0].x;
            if let Some(first) = rest.spans.first_mut() {
                first.text = first.text.trim_start().to_string();
            }
            rest.b = BBox { x, y: baseline - size * 0.85, w: (rest.b.right() - x).max(1.0), h: size * 1.1 };
            (rest.size, rest.baseline) = (size, baseline);
        }
        let beside = |p: &Piece| {
            p.angle == 0.0
                && p.b.x > left + letter.w * 0.6
                && p.b.x < right + body * 1.5
                && p.size < letter.size * 0.6
                && p.baseline > letter.baseline - letter.size
                && p.baseline < letter.baseline + body * 0.3
        };
        let mut lines: Vec<usize> = (0..pieces.len()).filter(|&j| j != i && beside(&pieces[j])).collect();
        if own.is_some() {
            pieces[i] = rest;
            lines.push(i);
        }
        lines.sort_by(|&a, &b| pieces[a].baseline.total_cmp(&pieces[b].baseline));
        if lines.len() < 2 {
            if own.is_some() {
                // A big letter, but nothing goes round it.
                pieces[i].spans.insert(0, letter.clone());
                pieces[i].b =
                    union(pieces[i].b, BBox { x: left, y: letter.baseline - letter.size * 0.85, w: letter.w, h: letter.size * 1.1 });
                (pieces[i].size, pieces[i].baseline) = (letter.size, letter.baseline);
            }
            i += 1;
            continue;
        }
        let room = lines.iter().map(|&j| pieces[j].b.x - left).fold(0.0, f64::max);
        for &j in &lines {
            let by = pieces[j].b.x - left;
            pieces[j].b.x -= by;
            pieces[j].b.w += by;
            pieces[j].cut = by;
        }
        pieces[lines[0]].cap = Some(Box::new(DropCap { letter, lines: lines.len(), room }));
        if own.is_none() {
            pieces.remove(i);
        } else {
            i += 1;
        }
    }
}

/// Makes a drop cap a letter of the line's text again.
pub(super) fn put_back(line: &mut Piece) {
    let Some(cap) = line.cap.take() else { return };
    line.cut = 0.0;
    if let Some(first) = line.spans.first_mut() {
        first.text.insert_str(0, &cap.letter.text);
    }
}

impl DropCap {
    /// The paragraph it is in a Word document, before the one with the lines beside it.
    pub fn paragraph(&self, pitch: f64) -> Paragraph {
        let twips = |points: f64| ((points * 20.0).round() as i64).to_string();
        let mut frame = Element::new(ns::W, "framePr");
        for (k, v) in
            [("dropCap", "drop".to_string()), ("lines", self.lines.to_string()), ("hSpace", twips((self.room - self.letter.w).max(0.0)))]
        {
            frame.set_attr(ns::W, k, v);
        }
        for (k, v) in [("wrap", "around"), ("vAnchor", "text"), ("hAnchor", "text")] {
            frame.set_attr(ns::W, k, v);
        }
        let mut paragraph = break_paragraph();
        paragraph.origin = Origin::new(Element::new(ns::W, "p").with_child(Element::new(ns::W, "pPr").with_child(frame)));
        paragraph.props.line_spacing = Some(LineSpacing::Exactly(Emu::from_points(pitch * self.lines as f64)));
        let props = RunProps {
            font: self.letter.font.clone(),
            size: Some(FontSize::from_points(round_half(self.letter.size))),
            bold: self.letter.bold.then_some(true),
            italic: self.letter.italic.then_some(true),
            color: self.letter.color.filter(|c| *c != Rgb::BLACK).map(Color::rgb),
            ..Default::default()
        };
        paragraph.mark = Some(Box::new(props.clone()));
        paragraph.content.push(Inline::Text(Run { text: self.letter.text.clone(), props, ..Default::default() }));
        paragraph
    }
}

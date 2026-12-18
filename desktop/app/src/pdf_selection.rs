// A page's text in reading order, with a box for each glyph in display
// points. Byte ranges refer to the same UTF-8 text the plain-text export
// produces. A ligature can map to several characters; they stay together.
// A selection runs from an anchor to a focus, each a page and a byte offset,
// so it can cross pages as it does on main.
use std::ops::Range;
pub struct Glyph {
    pub bytes: Range<usize>,
    pub rect: [f32; 4],
}
impl Glyph {
    pub fn new(bytes: Range<usize>, [a, b, c, d, x, y]: [f64; 6], advance: f64) -> Self {
        let width = if (0.01..=2.).contains(&advance) {
            advance * 1000.
        } else if (2.0..=4000.).contains(&advance) {
            advance
        } else {
            500.
        };
        let (dx, dy) = (a * width, b * width);
        let axis = |origin: f64, along: f64, up: f64| {
            let start = -200. * up;
            let end = 800. * up;
            [
                (origin + along.min(0.) + start.min(end)) as f32,
                (origin + along.max(0.) + start.max(end)) as f32,
            ]
        };
        let [l, r] = axis(x, dx, c);
        let [t, b] = axis(y, dy, d);
        Self {
            bytes,
            rect: [l, t, r, b],
        }
    }
}

#[derive(Default)]
pub struct PageText {
    pub glyphs: Vec<Glyph>,
    pub text: String,
    /// Line breaks inside a paragraph, by byte offset, and whether a hyphen
    /// before each broke a word.
    pub joined: Vec<(usize, bool)>,
}
impl PageText {
    // The glyph nearest a point, and whether the point is past its middle.
    fn nearest(&self, [x, y]: [f32; 2]) -> Option<(usize, bool)> {
        let (i, _) = self
            .glyphs
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let [l, t, r, b] = g.rect;
                // Rows count more than columns, so a point beside a line
                // picks that line.
                let dist = (x - x.clamp(l, r)).powi(2) + 4. * (y - y.clamp(t, b)).powi(2);
                (i, dist)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        let [l, _, r, _] = self.glyphs[i].rect;
        Some((i, x > (l + r) / 2.))
    }
    /// The byte offset nearest a point: before or after the glyph under it.
    pub fn offset(&self, at: [f32; 2]) -> Option<usize> {
        let (i, after) = self.nearest(at)?;
        let g = &self.glyphs[i];
        Some(if after { g.bytes.end } else { g.bytes.start })
    }
    /// The glyph under a point, or the nearest one.
    pub fn glyph_at(&self, at: [f32; 2]) -> Option<usize> {
        self.nearest(at).map(|(i, _)| i)
    }
    /// The word, line or paragraph around a glyph, for double, triple and
    /// quadruple clicks, as main's wordAt, lineRange and paragraphRange. A
    /// word is a run of letters, digits and joiners; a click on anything else
    /// picks that one character.
    pub fn around_glyph(&self, i: usize, clicks: usize) -> Option<Range<usize>> {
        let g = self.glyphs.get(i)?;
        let text = &self.text;
        if clicks == 2 {
            let word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'' || c == '’';
            if !text[g.bytes.clone()].chars().any(word) {
                return Some(g.bytes.clone());
            }
            let start = text[..g.bytes.start]
                .char_indices()
                .rev()
                .take_while(|(_, c)| word(*c))
                .last()
                .map_or(g.bytes.start, |(j, _)| j);
            let end = text[g.bytes.end..]
                .char_indices()
                .find(|(_, c)| !word(*c))
                .map_or(text.len(), |(j, _)| j + g.bytes.end);
            return Some(start..end);
        }
        // A line ends at a line break; a paragraph at a blank line or a line
        // that ends well short of the others.
        let line_start = |at: usize| text[..at].rfind('\n').map_or(0, |j| j + 1);
        let line_end = |at: usize| text[at..].find('\n').map_or(text.len(), |j| j + at);
        let (mut start, mut end) = (line_start(g.bytes.start), line_end(g.bytes.end));
        if clicks >= 4 {
            let joins = |at: usize| self.joined.binary_search_by_key(&at, |j| j.0).is_ok();
            while start > 0 && joins(start - 1) {
                start = line_start(start - 1);
            }
            while end < text.len() && joins(end) {
                end = line_end(end + 1);
            }
        }
        Some(start..end)
    }
    /// The text of a byte range as Copy gives it, as main's textOf: the lines
    /// of a paragraph joined by spaces, a word broken across lines by a
    /// hyphen put back together, and paragraphs on lines of their own.
    pub fn copy(&self, range: Range<usize>) -> String {
        let mut out = String::with_capacity(range.len());
        let mut at = range.start;
        let first = self.joined.partition_point(|j| j.0 < range.start);
        for &(offset, broken) in &self.joined[first..] {
            if offset >= range.end {
                break;
            }
            let mut part = &self.text[at..offset];
            if broken && part.ends_with('-') {
                part = &part[..part.len() - 1];
            }
            out.push_str(part.trim_end_matches(' '));
            if !broken {
                out.push(' ');
            }
            at = offset + 1;
        }
        out.push_str(&self.text[at.min(range.end)..range.end]);
        out
    }
    /// The word or line around a point, for double and triple clicks.
    #[cfg(test)]
    pub fn around(&self, at: [f32; 2], clicks: usize) -> Option<Range<usize>> {
        self.around_glyph(self.glyph_at(at)?, clicks)
    }
    /// One box per run of glyphs on a line, covering a byte range.
    pub fn boxes(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        let mut boxes: Vec<[f32; 4]> = vec![];
        if range.is_empty() {
            return boxes;
        }
        let first = self.glyphs.partition_point(|g| g.bytes.end <= range.start);
        for g in &self.glyphs[first..] {
            if g.bytes.start >= range.end {
                break;
            }
            let [x, y, r, b] = g.rect;
            if let Some(prev) = boxes.last_mut()
                && (prev[1] - y).abs() < 1.
                && (prev[3] - b).abs() < 1.
                && x <= prev[2] + (b - y) * 0.6
                && r >= prev[0] - 1.
            {
                prev[0] = prev[0].min(x);
                prev[2] = prev[2].max(r);
            } else {
                boxes.push(g.rect)
            }
        }
        boxes
    }
}

/// A place in the document's text: a page and a byte offset in its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
    pub page: usize,
    pub offset: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Selection {
    pub anchor: Spot,
    pub focus: Spot,
    /// What the click that started it picked: 1 a place, 2 a word, 3 a
    /// line, 4 a paragraph. A drag grows by the same unit.
    pub unit: usize,
    /// The unit first picked, which a drag keeps whole.
    pub picked: (Spot, Spot),
}
impl Selection {
    pub fn new(anchor: Spot, focus: Spot) -> Self {
        Self {
            anchor,
            focus,
            unit: 1,
            picked: (anchor, focus),
        }
    }
}
impl Selection {
    pub fn ordered(&self) -> (Spot, Spot) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }
    /// The selected byte range on a page, which may be empty.
    pub fn on(&self, page: usize, len: usize) -> Option<Range<usize>> {
        let (a, b) = self.ordered();
        if page < a.page || page > b.page {
            return None;
        }
        let start = if page == a.page { a.offset.min(len) } else { 0 };
        let end = if page == b.page {
            b.offset.min(len)
        } else {
            len
        };
        (start < end).then_some(start..end)
    }
}

/// One character as Find compares it: lower case, plain quotes, dashes and
/// spaces, as main folds what it searches. None leaves it out.
fn fold(c: char) -> Option<char> {
    Some(match c {
        '\u{ad}' => return None,
        '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' | '\u{2032}' => '\'',
        '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{201f}' | '\u{2033}' => '"',
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}'
        | '\u{2212}' => '-',
        '\u{3c2}' => '\u{3c3}',
        c if c.is_whitespace() => ' ',
        c => {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) => l,
                _ => c,
            }
        }
    })
}

/// A page's text folded for Find, with each folded character's byte range in
/// the original. Runs of spaces and line breaks become one space, and a
/// hyphen that breaks a word at the end of a line is left out with the break,
/// so a search finds the word whole.
pub struct Folded {
    chars: Vec<char>,
    spans: Vec<(usize, usize)>,
}
impl Folded {
    pub fn new(text: &str) -> Self {
        let mut chars = Vec::with_capacity(text.len());
        let mut spans: Vec<(usize, usize)> = Vec::with_capacity(text.len());
        let all = text.char_indices().collect::<Vec<_>>();
        let mut i = 0;
        while i < all.len() {
            let (at, c) = all[i];
            let end = all.get(i + 1).map_or(text.len(), |n| n.0);
            if matches!(c, '-' | '\u{ad}' | '\u{2010}')
                && chars.last().is_some_and(|l: &char| l.is_alphabetic())
            {
                let mut j = i + 1;
                while j < all.len() && all[j].1.is_whitespace() && all[j].1 != '\n' {
                    j += 1;
                }
                if j < all.len() && all[j].1 == '\n' {
                    while j < all.len() && all[j].1.is_whitespace() {
                        j += 1;
                    }
                    if all.get(j).is_some_and(|n| n.1.is_alphabetic()) {
                        i = j;
                        continue;
                    }
                }
            }
            // A ligature reads as its letters.
            let letters = match c {
                '\u{fb00}' => "ff",
                '\u{fb01}' => "fi",
                '\u{fb02}' => "fl",
                '\u{fb03}' => "ffi",
                '\u{fb04}' => "ffl",
                '\u{fb05}' | '\u{fb06}' => "st",
                _ => "",
            };
            if !letters.is_empty() {
                for l in letters.chars() {
                    chars.push(l);
                    spans.push((at, end));
                }
                i += 1;
                continue;
            }
            match fold(c) {
                None => {}
                Some(' ') => {
                    if chars.last() == Some(&' ') {
                        if let Some(last) = spans.last_mut() {
                            last.1 = end;
                        }
                    } else {
                        chars.push(' ');
                        spans.push((at, end));
                    }
                }
                Some(f) => {
                    chars.push(f);
                    spans.push((at, end));
                }
            }
            i += 1;
        }
        Self { chars, spans }
    }
    /// The query folded the same way, without spaces at its ends.
    pub fn query(query: &str) -> Vec<char> {
        let mut out: Vec<char> = vec![];
        let plain = Folded::new(query.trim());
        for c in plain.chars {
            if !(c == ' ' && out.last() == Some(&' ')) {
                out.push(c);
            }
        }
        out
    }
    /// Every match of a folded query, as byte ranges in the original text.
    pub fn find(&self, needle: &[char], limit: usize) -> Vec<Range<usize>> {
        let mut hits = vec![];
        let Some(&first) = needle.first() else {
            return hits;
        };
        let mut i = 0;
        while i + needle.len() <= self.chars.len() && hits.len() < limit {
            if self.chars[i] == first && self.chars[i..i + needle.len()] == *needle {
                let end = i + needle.len() - 1;
                // A match that starts or ends on a space covers the text, not
                // the whole run of spaces.
                hits.push(self.spans[i].0..self.spans[end].1);
                i += needle.len();
            } else {
                i += 1;
            }
        }
        hits
    }
}

#[cfg(test)]
/// Every match of a query in a page's text, as main's Find matches: letters in
/// either case, curly and straight quotes alike, any run of spaces and line
/// breaks for a space, and words broken by a hyphen at a line's end.
pub fn find_all(text: &str, query: &str, limit: usize) -> Vec<Range<usize>> {
    Folded::new(text).find(&Folded::query(query), limit)
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::{Glyph, PageText, Selection, Spot, find_all};
    #[test]
    fn find_folds_like_main() {
        assert_eq!(
            find_all("Café CAFÉ café", "café", 10),
            [0..5, 6..11, 12..17]
        );
        // Curly quotes, dashes and line breaks match what is typed.
        assert_eq!(find_all("It\u{2019}s 1\u{2013}2", "it's 1-2", 10), [0..12]);
        assert_eq!(find_all("one\n  two", "one two", 10), [0..9]);
        assert_eq!(find_all("exam-\nple", "example", 10), [0..9]);
        assert_eq!(find_all("ΟΔΟΣ", "οδος", 10).len(), 1);
        assert_eq!(find_all("non-stop", "nonstop", 10).len(), 0);
        assert_eq!(find_all("di\u{fb03}cult", "difficult", 10), [0..9]);
        assert!(find_all("abc", "  ", 10).is_empty());
        assert_eq!(find_all("aaaa", "aa", 10), [0..2, 2..4]);
        assert_eq!(find_all("aaaa", "aa", 1).len(), 1);
        assert!(find_all("abc", "", 10).is_empty());
        assert_eq!(find_all("頁頁", "頁", 10), [0..3, 3..6]);
    }
    fn page() -> PageText {
        PageText {
            glyphs: vec![
                Glyph {
                    bytes: 0..3,
                    rect: [0., 0., 10., 10.],
                },
                Glyph {
                    bytes: 3..4,
                    rect: [10., 0., 20., 10.],
                },
                Glyph {
                    bytes: 5..7,
                    rect: [0., 20., 10., 30.],
                },
            ],
            text: "ﬁa\né".into(),
            joined: vec![],
        }
    }
    #[test]
    fn offsets_keep_ligatures_and_unicode_whole() {
        let p = page();
        assert_eq!(p.offset([2., 5.]), Some(0));
        assert_eq!(p.offset([8., 5.]), Some(3));
        assert_eq!(p.offset([19., 5.]), Some(4));
        assert_eq!(p.offset([9., 25.]), Some(7));
        assert_eq!(p.around([12., 5.], 3), Some(0..4));
        // A double click picks the word, or the one mark under the pointer.
        let words = PageText {
            glyphs: "Hi, you."
                .char_indices()
                .map(|(i, c)| Glyph {
                    bytes: i..i + c.len_utf8(),
                    rect: [i as f32 * 10., 0., i as f32 * 10. + 10., 10.],
                })
                .collect(),
            text: "Hi, you.".into(),
            joined: vec![],
        };
        assert_eq!(words.around([5., 5.], 2), Some(0..2));
        assert_eq!(words.around([25., 5.], 2), Some(2..3));
        assert_eq!(words.around([55., 5.], 2), Some(4..7));
        assert_eq!(p.boxes(0..4), [[0., 0., 20., 10.]]);
        assert_eq!(p.boxes(0..7).len(), 2);
    }
    #[test]
    fn selections_cross_pages_in_either_direction() {
        let s = Selection::new(Spot { page: 2, offset: 4 }, Spot { page: 0, offset: 3 });
        assert_eq!(s.on(0, 10), Some(3..10));
        assert_eq!(s.on(1, 8), Some(0..8));
        assert_eq!(s.on(2, 10), Some(0..4));
        assert_eq!(s.on(3, 10), None);
        assert!(!s.is_empty());
    }
}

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
    /// The word or line around a point, for double and triple clicks.
    pub fn around(&self, at: [f32; 2], clicks: usize) -> Option<Range<usize>> {
        let (i, _) = self.nearest(at)?;
        let g = &self.glyphs[i];
        let stop = |c: char| {
            if clicks == 2 {
                c.is_whitespace()
            } else {
                c == '\n'
            }
        };
        let start = self.text[..g.bytes.start].rfind(stop).map_or(0, |j| {
            j + self.text[j..].chars().next().map_or(1, char::len_utf8)
        });
        let end = self.text[g.bytes.end..]
            .find(stop)
            .map_or(self.text.len(), |j| j + g.bytes.end);
        Some(start..end)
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

// ASCII letters match either case. Other text matches exactly, so byte
// offsets stay valid in the original string.
pub fn find_all(text: &str, query: &str, limit: usize) -> Vec<Range<usize>> {
    let (hay, needle) = (text.as_bytes(), query.as_bytes());
    let mut hits = vec![];
    let mut i = 0;
    while !needle.is_empty() && i + needle.len() <= hay.len() && hits.len() < limit {
        let end = i + needle.len();
        if text.is_char_boundary(i)
            && text.is_char_boundary(end)
            && hay[i..end].eq_ignore_ascii_case(needle)
        {
            hits.push(i..end);
            i = end;
        } else {
            i += 1;
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::{Glyph, PageText, Selection, Spot, find_all};
    #[test]
    fn find_ignores_ascii_case_and_keeps_utf8_boundaries() {
        assert_eq!(find_all("Café CAFÉ café", "café", 10), [0..5, 12..17]);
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
        assert_eq!(p.boxes(0..4), [[0., 0., 20., 10.]]);
        assert_eq!(p.boxes(0..7).len(), 2);
    }
    #[test]
    fn selections_cross_pages_in_either_direction() {
        let s = Selection {
            anchor: Spot { page: 2, offset: 4 },
            focus: Spot { page: 0, offset: 3 },
        };
        assert_eq!(s.on(0, 10), Some(3..10));
        assert_eq!(s.on(1, 8), Some(0..8));
        assert_eq!(s.on(2, 10), Some(0..4));
        assert_eq!(s.on(3, 10), None);
        assert!(!s.is_empty());
    }
}

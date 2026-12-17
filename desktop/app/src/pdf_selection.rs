// Byte ranges refer to the same UTF-8 text the PDF export path produces.
// A ligature can map to several characters. Keep those together when dragging.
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
pub struct Selection {
    pub glyphs: Vec<Glyph>,
    pub text: String,
    anchor: Option<usize>,
    range: Range<usize>,
    pub boxes: Vec<[f32; 4]>,
}
impl Selection {
    pub fn selected(&self) -> &str {
        &self.text[self.range.clone()]
    }
    fn nearest(&self, [x, y]: [f32; 2]) -> Option<usize> {
        self.glyphs
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let [l, t, r, b] = g.rect;
                let dist = (x - x.clamp(l, r)).powi(2) + (y - y.clamp(t, b)).powi(2);
                (i, dist)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }
    pub fn select(&mut self, range: Range<usize>) {
        if self.range == range {
            return;
        }
        self.range = range;
        self.boxes.clear();
        if self.range.is_empty() {
            return;
        }
        let first = self
            .glyphs
            .partition_point(|g| g.bytes.end <= self.range.start);
        for g in &self.glyphs[first..] {
            if g.bytes.start >= self.range.end {
                break;
            }
            let [x, y, r, b] = g.rect;
            if let Some(prev) = self.boxes.last_mut()
                && (prev[1] - y).abs() < 1.
                && (prev[3] - b).abs() < 1.
                && x <= prev[2] + (b - y) * 0.6
                && r >= prev[0] - 1.
            {
                prev[0] = prev[0].min(x);
                prev[2] = prev[2].max(r);
            } else {
                self.boxes.push(g.rect)
            }
        }
    }
    pub fn all(&mut self) {
        self.select(0..self.text.len())
    }
    pub fn begin(&mut self, at: [f32; 2], clicks: usize) {
        self.anchor = self.nearest(at);
        self.select(0..0);
        if clicks < 2 {
            return;
        }
        let Some(i) = self.anchor else { return };
        let g = &self.glyphs[i];
        let stop = |c: char| {
            if clicks == 2 {
                c.is_whitespace()
            } else {
                c == '\n'
            }
        };
        let start = self.text[..g.bytes.start]
            .rfind(stop)
            .map_or(0, |j| j + self.text[j..].chars().next().unwrap().len_utf8());
        let end = self.text[g.bytes.end..]
            .find(stop)
            .map_or(self.text.len(), |j| j + g.bytes.end);
        self.select(start..end);
    }
    pub fn extend(&mut self, at: [f32; 2]) {
        let (Some(i), Some(j)) = (self.anchor, self.nearest(at)) else {
            return;
        };
        let a = &self.glyphs[i.min(j)];
        let b = &self.glyphs[i.max(j)];
        self.select(a.bytes.start..b.bytes.end)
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
    use super::{Glyph, Selection, find_all};
    #[test]
    fn find_ignores_ascii_case_and_keeps_utf8_boundaries() {
        assert_eq!(find_all("Café CAFÉ café", "café", 10), [0..5, 12..17]);
        assert_eq!(find_all("aaaa", "aa", 10), [0..2, 2..4]);
        assert_eq!(find_all("aaaa", "aa", 1).len(), 1);
        assert!(find_all("abc", "", 10).is_empty());
        assert_eq!(find_all("頁頁", "頁", 10), [0..3, 3..6]);
    }
    #[test]
    fn backwards_selection_keeps_ligatures_and_unicode_boundaries() {
        let mut selection = Selection {
            text: "a ffié\n頁".into(),
            ..Default::default()
        };
        let make = |r, x, y| Glyph::new(r, [0.012, 0., 0., -0.012, x, y], 500.);
        selection.glyphs = vec![
            make(0..1, 0., 10.),
            make(1..2, 6., 10.),
            make(2..5, 12., 10.),
            make(5..7, 18., 10.),
            make(8..11, 0., 30.),
        ];
        selection.begin([13., 8.], 2);
        assert_eq!(selection.selected(), "ffié");
        selection.begin([2., 29.], 1);
        selection.extend([14., 8.]);
        assert_eq!(selection.selected(), "ffié\n頁");
        assert_eq!(selection.boxes.len(), 2);
        selection.begin([3., 8.], 3);
        assert_eq!(selection.selected(), "a ffié");
    }
    #[test]
    fn rotated_glyphs_use_page_coordinates() {
        let mut selection = Selection {
            text: "AB".into(),
            ..Default::default()
        };
        selection.glyphs = vec![
            Glyph::new(0..1, [0., 0.012, 0.012, 0., 80., 10.], 500.),
            Glyph::new(1..2, [0., 0.012, 0.012, 0., 80., 16.], 500.),
        ];
        selection.begin([82., 20.], 1);
        selection.extend([82., 12.]);
        assert_eq!(selection.selected(), "AB");
        assert_eq!(selection.boxes.len(), 2);
        assert_eq!(selection.boxes[0][1], 10.);
        assert_eq!(selection.boxes[1][3], 22.);
    }
}

// Text on PDF pages: selection, Copy and Find, including across pages.
use crate::pdf_selection::{Selection, Spot};
use crate::picture::{Picture, Surface};
use anyhow::Result;
use std::sync::Arc;

impl<S: Surface> Picture<S> {
    // Text selection
    pub fn select_at(&mut self, page: usize, at: [f32; 2], clicks: usize, extend: bool) {
        let Some(text) = self.page_text(page) else {
            return;
        };
        if clicks >= 2 {
            if let Some(range) = text.around(at, clicks) {
                self.selection = Some(Selection {
                    anchor: Spot {
                        page,
                        offset: range.start,
                    },
                    focus: Spot {
                        page,
                        offset: range.end,
                    },
                });
            }
            return;
        }
        let Some(offset) = text.offset(at) else {
            return;
        };
        let spot = Spot { page, offset };
        match (&mut self.selection, extend) {
            (Some(s), true) => s.focus = spot,
            _ => {
                self.selection = Some(Selection {
                    anchor: spot,
                    focus: spot,
                })
            }
        }
    }
    pub fn select_all(&mut self) {
        let last = self.count - 1;
        let len = self.page_text(last).map_or(0, |t| t.text.len());
        self.selection = Some(Selection {
            anchor: Spot { page: 0, offset: 0 },
            focus: Spot {
                page: last,
                offset: len,
            },
        });
    }
    /// The selected text, pages apart by a blank line.
    pub fn copied(&mut self) -> Option<String> {
        let s = self.selection.filter(|s| !s.is_empty())?;
        let (a, b) = s.ordered();
        // Select All on a long document copies the plain text in one pass.
        if a.page == 0 && a.offset == 0 && b.page + 1 == self.count {
            let last = self.page_text(b.page).map_or(0, |t| t.text.len());
            if b.offset >= last {
                return self.text().ok();
            }
        }
        let mut out = String::new();
        for page in a.page..=b.page {
            let Some(text) = self.page_text(page) else {
                continue;
            };
            if let Some(range) = s.on(page, text.text.len()) {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(&text.text[range]);
            }
        }
        (!out.is_empty()).then_some(out)
    }
    /// The selection's boxes on a page, from text already read.
    pub fn selection_boxes(&self, page: usize) -> Vec<[f32; 4]> {
        let (Some(s), Some(text)) = (self.selection, self.texts.peek(page)) else {
            return vec![];
        };
        s.on(page, text.text.len())
            .map(|r| text.boxes(r))
            .unwrap_or_default()
    }
    /// The selection as boxes per page, for a highlight.
    pub fn selected_boxes(&mut self) -> Vec<(usize, Vec<[f32; 4]>)> {
        let Some(s) = self.selection.filter(|s| !s.is_empty()) else {
            return vec![];
        };
        let (a, b) = s.ordered();
        let mut out = vec![];
        for page in a.page..=b.page.min(a.page + 200) {
            let Some(text) = self.page_text(page) else {
                continue;
            };
            if let Some(range) = s.on(page, text.text.len()) {
                let boxes = text.boxes(range);
                if !boxes.is_empty() {
                    out.push((page, boxes));
                }
            }
        }
        out
    }
    // Find
    /// Every match of a query, as a page and a byte range in its text.
    pub fn find(&mut self, query: &str) -> usize {
        let Some(pdf) = &self.document else {
            return 0;
        };
        let texts = self.search.get_or_insert_with(|| {
            (0..pdf.pages().len())
                .map(|i| crate::convert::page_text(pdf, i).text)
                .collect()
        });
        let mut hits = vec![];
        for (page, text) in texts.iter().enumerate() {
            let left = 10_000 - hits.len();
            hits.extend(
                crate::pdf_selection::find_all(text, query, left)
                    .into_iter()
                    .map(|r| (page, r)),
            );
        }
        self.hits = hits.into();
        self.hit = None;
        self.hits.len()
    }
    /// Make a match current: go to its page and select it, so Copy and
    /// Highlight use it.
    pub fn show_hit(&mut self, index: usize) -> Result<()> {
        let Some((page, range)) = self.hits.get(index).cloned() else {
            return Ok(());
        };
        self.hit = Some(index);
        if page != self.page {
            self.go(page)?;
        }
        self.page_text(page);
        self.selection = Some(Selection {
            anchor: Spot {
                page,
                offset: range.start,
            },
            focus: Spot {
                page,
                offset: range.end,
            },
        });
        Ok(())
    }
    /// The first match at or after the current page.
    pub fn first_hit(&self) -> usize {
        self.hits
            .iter()
            .position(|(p, _)| *p >= self.page)
            .unwrap_or(0)
    }
    /// Match boxes on a page and whether each is the current match.
    pub fn hit_boxes(&mut self, page: usize) -> Vec<([f32; 4], bool)> {
        let start = self.hits.partition_point(|(p, _)| *p < page);
        let end = self.hits.partition_point(|(p, _)| *p <= page);
        if start == end {
            return vec![];
        }
        let hits = self.hits.clone();
        let current = self.hit;
        let Some(text) = self.page_text(page) else {
            return vec![];
        };
        let mut out = vec![];
        for (i, (_, range)) in hits[start..end].iter().enumerate() {
            for b in text.boxes(range.clone()) {
                out.push((b, current == Some(start + i)));
            }
        }
        out
    }
    pub fn clear_hits(&mut self) {
        self.hits = Arc::new([]);
        self.hit = None;
    }
}

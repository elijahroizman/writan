//! Package parts are immutable between design changes. Frame edits live on the
//! slide, so copies of a chart can share a part but display different values.
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use office_core::formats::pptx;
use office_core::model::{ChartEdit, Document, Frame, FrameContent};
use office_core::opc::Package;
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::display::Item;

use super::draw::{Boxed, SlideCtx};

const CAPACITY: usize = 16;
const MAX_ENTRY_BYTES: usize = 512 * 1024;

/// Charts and SmartArt as last drawn, for one document while it's open: its parts, fonts and theme
/// have to stay the same.
#[derive(Default)]
pub struct Graphics {
    kinds: VecDeque<(u64, bool)>,
    charts: VecDeque<(u64, Item)>,
    diagrams: VecDeque<(u64, Arc<Vec<Frame>>)>,
    /// The letters of the document's WordArt.
    pub outlines: super::wordart::Outlines,
    /// What the deck's letters are drawn with, for its text styles.
    pub looks: super::letters::Looks,
    /// How big pictures that tile are, by media id.
    sizes: VecDeque<(String, Option<(f64, f64)>)>,
    #[cfg(test)]
    pub chart_hits: usize,
    #[cfg(test)]
    pub diagram_hits: usize,
}

fn key(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

fn remember<K, T>(entries: &mut VecDeque<(K, T)>, key: K, value: T) {
    if entries.len() == CAPACITY {
        entries.pop_front();
    }
    entries.push_back((key, value));
}

impl Graphics {
    pub fn of_deck() -> Graphics {
        Graphics { looks: super::letters::Looks::of_deck(), ..Default::default() }
    }

    pub(super) fn is_chart(&mut self, doc: &Document, part: Option<&str>, content: &FrameContent) -> bool {
        let FrameContent::Raw { xml, chart_part, edits } = content else { return false };
        let Some(pkg) = doc.package.as_ref() else { return false };
        let Some(target) = chart_part.clone().or_else(|| pptx::chart_target(pkg, part?, xml)) else { return false };
        let id = key((&target, edits));
        if let Some((_, valid)) = self.kinds.iter().find(|(k, _)| *k == id) {
            return *valid;
        }
        // Preserve the placeholder for malformed or oversized charts. Check the
        // point budget once, without expanding sparse indexes or reading series.
        let valid = pptx::chart::edited(pkg, &target, edits).is_some_and(|xml| super::chart::has_series(&xml.root));
        remember(&mut self.kinds, id, valid);
        valid
    }

    pub(super) fn picture_size(&mut self, doc: &Document, media: &str) -> Option<(f64, f64)> {
        if let Some((_, size)) = self.sizes.iter().find(|(k, _)| k == media) {
            return *size;
        }
        let bytes = doc.media_bytes(media).ok().or_else(|| doc.package.as_ref()?.part_arc(media).ok());
        let size = bytes.and_then(|b| super::blip::size(&b));
        remember(&mut self.sizes, media.to_string(), size);
        size
    }

    pub(super) fn chart(
        &mut self,
        sctx: &SlideCtx,
        target: &str,
        edits: &[ChartEdit],
        picture: bool,
        b: Boxed,
        draw: impl FnOnce() -> Option<Item>,
    ) -> Option<Item> {
        // The outer frame applies position, rotation and flips. A different layout
        // can select a different master theme even within the same presentation.
        let layout = sctx.tpl_layout.map(|t| &t.part);
        let id = key((target, edits, b.w.to_bits(), b.h.to_bits(), picture, layout, sctx.paint.color_maps()));
        if let Some((_, item)) = self.charts.iter().find(|(k, _)| *k == id) {
            #[cfg(test)]
            {
                self.chart_hits += 1;
            }
            return Some(item.clone());
        }
        let item = draw()?;
        if item_bytes(&item) <= MAX_ENTRY_BYTES {
            remember(&mut self.charts, id, item.clone());
        }
        Some(item)
    }

    pub(super) fn diagram(&mut self, pkg: &Package, part: &str, data: &Element, size: (Emu, Emu)) -> Arc<Vec<Frame>> {
        // The data relationship is local to the containing part. The fallback
        // layout also depends on the original frame extent.
        let rid = data.child(ns::DGM, "relIds").and_then(|e| e.attr_ns(ns::R, "dm"));
        let id = key((part, rid, size));
        if let Some((_, frames)) = self.diagrams.iter().find(|(k, _)| *k == id) {
            #[cfg(test)]
            {
                self.diagram_hits += 1;
            }
            return frames.clone();
        }
        let frames = Arc::new(pptx::diagram_frames(pkg, part, data, size));
        if frames.iter().map(super::approx_frame_bytes).sum::<usize>() <= MAX_ENTRY_BYTES {
            remember(&mut self.diagrams, id, frames.clone());
        }
        frames
    }
}

fn item_bytes(item: &Item) -> usize {
    std::mem::size_of::<Item>()
        + match item {
            Item::Group { items, id, .. } => items.iter().map(item_bytes).sum::<usize>() + id.as_ref().map_or(0, String::len),
            Item::Text { text, .. } => text.len(),
            Item::Path { d, fill, stroke, .. } => d.len() + fill.as_ref().map_or(0, String::len) + stroke.as_ref().map_or(0, String::len),
            Item::Rect { fill, .. } => fill.as_ref().map_or(0, String::len),
            Item::Line { color, .. } => color.len(),
            Item::Image { media, .. } | Item::Tile { media, .. } => media.len(),
            Item::Layer(l) => {
                std::mem::size_of_val(&**l) + l.path.as_ref().map_or(0, String::len) + l.items.iter().map(item_bytes).sum::<usize>()
            }
        }
}

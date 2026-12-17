// Pointer input on Word pages: clicks, drags, header, footer and note
// editing, and resizing a selected picture by a corner. Coordinates are in
// window pixels relative to the editor's top left corner.
use crate::document::Tab;
use office_engine::measure::Measurer;

/// Space above the first page and between pages, in window pixels.
pub const TOP: f64 = 24.;
pub const GAP: f64 = 16.;
/// The side of a picture's corner handle, in window pixels.
const HANDLE: f64 = 9.;
/// A picture is never dragged smaller than eight pixels across.
const MIN_EMU: i64 = 9525 * 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    Select,
    Resize {
        corner: Corner,
        start_x: f64,
        width: i64,
        height: i64,
        /// The width the picture would have now, in EMUs.
        preview: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    pub x: f64,
    pub y: f64,
    pub shift: bool,
    pub count: u32,
}

impl Tab {
    /// The window offset of a page's top left corner within a view `width` wide.
    pub fn page_origin(&self, page: usize, width: f64) -> Option<(f64, f64)> {
        let z = self.zoom;
        let sizes = self.doc.page_sizes();
        let (w, _) = *sizes.get(page)?;
        let above: f64 = sizes[..page].iter().map(|(_, h)| h * z + GAP).sum();
        Some((self.page_x(width / z, w) * z, TOP + above - self.scroll * z))
    }

    /// The page under a point, or the nearest one, and the point on it.
    pub fn page_point(&self, x: f64, y: f64, width: f64) -> Option<(usize, f64, f64)> {
        let z = self.zoom;
        let sizes = self.doc.page_sizes();
        let last = sizes.len().checked_sub(1)?;
        let mut top = TOP - self.scroll * z;
        for (i, (w, h)) in sizes.iter().enumerate() {
            // Halfway across the gap belongs to the page below.
            if i == last || y < top + h * z + GAP / 2. {
                return Some((i, x / z - self.page_x(width / z, *w), (y - top) / z));
            }
            top += h * z + GAP;
        }
        None
    }

    /// The selected picture's frame in window pixels, at its preview size while resizing.
    pub fn image_frame(
        &mut self,
        host: &mut dyn Measurer,
        width: f64,
    ) -> Option<(usize, f64, f64, f64, f64)> {
        let (page, x, y, w, h) = self.doc.overlay(host).image?;
        let (ox, oy) = self.page_origin(page, width)?;
        let z = self.zoom;
        let (mut w, mut h) = (w * z, h * z);
        if let Some(Gesture::Resize {
            corner,
            width: start,
            height,
            preview,
            ..
        }) = self.gesture
        {
            let ratio = height as f64 / start.max(1) as f64;
            w = preview as f64 / 9525. * z;
            h = w * ratio;
            // The opposite corner stays put.
            let (x0, y0) = (ox + x * z, oy + y * z);
            let (fw, fh) = (start as f64 / 9525. * z, height as f64 / 9525. * z);
            let left = matches!(corner, Corner::TopLeft | Corner::BottomLeft);
            let top = matches!(corner, Corner::TopLeft | Corner::TopRight);
            return Some((
                page,
                if left { x0 + fw - w } else { x0 },
                if top { y0 + fh - h } else { y0 },
                w,
                h,
            ));
        }
        Some((page, ox + x * z, oy + y * z, w, h))
    }

    fn corner_at(&mut self, host: &mut dyn Measurer, x: f64, y: f64, width: f64) -> Option<Corner> {
        let (_, fx, fy, fw, fh) = self.image_frame(host, width)?;
        let near = |a: f64, b: f64| (a - b).abs() <= HANDLE;
        let (l, r, t, b) = (near(x, fx), near(x, fx + fw), near(y, fy), near(y, fy + fh));
        match (l, r, t, b) {
            (true, _, true, _) => Some(Corner::TopLeft),
            (_, true, true, _) => Some(Corner::TopRight),
            (true, _, _, true) => Some(Corner::BottomLeft),
            (_, true, _, true) => Some(Corner::BottomRight),
            _ => None,
        }
    }

    /// The primary button went down on the pages.
    pub fn press(&mut self, host: &mut dyn Measurer, p: Press, width: f64) {
        self.gesture = None;
        if self.crop.is_some() && self.crop_press(p.x, p.y, width) {
            return;
        }
        if p.count == 1
            && !p.shift
            && let Some(corner) = self.corner_at(host, p.x, p.y, width)
            && let Some(image) = self.doc.state().image
        {
            self.gesture = Some(Gesture::Resize {
                corner,
                start_x: p.x,
                width: image.width_emu,
                height: image.height_emu,
                preview: image.width_emu,
            });
            return;
        }
        self.doc.layout(host);
        let Some((page, x, y)) = self.page_point(p.x, p.y, width) else {
            return;
        };
        let v = &mut self.doc;
        let area = v.in_header_footer(page, y);
        let note = v.note_at(page, y);
        let editing_note = v.editing_note();
        let editing_story = v.editing_header_footer();
        self.gesture = Some(Gesture::Select);
        if note.is_some() && note != editing_note {
            v.edit_note(host, page, x, y);
            return;
        }
        if (editing_note.is_some() && note.is_none()) || (editing_story.is_some() && area.is_none())
        {
            v.exit_header_footer();
        } else if editing_story.is_none()
            && let Some(kind) = area
            && p.count == 2
            && v.page_has_story(page, kind)
        {
            v.edit_header_footer(page, kind);
            return;
        }
        v.click(host, page, x, y, p.shift, p.count);
        // Clicking commented text shows its thread, and other text clears it.
        if !p.shift {
            self.active_comment = self.comment_at(host, page, x, y);
        }
    }

    /// The pointer moved with the primary button down. Answers whether anything changed.
    pub fn drag_to(
        &mut self,
        host: &mut dyn Measurer,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> bool {
        if self
            .crop
            .as_ref()
            .is_some_and(crate::word_crop::Crop::dragging)
        {
            return self.crop_drag(x, y, width);
        }
        match self.gesture {
            Some(Gesture::Resize {
                corner,
                start_x,
                width: w,
                ref mut preview,
                ..
            }) => {
                let dx = (x - start_x) / self.zoom * 9525.;
                let grow = if matches!(corner, Corner::TopLeft | Corner::BottomLeft) {
                    -dx
                } else {
                    dx
                };
                *preview = (w + grow as i64).max(MIN_EMU);
                true
            }
            Some(Gesture::Select) => {
                // Keep the moving end in view while dragging past an edge.
                if y > height - 20. {
                    self.scroll += GAP / self.zoom
                } else if y < 20. {
                    self.scroll = (self.scroll - GAP / self.zoom).max(0.)
                }
                if let Some((page, px, py)) = self.page_point(x, y, width) {
                    self.doc.drag(host, page, px, py)
                }
                true
            }
            None => false,
        }
    }

    /// Ctrl+wheel (a trackpad pinch on Windows and Linux) zooms about the pointer, as main
    /// does: small pixel deltas follow the fingers, a wheel notch steps by 20%.
    pub fn wheel_zoom(&mut self, delta_y: f64, precise: bool, pointer_y: f64) {
        let factor = if precise && delta_y.abs() < 50. {
            (delta_y / 100.).exp()
        } else if delta_y > 0. {
            1.2
        } else {
            1. / 1.2
        };
        let before = self.zoom;
        let after = (before * factor).clamp(0.25, 4.);
        if (after - before).abs() < 1e-6 {
            return;
        }
        // The document point under the pointer stays there.
        let at = (pointer_y - TOP) / before + self.scroll;
        self.zoom = after;
        self.fit = false;
        self.scroll = (at - (pointer_y - TOP) / after).max(0.);
    }

    /// The primary button came up. Answers whether the document changed.
    pub fn release(&mut self) -> bool {
        if let Some(c) = &mut self.crop
            && c.dragging()
        {
            c.release();
            return true;
        }
        match self.gesture.take() {
            Some(Gesture::Resize {
                width,
                height,
                preview,
                ..
            }) if (preview - width).abs() > 100 => {
                let ratio = height as f64 / width.max(1) as f64;
                self.doc
                    .set_image_size(preview, (preview as f64 * ratio).round() as i64);
                true
            }
            Some(Gesture::Resize { .. }) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_engine::measure::FixedMeasurer;
    use office_word::{StoryKind, view::WordView};

    fn tab(paras: &[&str]) -> Tab {
        let mut doc = WordView::blank();
        for (i, p) in paras.iter().enumerate() {
            if i > 0 {
                doc.enter()
            }
            doc.insert_text(p);
        }
        doc.layout(&mut FixedMeasurer::default());
        let mut t = Tab::blank();
        t.doc = doc;
        t
    }

    #[test]
    fn points_between_and_below_pages_land_on_the_nearest_page() {
        let mut t = tab(&["one"]);
        for _ in 0..80 {
            t.doc.page_break();
        }
        t.doc.layout(&mut FixedMeasurer::default());
        assert!(t.doc.page_count() > 1);
        let (_, h) = t.doc.page_size(0);
        // Just inside the gap after page 0 is still page 0, past half is page 1.
        let at = |y| t.page_point(400., y, 1200.).map(|p| p.0);
        assert_eq!(at(TOP + h + 2.), Some(0));
        assert_eq!(at(TOP + h + GAP - 2.), Some(1));
        assert_eq!(at(1e9), Some(t.doc.page_count() - 1));
        // The origin and the point on a page agree.
        let (ox, oy) = t.page_origin(1, 1200.).unwrap();
        let (page, x, y) = t.page_point(ox + 10., oy + 20., 1200.).unwrap();
        assert_eq!(page, 1);
        assert!((x - 10.).abs() < 1e-9 && (y - 20.).abs() < 1e-9);
    }

    #[test]
    fn zoom_and_scroll_map_points_onto_pages() {
        let mut t = tab(&["one"]);
        t.zoom = 2.;
        t.scroll = 10.;
        let (ox, oy) = t.page_origin(0, 2000.).unwrap();
        assert!((oy - (TOP - 20.)).abs() < 1e-9);
        let (_, x, y) = t.page_point(ox + 50., oy + 50., 2000.).unwrap();
        assert!((x - 25.).abs() < 1e-9 && (y - 25.).abs() < 1e-9);
    }

    #[test]
    fn double_click_selects_a_word_and_triple_click_the_paragraph() {
        let mut host = FixedMeasurer::default();
        let mut t = tab(&["alpha beta gamma"]);
        let (ox, oy) = t.page_origin(0, 1200.).unwrap();
        let (bx, by) = (ox + 96. + 1., oy + 96. + 4.);
        t.press(
            &mut host,
            Press {
                x: bx,
                y: by,
                shift: false,
                count: 2,
            },
            1200.,
        );
        let (a, b) = t.doc.selection().ordered();
        assert_eq!((a.offset, b.offset), (0, 5));
        t.press(
            &mut host,
            Press {
                x: bx,
                y: by,
                shift: false,
                count: 3,
            },
            1200.,
        );
        let (a, b) = t.doc.selection().ordered();
        assert_eq!((a.offset, b.offset), (0, 16));
    }

    #[test]
    fn dragging_selects_and_scrolls_at_the_bottom_edge() {
        let mut host = FixedMeasurer::default();
        let mut t = tab(&["alpha beta gamma", "second"]);
        let (ox, oy) = t.page_origin(0, 1200.).unwrap();
        t.press(
            &mut host,
            Press {
                x: ox + 97.,
                y: oy + 100.,
                shift: false,
                count: 1,
            },
            1200.,
        );
        assert!(t.drag_to(&mut host, ox + 600., oy + 100., 1200., 800.));
        assert!(!t.doc.selection().is_collapsed());
        let before = t.scroll;
        t.drag_to(&mut host, ox + 600., 795., 1200., 800.);
        assert!(t.scroll > before);
        assert!(!t.release());
        assert!(!t.drag_to(&mut host, 0., 0., 1200., 800.));
    }

    #[test]
    fn dragging_a_picture_corner_resizes_it_in_proportion_in_one_step() {
        let mut host = FixedMeasurer::default();
        let mut t = tab(&[""]);
        let png = {
            let mut out = Vec::new();
            image::RgbaImage::new(4, 2)
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            out
        };
        t.doc.insert_image(png, "image/png", 200., 100.);
        t.doc.layout(&mut host);
        t.doc.select_all();
        let (_, x, y, w, h) = t.image_frame(&mut host, 1200.).expect("picture frame");
        t.press(
            &mut host,
            Press {
                x: x + w,
                y: y + h,
                shift: false,
                count: 1,
            },
            1200.,
        );
        assert!(matches!(
            t.gesture,
            Some(Gesture::Resize {
                corner: Corner::BottomRight,
                ..
            })
        ));
        t.drag_to(&mut host, x + w + 100., y + h, 1200., 800.);
        let (_, _, _, pw, ph) = t.image_frame(&mut host, 1200.).unwrap();
        assert!((pw - (w + 100.)).abs() < 0.5 && (ph - (h + 50.)).abs() < 0.5);
        let undo_before = t.doc.can_undo();
        assert!(t.release());
        let img = t.doc.state().image.expect("still selected");
        assert_eq!(img.width_emu, ((w + 100.) * 9525.) as i64);
        assert_eq!(img.height_emu * 2, img.width_emu);
        assert!(undo_before && t.doc.can_undo());
    }

    #[test]
    fn wheel_zoom_steps_and_keeps_the_point_under_the_pointer() {
        let mut t = tab(&["one"]);
        t.scroll = 100.;
        let under = |t: &Tab| (300. - TOP) / t.zoom + t.scroll;
        let before = under(&t);
        t.wheel_zoom(120., false, 300.);
        assert!((t.zoom - 1.2).abs() < 1e-9 && !t.fit);
        assert!((under(&t) - before).abs() < 1e-9);
        t.wheel_zoom(-10., true, 300.);
        assert!((t.zoom - 1.2 * (-0.1f64).exp()).abs() < 1e-9);
        for _ in 0..40 {
            t.wheel_zoom(-120., false, 300.)
        }
        assert_eq!(t.zoom, 0.25);
    }

    #[test]
    fn double_click_opens_a_header_and_a_body_click_closes_it() {
        let mut host = FixedMeasurer::default();
        let mut t = tab(&["body"]);
        assert!(t.doc.edit_header_footer(0, StoryKind::Header));
        t.doc.insert_text("Head");
        t.doc.exit_header_footer();
        t.doc.layout(&mut host);
        let (ox, oy) = t.page_origin(0, 1200.).unwrap();
        let header = Press {
            x: ox + 100.,
            y: oy + 20.,
            shift: false,
            count: 1,
        };
        t.press(&mut host, header, 1200.);
        assert_eq!(t.doc.editing_header_footer(), None);
        t.press(&mut host, Press { count: 2, ..header }, 1200.);
        assert_eq!(t.doc.editing_header_footer(), Some(StoryKind::Header));
        t.press(
            &mut host,
            Press {
                x: ox + 100.,
                y: oy + 200.,
                shift: false,
                count: 1,
            },
            1200.,
        );
        assert_eq!(t.doc.editing_header_footer(), None);
    }
}

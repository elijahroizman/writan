// A PDF can mix different page sizes. Let GPUI lay out just the rows in
// view. Only mounted rows hold a raster and an allocation in the atlas.
use super::*;
use crate::{file::PictureImage, picture::Picture};
pub struct Pages {
    pub list: ListState,
    pub thumbs: UniformListScrollHandle,
    generation: u64,
    selected: usize,
    zoom: f64,
}

impl Pages {
    pub fn new(count: usize) -> Self {
        Self {
            list: ListState::new(count, ListAlignment::Top, px(0.)),
            thumbs: UniformListScrollHandle::new(),
            generation: 0,
            selected: 0,
            zoom: 0.,
        }
    }
    pub fn sync(&mut self, picture: &Picture<PictureImage>, zoom: f64) {
        let reset = self.generation != picture.generation || self.zoom != zoom;
        if reset {
            self.generation = picture.generation;
            self.zoom = zoom;
            // With zero overdraw an unmeasured page has no scroll extent.
            // Use the active page until each row reports its actual height.
            let height = picture.dimensions.1 as f64 * zoom * 96. / 72. + 12.;
            self.list
                .reset_with_uniform_height(picture.count, px(height as f32));
        }
        if reset || self.selected != picture.page {
            self.selected = picture.page;
            self.list.scroll_to(ListOffset {
                item_ix: picture.page,
                offset_in_item: px(0.),
            });
            self.thumbs
                .scroll_to_item(picture.page, ScrollStrategy::Nearest);
        }
    }
    pub fn after_scroll(weak: WeakEntity<Workspace>, generation: u64, w: &mut Window) {
        w.on_next_frame(move |_, cx| {
            let _ = weak.update(cx, |app, cx| {
                let Some(n) = app.tabs.get_mut(app.active).and_then(File::native) else {
                    return;
                };
                let (Some(pages), Model::Picture(p)) = (&mut n.pages, &mut n.model) else {
                    return;
                };
                if n.fit || p.generation != generation || !p.stroke.is_empty() {
                    return;
                }
                let top = pages.list.logical_scroll_top();
                let mut index = top.item_ix.min(p.count - 1);
                if index + 1 < p.count
                    && let Some(bounds) = pages.list.bounds_for_item(index)
                    && top.offset_in_item > bounds.size.height * 0.5
                {
                    index += 1
                }
                if index != p.page {
                    if let Err(e) = p.go(index) {
                        app.status = e.to_string();
                    }
                    pages.selected = p.page;
                    pages.thumbs.scroll_to_item(p.page, ScrollStrategy::Nearest);
                    cx.notify();
                }
            });
        });
    }
    pub fn render(&self, width: u32, cx: &Context<Workspace>) -> Stateful<Div> {
        let weak = cx.entity().downgrade();
        let generation = self.generation;
        self.list.set_scroll_handler(move |_, w, _| {
            Self::after_scroll(weak.clone(), generation, w);
        });
        let view = cx.entity();
        let scale = (self.zoom * 96. / 72.) as f32;
        let rows = gpui::list(self.list.clone(), move |index, w, cx| {
            view.update(cx, |app, cx| {
                let Some(File::Other(n)) = app.tabs.get(app.active) else {
                    return div().into_any_element();
                };
                let Model::Picture(p) = &n.model else {
                    return div().into_any_element();
                };
                if p.generation != generation || index >= p.count {
                    return div().into_any_element();
                }
                let row = w.use_keyed_state(
                    SharedString::from(format!("pdf-page-{generation}-{index}")),
                    cx,
                    |_, _| p.display_page(index).ok(),
                );
                let Some((image, (width, height))) = row.read(cx).clone() else {
                    return div()
                        .h(px(120.))
                        .child("Could not render this page")
                        .into_any_element();
                };
                let page = div()
                    .relative()
                    .flex_none()
                    .w(px(width as f32 * scale))
                    .h(px(height as f32 * scale))
                    .bg(white())
                    .shadow_md()
                    .child(
                        img(image.for_display(w, cx))
                            .absolute()
                            .inset_0()
                            .size_full()
                            .max_h_full()
                            .max_w_full()
                            .object_fit(ObjectFit::Fill),
                    );
                let page = if index == p.page {
                    page.child(Workspace::picture_overlay(cx))
                } else {
                    page.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, _, w, cx| {
                            app.action(&format!("Page {index}"), w, cx);
                            cx.stop_propagation();
                        }),
                    )
                };
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .py(px(6.))
                    .child(page)
                    .into_any_element()
            })
        })
        .w_full()
        .h_full();
        div()
            .size_full()
            .id("pdf-scroll")
            .overflow_x_scroll()
            .child(
                div()
                    .min_w_full()
                    .w(px(width as f32 * scale))
                    .h_full()
                    .child(rows),
            )
    }
}

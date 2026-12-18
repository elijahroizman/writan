// A workbook as PDF pages, laid out as main's exportSheetsToPdf does: landscape
// letter with a small margin, each visible sheet scaled to fit the page width
// (never past 100%) and cut into pages between rows, with its pictures and charts.
use anyhow::{Result, bail};
use office_engine::display::Item;
use office_engine::measure::Measurer;
use office_engine::style::PaintStyle;
use office_pdf::PdfPageInput;
use office_sheets::view::SheetsView;

pub const PAGE_W: f64 = 792.;
pub const PAGE_H: f64 = 612.;
pub const MARGIN: f64 = 28.;
const PX_TO_PT: f64 = 0.75;
/// More pages than anyone prints; a sheet this long is cheaper to refuse than to write.
const MAX_PAGES: usize = 10_000;
/// Picture bytes by the name the pages give them.
pub type Media = std::collections::HashMap<String, Vec<u8>>;

/// The pages for every visible sheet, with the paint styles they use: `styles` and then
/// those of the charts.
pub fn pages(
    v: &mut SheetsView,
    styles: &mut Vec<PaintStyle>,
    host: &mut dyn Measurer,
) -> Result<(Vec<PdfPageInput>, Vec<PaintStyle>, Media)> {
    let content_w = PAGE_W - 2. * MARGIN;
    let content_h = PAGE_H - 2. * MARGIN;
    // Each page's frame, its cells and its pictures and charts, numbered once all are drawn.
    let mut pages: Vec<(PdfPageInput, Vec<Item>, Vec<Item>)> = vec![];
    let mut chart_styles: Vec<PaintStyle> = vec![];
    // Pictures name parts of the package, so their bytes come from there.
    let mut media = Media::new();
    let visible: Vec<usize> = (0..v.sheets().len())
        .filter(|&i| !v.sheets()[i].hidden)
        .collect();
    if visible.is_empty() {
        bail!("This workbook has no visible sheets.")
    }
    for i in visible {
        let g = v.grid(i);
        let (rows, cols) = (g.content.0.max(1), g.content.1.max(1));
        let (mut used_w, mut used_h) = (g.x(cols).max(1.), g.y(rows).max(1.));
        let row_y: Vec<f64> = (0..=rows).map(|r| g.y(r)).collect();
        let mut extras: Vec<Item> = vec![];
        for p in v.pictures(i) {
            if !media.contains_key(&p.media)
                && let Some((bytes, _)) = v.media(&p.media)
            {
                media.insert(p.media.clone(), bytes.to_vec());
            }
            used_w = used_w.max(p.x + p.w);
            used_h = used_h.max(p.y + p.h);
            extras.push(Item::Image {
                x: p.x,
                y: p.y,
                w: p.w,
                h: p.h,
                media: p.media,
                crop: p.crop,
                id: None,
            });
        }
        for (k, c) in v.charts(i).into_iter().enumerate() {
            used_w = used_w.max(c.x + c.w);
            used_h = used_h.max(c.y + c.h);
            let Some((mut item, own)) = office_slides::view::paint_sheet_chart(
                host,
                v.doc(),
                v.sheets(),
                &v.sheets()[i].charts[k],
                c.w,
                c.h,
            ) else {
                continue;
            };
            restyle(std::slice::from_mut(&mut item), chart_styles.len() as u32);
            chart_styles.extend(own);
            // Charts sit on white, as the grid draws them.
            let back = Item::Rect {
                x: 0.,
                y: 0.,
                w: c.w,
                h: c.h,
                fill: Some("#ffffff".into()),
            };
            extras.push(Item::Group {
                x: c.x,
                y: c.y,
                w: c.w,
                h: c.h,
                rot: 0.,
                fh: false,
                fv: false,
                clip: true,
                id: None,
                items: vec![back, item],
            });
        }
        let scale = PX_TO_PT.min(content_w / used_w);
        let slices = row_slices(&row_y, used_h, (content_h / scale).max(1.));
        if pages.len() + slices.len() > MAX_PAGES {
            bail!("This workbook is too long to export as a PDF.")
        }
        for (top, bottom) in slices {
            // The rows this page shows; text never runs across a row's edge.
            let first = row_y.partition_point(|&y| y <= top).saturating_sub(1) as u32;
            let end = (row_y.partition_point(|&y| y < bottom) as u32).min(rows);
            let cells = if first < end {
                v.paint(host, i, first, end, 0, cols).items
            } else {
                vec![]
            };
            styles.extend(v.new_styles());
            let shown = extras
                .iter()
                .filter(|e| overlaps(e, top, bottom))
                .cloned()
                .collect();
            let frame = PdfPageInput {
                width_pt: PAGE_W,
                height_pt: PAGE_H,
                scale_x: scale,
                scale_y: scale,
                offset_x_pt: MARGIN,
                offset_y_pt: MARGIN - top * scale,
                clip_rect_px: Some([0., top, used_w, (bottom - top).max(1.)]),
                items: vec![],
                svgs: vec![],
            };
            pages.push((frame, cells, shown));
        }
    }
    // Chart styles go after all of the sheets' own.
    let by = styles.len() as u32;
    let mut out = Vec::with_capacity(pages.len());
    for (mut frame, mut cells, mut extras) in pages {
        restyle(&mut extras, by);
        cells.extend(extras);
        frame.items = serde_json::from_value(serde_json::to_value(cells)?)?;
        out.push(frame);
    }
    let mut all = styles.clone();
    all.extend(chart_styles);
    Ok((out, all, media))
}

/// Pages cut between rows as main's buildRowSlices cuts them: as many whole rows as fit
/// in `max` pixels, a row taller than a page cut at the page, and past the last row
/// (pictures and charts below the cells) plain page heights.
pub fn row_slices(row_y: &[f64], total: f64, max: f64) -> Vec<(f64, f64)> {
    let rows = row_y.len().saturating_sub(1);
    let grid_end = row_y.last().copied().unwrap_or(0.);
    let mut out = vec![];
    let (mut start, mut cursor) = (0., 0usize);
    while start < total - 0.5 {
        let mut end = start;
        if cursor < rows && start < grid_end - 0.5 {
            while cursor < rows && row_y[cursor + 1] - start <= max {
                end = row_y[cursor + 1];
                cursor += 1;
            }
        }
        if end <= start + 0.5 {
            end = total.min(start + max);
            while cursor < rows && row_y[cursor] < end {
                cursor += 1
            }
        }
        if end >= grid_end - 0.5 && total - start <= max {
            end = total
        }
        out.push((start, end));
        start = end;
    }
    if out.is_empty() {
        out.push((0., total.max(1.)))
    }
    out
}

fn overlaps(item: &Item, top: f64, bottom: f64) -> bool {
    match item {
        Item::Image { y, h, .. } | Item::Group { y, h, .. } => y + h > top && *y < bottom,
        _ => true,
    }
}

/// Moves text styles by `by`, for items drawn with their own style list. Pictures have none.
fn restyle(items: &mut [Item], by: u32) {
    for item in items {
        match item {
            Item::Text { s, .. } => *s += by,
            Item::Group { items, .. } => restyle(items, by),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_break_between_rows_and_cover_what_lies_below() {
        let rows: Vec<f64> = (0..=10).map(|r| r as f64 * 20.).collect();
        // Three rows a page: 60, 60, 60, then the last row, then a chart below the cells.
        assert_eq!(
            row_slices(&rows, 200., 70.),
            [(0., 60.), (60., 120.), (120., 180.), (180., 200.)]
        );
        assert_eq!(
            row_slices(&rows, 330., 70.),
            [
                (0., 60.),
                (60., 120.),
                (120., 180.),
                (180., 200.),
                (200., 270.),
                (270., 330.)
            ]
        );
        // A row taller than a page is cut at the page.
        assert_eq!(
            row_slices(&[0., 150.], 150., 70.),
            [(0., 70.), (70., 140.), (140., 150.)]
        );
    }

    #[test]
    fn a_workbook_prints_on_landscape_pages_with_its_charts_and_pictures() {
        use office_core::model::{CellRef, ChartKind, Range};
        let mut v = SheetsView::blank(office_core::Kind::Sheets);
        for r in 0..300u32 {
            v.set_input(0, CellRef::new(r, 0), &format!("Row {r}"));
            v.set_input(0, CellRef::new(r, 1), &(r * 3).to_string());
        }
        let data = Range {
            start: CellRef::new(0, 0),
            end: CellRef::new(5, 1),
        };
        assert!(v.add_chart(0, data, ChartKind::Column).is_some());
        let mut styles = vec![];
        let mut host = office_engine::measure::FixedMeasurer::default();
        let (pages, all, media) = pages(&mut v, &mut styles, &mut host).unwrap();
        // 300 rows of 20px at 75% on 556pt of page: several pages, all landscape letter.
        assert!(pages.len() > 5, "{}", pages.len());
        assert!(
            pages
                .iter()
                .all(|p| p.width_pt == PAGE_W && p.height_pt == PAGE_H)
        );
        // The chart is on the first page, its text in styles after the sheet's.
        use office_pdf::PaintItemInput as P;
        assert!(pages[0].items.iter().any(|i| matches!(i, P::Group { .. })));
        assert!(all.len() > styles.len());
        let pdf = crate::pdf::render_with(pages, &all, media).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        // A sheet with pictures keeps them; the fixture has one.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/stress/samples/S2-xlsx-cf-validation-picture.xlsx");
        let bytes = std::fs::read(path).unwrap();
        let mut v = SheetsView::open(&bytes, "picture.xlsx").unwrap();
        let mut styles = vec![];
        let (pages, all, media) = super::pages(&mut v, &mut styles, &mut host).unwrap();
        assert!(pages[0].items.iter().any(|i| matches!(i, P::Image { .. })));
        assert_eq!(media.len(), 1);
        let pdf = crate::pdf::render_with(pages, &all, media).unwrap();
        let has = |what: &[u8]| pdf.windows(what.len()).any(|w| w == what);
        assert!(has(b"/Image"), "the picture is drawn");
    }
}

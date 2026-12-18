//! view_document's pictures, as main's `agents/picture.ts` and the `view*` functions draw them:
//! a Word page, a slide or a sheet's cells drawn by Writan's layout engine with the real fonts,
//! with each shape or chart outlined in pink with its id. The display list goes through the PDF
//! writer and hayro, as `writan render` draws pages, so nothing here needs a window.
use super::*;
use office_engine::display::Item;
use office_engine::style::PaintStyle;
use std::collections::HashMap as Map;

const PINK: &str = "#E5007E";

/// A box to mark with a label, in the drawing's pixels.
struct Mark {
    label: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// The marks as display items: an outline and a label in its top left corner, sized to stay
/// readable at `px` drawing pixels per picture pixel.
fn marks(list: &[Mark], styles: &mut Vec<PaintStyle>, px: f64) -> Vec<Item> {
    if list.is_empty() {
        return vec![];
    }
    let size = (11. * px).max(1.);
    let s = styles.len() as u32;
    styles.push(PaintStyle {
        font: format!("bold {size}px \"Liberation Sans\""),
        color: "#ffffff".into(),
        decoration: None,
        background: None,
        small_caps: false,
        shift: 0.,
    });
    let mut out = vec![];
    for m in list {
        let d = format!("M0 0H{w}V{h}H0Z", w = m.w.max(0.), h = m.h.max(0.));
        out.push(Item::Path {
            x: m.x,
            y: m.y,
            d,
            fill: None,
            stroke: Some(PINK.into()),
            sw: 2. * px,
            dash: "",
            ink: false,
        });
        let tw = size * 0.62 * m.label.chars().count() as f64 + 6. * px;
        let th = size + 4. * px;
        out.push(Item::Rect {
            x: m.x,
            y: m.y,
            w: tw,
            h: th,
            fill: Some(PINK.into()),
        });
        out.push(Item::Text {
            x: m.x + 3. * px,
            y: m.y + size,
            w: tw - 6. * px,
            s,
            text: m.label.clone(),
            ws: 0.,
            link: None,
            rtl: false,
        });
    }
    out
}

/// Draws `items` in `area` of the drawing, `scale` picture pixels to a drawing pixel, as a JPEG.
fn draw(
    items: Vec<Item>,
    styles: &[PaintStyle],
    media: Map<String, Vec<u8>>,
    area: (f64, f64, f64, f64),
    scale: f64,
) -> ToolResult<(u32, u32, Picture)> {
    let (x, y, w, h) = area;
    let page = office_pdf::PdfPageInput {
        width_pt: w * 0.75,
        height_pt: h * 0.75,
        scale_x: 0.75,
        scale_y: 0.75,
        offset_x_pt: -x * 0.75,
        offset_y_pt: -y * 0.75,
        clip_rect_px: Some([x, y, w, h]),
        items: serde_json::from_value(serde_json::to_value(items).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?,
        svgs: vec![],
    };
    let pdf = crate::pdf::render_with(vec![page], styles, media)
        .map_err(|_| "That couldn’t be drawn.".to_string())?;
    let pdf =
        hayro::hayro_syntax::Pdf::new(pdf).map_err(|_| "That couldn’t be drawn.".to_string())?;
    let page = pdf.pages().first().ok_or("That couldn’t be drawn.")?;
    let s = (scale / 0.75) as f32;
    let settings = hayro::PixmapSettings {
        x_scale: s,
        y_scale: s,
        bg_color: hayro::vello_cpu::color::palette::css::WHITE,
    };
    let pixmap = hayro::render(
        page,
        &hayro::RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &settings,
    );
    let (pw, ph) = (pixmap.width() as u32, pixmap.height() as u32);
    let rgba = image::RgbaImage::from_raw(pw, ph, pixmap.data_as_u8_slice().to_vec())
        .ok_or("That couldn’t be drawn.")?;
    let rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok((
        pw,
        ph,
        Picture {
            data: base64(&out),
            mime: "image/jpeg",
        },
    ))
}

fn media_of(doc: &office_core::model::Document) -> Map<String, Vec<u8>> {
    doc.media
        .iter()
        .filter_map(|m| Some((m.id.clone(), doc.media_bytes(&m.id).ok()?.to_vec())))
        .collect()
}

/// A Word page.
pub fn page(c: &mut Copy, args: &Value, host: &mut Host) -> ToolResult<Answer> {
    let Some(Engine::Word(v)) = c.engine.as_mut() else {
        return Err("This isn’t a Word document.".into());
    };
    v.layout_full(host);
    let total = v.page_count();
    let n = int_arg(args, "page").unwrap_or(1);
    if n < 1 || n as usize > total {
        return Err(format!(
            "There’s no page {n}; the document has {}.",
            plural(total, "page")
        ));
    }
    let p = v.paint(host, n as usize - 1);
    c.styles.extend(v.new_styles());
    let want = num_arg(args, "width").unwrap_or(1000.).clamp(200., 2000.);
    let (w, h, pic) = draw(
        p.items,
        &c.styles,
        media_of(&v.doc),
        (0., 0., p.width, p.height),
        want / p.width,
    )?;
    Ok(Answer {
        text: format!("Page {n} of {total}, {w} × {h}."),
        pictures: vec![pic],
        after: None,
    })
}

/// A slide, each shape outlined with its id; or just one shape, closer up.
pub fn slide(c: &mut Copy, args: &Value, host: &mut Host) -> ToolResult<Answer> {
    let Some(Engine::Slides(v)) = c.engine.as_mut() else {
        return Err("This isn’t a presentation.".into());
    };
    let i = slides::slide_index(v, int_arg(args, "slide"))?;
    let labels = bool_arg(args, "labels") != Some(false);
    let (sw, sh) = v.size();
    let els = v.elements(host, i);
    let mut list = vec![];
    fn walk(list: &mut Vec<Mark>, els: &[office_slides::view::Element]) {
        for el in els {
            list.push(Mark {
                label: el.id.clone(),
                x: el.x,
                y: el.y,
                w: el.width,
                h: el.height,
            });
            walk(list, &el.children);
        }
    }
    if labels {
        walk(&mut list, &els);
    }
    let id = str_arg(args, "shape");
    let mut area = (0., 0., sw, sh);
    if let Some(id) = id {
        let (el, _) = slides::find_shape(v, host, i, id)?;
        let pad = 12.;
        let (x0, y0) = ((el.x - pad).max(0.), (el.y - pad).max(0.));
        area = (
            x0,
            y0,
            (el.x + el.width + pad).min(sw) - x0,
            (el.y + el.height + pad).min(sh) - y0,
        );
        if area.2 < 4. || area.3 < 4. {
            return Err(format!(
                "Shape \"{id}\" is off the slide, so there’s nothing to show."
            ));
        }
    }
    let width = num_arg(args, "width");
    let want = width.unwrap_or(1280.).clamp(200., 2000.);
    // A small shape close up is drawn at most three times its size, unless a width asks for more.
    let scale = (want / area.2).min(if id.is_some() && width.is_none() {
        3.
    } else {
        f64::INFINITY
    });
    let p = v.paint(host, i);
    c.styles.extend(v.new_styles());
    let mut styles = c.styles.clone();
    let mut items = p.items;
    items.extend(marks(&list, &mut styles, 1. / scale));
    let (w, h, pic) = draw(items, &styles, media_of(&v.doc), area, scale)?;
    let mut text = vec![format!(
        "Slide {}{}, {w} × {h} (the slide is {} × {} pixels).{}",
        i + 1,
        id.map(|id| format!(", shape \"{id}\"")).unwrap_or_default(),
        sw.round(),
        sh.round(),
        if labels {
            " Each shape is outlined in pink with its id."
        } else {
            ""
        }
    )];
    let lines = slides_lines(c, i, host);
    text.extend(lines);
    Ok(Answer {
        text: text.join("\n"),
        pictures: vec![pic],
        after: None,
    })
}

fn slides_lines(c: &mut Copy, i: usize, host: &mut Host) -> Vec<String> {
    let mut args = json!({ "slide": i + 1 });
    args["slide"] = json!(i + 1);
    slides::read(c, &args, host)
        .map(|t| t.lines().skip(4).map(str::to_owned).collect())
        .unwrap_or_default()
}

/// The column and row headers' size in grid pixels, as the editor draws them.
const HEAD_W: f64 = 46.;
const HEAD_H: f64 = 22.;
const MAX_SIDE: f64 = 16000.;
const MAX_PIXELS: f64 = 40_000_000.;

/// A sheet as the grid shows it: cells with their letters and numbers, pictures and charts, each
/// chart outlined with its number.
pub fn sheet(c: &mut Copy, args: &Value, host: &mut Host) -> ToolResult<Answer> {
    let Some(Engine::Sheets(v)) = c.engine.as_mut() else {
        return Err("This isn’t a workbook.".into());
    };
    let s = sheets::sheet_index(v, str_arg(args, "sheet"))?;
    let charts = v.charts(s);
    let labels = bool_arg(args, "labels") != Some(false);
    let want = num_arg(args, "width").unwrap_or(1400.).clamp(200., 2400.);
    let overlap = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| {
        b.0 + b.2 > a.0 && b.0 < a.0 + a.2 && b.1 + b.3 > a.1 && b.1 < a.1 + a.3
    };
    let pictures = v.pictures(s);
    let mut cells: Option<sheets::Cells> = None;
    let at = int_arg(args, "chart");
    let mut view;
    {
        let g = v.grid(s).clone();
        if at.is_some() {
            let ch = sheets::chart_at(v, s, at)?;
            let pad = 8.;
            view = (ch.x - pad, ch.y - pad, ch.w + pad * 2., ch.h + pad * 2.);
        } else {
            let r = match str_arg(args, "range") {
                Some(r) => sheets::range_of(r)?,
                None => sheets::Cells {
                    r0: 0,
                    c0: 0,
                    r1: g.content.0.max(15).min(120) - 1,
                    c1: g.content.1.max(8).min(40) - 1,
                },
            };
            view = (
                g.x(r.c0),
                g.y(r.r0),
                g.x(r.c1 + 1) - g.x(r.c0),
                g.y(r.r1 + 1) - g.y(r.r0),
            );
            // A chart or picture overlapping the cells comes along whole.
            let boxes = charts
                .iter()
                .map(|c| (c.x, c.y, c.w, c.h))
                .chain(pictures.iter().map(|p| (p.x, p.y, p.w, p.h)));
            for b in boxes.collect::<Vec<_>>() {
                if !overlap(view, b) {
                    continue;
                }
                let (x0, y0) = (view.0.min(b.0), view.1.min(b.1));
                view = (
                    x0,
                    y0,
                    (view.0 + view.2).max(b.0 + b.2) - x0,
                    (view.1 + view.3).max(b.1 + b.3) - y0,
                );
            }
            cells = Some(r);
        }
    }
    let mut items: Vec<Item> = vec![];
    let mut styles = c.styles.clone();
    let mut media: Map<String, Vec<u8>> = Map::new();
    if let Some(r) = cells {
        items.extend(v.paint(host, s, r.r0, r.r1 + 1, r.c0, r.c1 + 1).items);
        styles.extend(v.new_styles());
        c.styles = styles.clone();
        for p in &pictures {
            if !overlap(view, (p.x, p.y, p.w, p.h)) {
                continue;
            }
            if let Some((bytes, _)) = v.media(&p.media) {
                media.insert(p.media.clone(), bytes.to_vec());
            }
            items.push(Item::Image {
                x: p.x,
                y: p.y,
                w: p.w,
                h: p.h,
                media: p.media.clone(),
                crop: p.crop,
                id: None,
            });
        }
    }
    let head = cells.is_some();
    let area = if head {
        (
            view.0 - HEAD_W,
            view.1 - HEAD_H,
            view.2 + HEAD_W,
            view.3 + HEAD_H,
        )
    } else {
        view
    };
    let scale = (want / area.2)
        .min(4.)
        .min(MAX_SIDE / area.3)
        .min((MAX_PIXELS / (area.2 * area.3)).sqrt());
    if let Some(r) = cells {
        // Headers, as the editor draws them: a raised strip with the letter or number centered.
        let g = v.grid(s).clone();
        let hs = styles.len() as u32;
        styles.push(PaintStyle {
            font: "11.5px \"Liberation Sans\"".into(),
            color: "#6b6b6b".into(),
            decoration: None,
            background: None,
            small_caps: false,
            shift: 0.,
        });
        let strip = Some("#f5f5f5".to_owned());
        items.push(Item::Rect {
            x: area.0,
            y: area.1,
            w: HEAD_W,
            h: HEAD_H,
            fill: strip.clone(),
        });
        items.push(Item::Rect {
            x: view.0,
            y: area.1,
            w: view.2,
            h: HEAD_H,
            fill: strip.clone(),
        });
        items.push(Item::Rect {
            x: area.0,
            y: view.1,
            w: HEAD_W,
            h: view.3,
            fill: strip,
        });
        let line = Some("#d4d4d4".to_owned());
        items.push(Item::Rect {
            x: view.0 - 1.,
            y: area.1,
            w: 1.,
            h: area.3,
            fill: line.clone(),
        });
        items.push(Item::Rect {
            x: area.0,
            y: view.1 - 1.,
            w: area.2,
            h: 1.,
            fill: line.clone(),
        });
        for col in r.c0..=r.c1 {
            if col > r.c0 {
                items.push(Item::Rect {
                    x: g.x(col) - 0.5,
                    y: area.1,
                    w: 1.,
                    h: HEAD_H,
                    fill: line.clone(),
                });
            }
            let name = sheets::column_name(col);
            let tw = 6.5 * name.len() as f64;
            items.push(Item::Text {
                x: (g.x(col) + g.x(col + 1)) / 2. - tw / 2.,
                y: area.1 + HEAD_H / 2. + 4.5,
                w: tw,
                s: hs,
                text: name,
                ws: 0.,
                link: None,
                rtl: false,
            });
        }
        for row in r.r0..=r.r1 {
            if row > r.r0 {
                items.push(Item::Rect {
                    x: area.0,
                    y: g.y(row) - 0.5,
                    w: HEAD_W,
                    h: 1.,
                    fill: line.clone(),
                });
            }
            let n = (row + 1).to_string();
            let tw = 6.5 * n.len() as f64;
            items.push(Item::Text {
                x: area.0 + HEAD_W / 2. - tw / 2.,
                y: (g.y(row) + g.y(row + 1)) / 2. + 4.5,
                w: tw,
                s: hs,
                text: n,
                ws: 0.,
                link: None,
                rtl: false,
            });
        }
    }
    // Charts, as the grid draws them, on white.
    for (k, ch) in charts.iter().enumerate() {
        if !overlap(view, (ch.x, ch.y, ch.w, ch.h)) {
            continue;
        }
        let Some((mut item, own)) = office_slides::view::paint_sheet_chart(
            host,
            v.doc(),
            v.sheets(),
            &v.sheets()[s].charts[k],
            ch.w,
            ch.h,
        ) else {
            continue;
        };
        restyle(std::slice::from_mut(&mut item), styles.len() as u32);
        styles.extend(own);
        let back = Item::Rect {
            x: 0.,
            y: 0.,
            w: ch.w,
            h: ch.h,
            fill: Some("#ffffff".into()),
        };
        items.push(Item::Group {
            x: ch.x,
            y: ch.y,
            w: ch.w,
            h: ch.h,
            rot: 0.,
            fh: false,
            fv: false,
            clip: true,
            id: None,
            items: vec![back, item],
        });
    }
    if labels {
        let list: Vec<Mark> = charts
            .iter()
            .enumerate()
            .filter(|(_, ch)| overlap(view, (ch.x, ch.y, ch.w, ch.h)))
            .map(|(i, ch)| Mark {
                label: format!("chart {}", i + 1),
                x: ch.x,
                y: ch.y,
                w: ch.w,
                h: ch.h,
            })
            .collect();
        items.extend(marks(&list, &mut styles, 1. / scale));
    }
    let (w, h, pic) = draw(items, &styles, media, area, scale)?;
    let shown = cells.map_or("the cells under it".into(), |r| {
        format!(
            "{}:{}",
            sheets::ref_name(r.r0, r.c0),
            sheets::ref_name(r.r1, r.c1)
        )
    });
    let mut text = vec![format!(
        "Sheet “{}”{}, {w} × {h}.{}",
        v.sheets()[s].name,
        at.map_or(format!(", {shown}"), |a| format!(", chart {a}")),
        if labels && !charts.is_empty() {
            " Each chart is outlined in pink with its number."
        } else {
            ""
        }
    )];
    text.extend(
        charts
            .iter()
            .enumerate()
            .map(|(i, ch)| sheets::describe_chart(ch, i + 1)),
    );
    Ok(Answer {
        text: text.join("\n"),
        pictures: vec![pic],
        after: None,
    })
}

/// Moves text styles by `by`, for items drawn with their own style list.
fn restyle(items: &mut [Item], by: u32) {
    for item in items {
        match item {
            Item::Text { s, .. } => *s += by,
            Item::Group { items, .. } => restyle(items, by),
            _ => {}
        }
    }
}

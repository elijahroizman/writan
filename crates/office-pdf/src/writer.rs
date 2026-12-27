use std::borrow::Borrow;
use std::collections::{BTreeMap, HashMap};

use pdf_writer::{
    types::{
        ActionType, AnnotationType, ColorSpaceOperand, FunctionShadingType, LineCapStyle, LineJoinStyle, MaskType, PaintType,
        TextRenderingMode, TilingType,
    },
    Content, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr,
};

use crate::color::{Color, Gradient, Shape};
use crate::fonts::{FontSpec, FontStore, Fonts};
use crate::model::{PaintItemInput, PaintStyleInput, PdfDocumentInput, PdfMetadata, SvgOverlayInput};
use crate::svg_path::{self, Geometry, Matrix};
use crate::{flate, image_pdf};

mod text_box;
pub(crate) use text_box::is_drawn;
pub use text_box::{text_box_to_pdf, TextBoxInput};

pub fn render_document_to_pdf(
    input: &PdfDocumentInput,
    media: &HashMap<String, Vec<u8>>,
    fonts: &HashMap<String, Vec<u8>>,
) -> Result<Vec<u8>, String> {
    render_document_to_pdf_with(input, media, fonts, |_| Ok(None))
}

pub fn render_document_to_pdf_slices(
    input: &PdfDocumentInput,
    media: &HashMap<&str, &[u8]>,
    fonts: &HashMap<&str, &[u8]>,
) -> Result<Vec<u8>, String> {
    render_document_to_pdf_with(input, media, fonts, |_| Ok(None))
}

/// Read each packed page from `office-sheets`' `print_page` as it is drawn, without a
/// worksheet-sized display list. A missing page is an error, not a blank page.
pub fn render_sheet_pages(
    input: &PdfDocumentInput,
    fonts: &HashMap<&str, &[u8]>,
    mut page: impl FnMut(usize) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    render_document_to_pdf_with(input, &HashMap::<String, Vec<u8>>::new(), fonts, |index| {
        page(index).map(Some).ok_or_else(|| "Missing packed sheet page".into())
    })
}

/// A paint style's font and text colour, parsed.
struct ParsedStyle {
    font: FontSpec,
    color: Color,
}

struct TextRun<'a> {
    text: &'a str,
    bounds: [f64; 3],
    spacing: f64,
    rtl: bool,
    invisible: bool,
}

fn render_document_to_pdf_with<KM: Borrow<str>, VM: AsRef<[u8]>, KF: Borrow<str> + Ord, VF: AsRef<[u8]>>(
    input: &PdfDocumentInput,
    media: &HashMap<KM, VM>,
    fonts: &HashMap<KF, VF>,
    mut sheet_page: impl FnMut(usize) -> Result<Option<Vec<u8>>, String>,
) -> Result<Vec<u8>, String> {
    let font_store = FontStore::new(fonts);
    let mut engine = Engine::new(media, &font_store);
    // Each style's font and colour, read once rather than for every piece of text.
    let specs: Vec<_> = input
        .styles
        .iter()
        .map(|s| ParsedStyle { font: FontSpec::parse(&s.font), color: Color::parse(&s.color).unwrap_or(Color::BLACK) })
        .collect();
    // Packed cells come in the order they're drawn in.
    let mut packed = 0..;
    for page in &input.pages {
        let mut drawing = PageDrawing::new(page.width_pt, page.height_pt)?;
        let body = Placed {
            transform: [page.scale_x, page.scale_y, page.offset_x_pt, page.offset_y_pt],
            clip: page.clip_rect_px,
            cells: sheet_page(packed.next().unwrap_or(0))?,
            items: &page.items,
            svgs: &page.svgs,
            front: &page.front,
        };
        if page.parts.is_empty() {
            engine.draw_placed(&mut drawing, body, &input.styles, &specs)?;
        } else {
            drawing.content.save_state();
            engine.draw_placed(&mut drawing, body, &input.styles, &specs)?;
            drawing.content.restore_state();
        }
        for part in &page.parts {
            let part = Placed {
                transform: [part.scale_x, part.scale_y, part.offset_x_pt, part.offset_y_pt],
                clip: part.clip_rect_px,
                cells: if part.packed { sheet_page(packed.next().unwrap_or(0))? } else { None },
                items: &part.items,
                svgs: &part.svgs,
                front: &part.front,
            };
            drawing.content.save_state();
            engine.draw_placed(&mut drawing, part, &input.styles, &specs)?;
            drawing.content.restore_state();
        }
        engine.add_page(drawing)?;
    }
    engine.finish(&input.metadata)
}

/// What's drawn on a page, or on a part of one, and where.
struct Placed<'a> {
    /// Its scale, and where its top left is on the page.
    transform: [f64; 4],
    clip: Option<[f64; 4]>,
    /// Packed cells, instead of `items`.
    cells: Option<Vec<u8>>,
    items: &'a [PaintItemInput],
    svgs: &'a [SvgOverlayInput],
    front: &'a [PaintItemInput],
}

pub(crate) struct PageDrawing {
    pub content: Content,
    width: f64,
    height: f64,
    xobjects: BTreeMap<Ref, String>,
    states: BTreeMap<Ref, String>,
    shadings: BTreeMap<Ref, String>,
    patterns: BTreeMap<Ref, String>,
    annots: Vec<Ref>,
    /// From the page to this drawing: patterns are placed in the space of what they're drawn in.
    space: Matrix,
    /// What text is filled with, when that isn't a color.
    ink: Option<Ink>,
}

/// How a drawing of its own is put on the page.
#[derive(Clone, Copy, PartialEq)]
enum Group {
    /// As if it were drawn there.
    None,
    /// As one picture.
    Together,
    /// In gray, for how solid something else is.
    Mask,
}

/// A gradient or a pattern of dots as a PDF pattern: its name, how solid it is, and what makes it more or less so along it.
#[derive(Clone)]
struct Ink {
    pattern: String,
    alpha: f32,
    mask: Option<Ref>,
}

impl PageDrawing {
    pub fn new(width: f64, height: f64) -> Result<Self, String> {
        if ![width, height].iter().all(|v| v.is_finite() && *v > 0. && *v <= 1e12) {
            return Err("Invalid PDF page dimensions".into());
        }
        Ok(Self {
            content: Content::new(),
            width,
            height,
            xobjects: BTreeMap::new(),
            states: BTreeMap::new(),
            shadings: BTreeMap::new(),
            patterns: BTreeMap::new(),
            annots: Vec::new(),
            space: Matrix::IDENTITY,
            ink: None,
        })
    }
}

pub(crate) struct Engine<'a> {
    pdf: Pdf,
    next: Ref,
    pages: Vec<Ref>,
    media: HashMap<&'a str, &'a [u8]>,
    images: HashMap<String, (Ref, u8)>,
    opacities: HashMap<(u32, u32), Ref>,
    ramps: HashMap<Vec<u32>, Ref>,
    dots: HashMap<String, Ref>,
    pub fonts: Fonts<'a>,
    pub font_names: BTreeMap<usize, String>,
}

impl<'a> Engine<'a> {
    pub fn new<KM: Borrow<str>, VM: AsRef<[u8]>>(media: &'a HashMap<KM, VM>, store: &'a FontStore<'a>) -> Self {
        let mut pdf = Pdf::new();
        pdf.set_version(1, 7);
        let media = media.iter().map(|(k, v)| (k.borrow(), v.as_ref())).collect();
        let fonts = Fonts::new(store);
        let font_names = (0..fonts.len()).map(|id| (id, format!("F{id}"))).collect();
        Self {
            pdf,
            next: Ref::new(5),
            pages: Vec::new(),
            media,
            images: HashMap::new(),
            opacities: HashMap::new(),
            ramps: HashMap::new(),
            dots: HashMap::new(),
            fonts,
            font_names,
        }
    }

    pub fn add_page(&mut self, drawing: PageDrawing) -> Result<(), String> {
        let content_id = self.next.bump();
        let page_id = self.next.bump();
        let content = flate(&drawing.content.finish())?;
        self.pdf.stream(content_id, &content).filter(Filter::FlateDecode);
        let mut page = self.pdf.page(page_id);
        page.parent(Ref::new(2)).contents(content_id).media_box(Rect::new(0., 0., drawing.width as f32, drawing.height as f32));
        if !drawing.annots.is_empty() {
            page.annotations(drawing.annots);
        }
        let mut resources = page.resources();
        resources.pair(Name(b"Font"), Ref::new(4));
        if !drawing.xobjects.is_empty() {
            resources.x_objects().pairs(drawing.xobjects.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        }
        if !drawing.states.is_empty() {
            resources.ext_g_states().pairs(drawing.states.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        }
        if !drawing.shadings.is_empty() {
            resources.shadings().pairs(drawing.shadings.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        }
        if !drawing.patterns.is_empty() {
            resources.patterns().pairs(drawing.patterns.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        }
        resources.finish();
        page.finish();
        self.pages.push(page_id);
        Ok(())
    }

    pub fn finish(mut self, metadata: &PdfMetadata) -> Result<Vec<u8>, String> {
        if self.pages.is_empty() {
            return Err("PDF requires at least one page".into());
        }
        let font_refs = self.fonts.embed(&mut self.pdf, &mut self.next)?;
        let mut font_dict = self.pdf.indirect(Ref::new(4)).dict();
        for (key, id) in font_refs {
            font_dict.pair(Name(key.resource_name(&self.font_names).as_bytes()), id);
        }
        font_dict.finish();
        self.pdf.catalog(Ref::new(1)).pages(Ref::new(2));
        self.pdf.pages(Ref::new(2)).kids(self.pages.iter().copied()).count(self.pages.len() as i32);
        let mut info = self.pdf.document_info(Ref::new(3));
        info.producer(TextStr("Writan PDF Engine"));
        if let Some(title) = &metadata.title {
            info.title(TextStr(title));
        }
        if let Some(author) = &metadata.author {
            info.author(TextStr(author));
        }
        if let Some(subject) = &metadata.subject {
            info.subject(TextStr(subject));
        }
        if let Some(creator) = &metadata.creator {
            info.creator(TextStr(creator));
        }
        info.finish();
        Ok(self.pdf.finish())
    }

    fn set_opacity(&mut self, page: &mut PageDrawing, fill: f32, stroke: f32) {
        let fill = if fill.is_finite() { fill.clamp(0., 1.) } else { 1. };
        let stroke = if stroke.is_finite() { stroke.clamp(0., 1.) } else { 1. };
        if fill == 1. && stroke == 1. {
            return;
        }
        let state = *self.opacities.entry((fill.to_bits(), stroke.to_bits())).or_insert_with(|| {
            let id = self.next.bump();
            self.pdf.ext_graphics(id).non_stroking_alpha(fill).stroking_alpha(stroke);
            id
        });
        apply_state(page, state);
    }

    pub fn draw_image(&mut self, page: &mut PageDrawing, key: &str, rect: [f64; 4], crop: Option<[f64; 4]>) -> Result<(), String> {
        let Some(bytes) = self.media.get(key) else {
            return Ok(());
        };
        if let Ok(svg) = std::str::from_utf8(bytes) {
            let prefix = svg.trim_start_matches(['\u{feff}', ' ', '\r', '\n', '\t']);
            if prefix.starts_with('<') {
                return self.draw_svg(page, prefix, rect, crop);
            }
        }
        let (id, orientation) = match self.images.get(key) {
            Some(&entry) => entry,
            None => {
                let entry =
                    image_pdf::embed(&mut self.pdf, &mut self.next, bytes).map_err(|e| format!("Could not embed image {key}: {e}"))?;
                self.images.insert(key.to_owned(), entry);
                entry
            }
        };
        let name = page.xobjects.entry(id).or_insert_with(|| format!("Im{}", id.get()));
        page.content.save_state();
        if crop.is_some() {
            clip_rect(&mut page.content, rect);
        }
        let [x, y, w, h] = cropped_rect(rect, crop);
        let matrix = match orientation {
            2 => Matrix([-w, 0., 0., -h, x + w, y + h]),
            3 => Matrix([-w, 0., 0., h, x + w, y]),
            4 => Matrix([w, 0., 0., h, x, y]),
            5 => Matrix([0., h, -w, 0., x + w, y]),
            6 => Matrix([0., h, w, 0., x, y]),
            7 => Matrix([0., -h, w, 0., x, y + h]),
            8 => Matrix([0., -h, -w, 0., x + w, y + h]),
            _ => Matrix([w, 0., 0., -h, x, y + h]),
        };
        matrix.apply(&mut page.content);
        page.content.x_object(Name(name.as_bytes())).restore_state();
        Ok(())
    }

    fn draw_svg(&mut self, page: &mut PageDrawing, svg: &str, rect: [f64; 4], crop: Option<[f64; 4]>) -> Result<(), String> {
        let [x, y, w, h] = cropped_rect(rect, crop);
        if w <= 0. || h <= 0. {
            return Ok(());
        }
        // Like the canvas export before it, skip a picture or chart this parser can't read
        // instead of failing the whole document. The exporter rasterizes what it can foresee.
        let Ok(elements) = svg_path::translate(svg, w, h) else {
            return Ok(());
        };
        page.content.save_state();
        clip_rect(&mut page.content, rect);
        for element in elements {
            page.content.save_state();
            Matrix::translate(x, y).then_local(element.transform).apply(&mut page.content);
            let style = element.style;
            match element.geometry {
                Geometry::Text { text, x, y, font, anchor } => {
                    if let Some(color) = visible(style.fill_color()) {
                        let shaped = self.fonts.shape(&text, &font, None, false, 0.)?;
                        self.set_opacity(page, color.alpha(), 1.);
                        fill_rgb(&mut page.content, color);
                        page.content.begin_text();
                        shaped.write(&mut page.content, &self.font_names, [x - shaped.width * anchor, y], [1., 1.]);
                        page.content.end_text();
                    }
                }
                geometry => {
                    let fill = if matches!(geometry, Geometry::Line(_)) { None } else { visible(style.fill_color()) };
                    let stroke = visible(style.stroke_color()).filter(|_| style.stroke_width > 0.);
                    if fill.is_some() || stroke.is_some() {
                        self.path_style(page, fill, stroke, style.stroke_width, style.dash.as_deref());
                        if style.line_cap.as_deref() == Some("round") {
                            page.content.set_line_cap(LineCapStyle::RoundCap);
                        } else if style.line_cap.as_deref() == Some("square") {
                            page.content.set_line_cap(LineCapStyle::ProjectingSquareCap);
                        }
                        if style.line_join.as_deref() == Some("round") {
                            page.content.set_line_join(LineJoinStyle::RoundJoin);
                        } else if style.line_join.as_deref() == Some("bevel") {
                            page.content.set_line_join(LineJoinStyle::BevelJoin);
                        }
                        if geometry.write_path(&mut page.content).is_ok() {
                            paint_path(&mut page.content, fill, stroke, style.even_odd);
                        } else {
                            page.content.end_path();
                        }
                    }
                }
            }
            page.content.restore_state();
        }
        page.content.restore_state();
        Ok(())
    }

    fn path_style(&mut self, page: &mut PageDrawing, fill: Option<Color>, stroke: Option<Color>, width: f64, dash: Option<&str>) {
        self.set_opacity(page, fill.map_or(1., Color::alpha), stroke.map_or(1., Color::alpha));
        if let Some(color) = fill {
            fill_rgb(&mut page.content, color);
        }
        if let Some(color) = stroke {
            stroke_rgb(&mut page.content, color);
            page.content.set_line_width(width as f32);
            set_dash(&mut page.content, dash, width);
        }
    }

    /// A sheet page packed by `office-sheets`' `print_page`: gridline records (`u32::MAX` plus
    /// four f64 endpoints) and single-line cell records (style id, the clip's and text's seven
    /// f64, then the ASCII text), drawn through the same code as the equivalent display items,
    /// one record at a time -- no page-sized Vec of items.
    fn draw_placed(
        &mut self,
        drawing: &mut PageDrawing,
        placed: Placed<'_>,
        styles: &[PaintStyleInput],
        specs: &[ParsedStyle],
    ) -> Result<(), String> {
        let [scale_x, scale_y, x, y] = placed.transform;
        if !placed.transform.iter().all(|v| v.is_finite() && v.abs() <= 1e12) || scale_x <= 0. || scale_y <= 0. {
            return Err("Invalid PDF page transform".into());
        }
        let transform = Matrix([scale_x, 0., 0., -scale_y, x, drawing.height - y]);
        transform.apply(&mut drawing.content);
        if let Some(clip) = placed.clip {
            valid_coords(clip)?;
            clip_rect(&mut drawing.content, clip);
        }
        match placed.cells {
            Some(bytes) => self.draw_sheet_page(drawing, &bytes, styles, specs)?,
            None => self.draw_items(drawing, placed.items, styles, specs, transform)?,
        }
        for svg in placed.svgs {
            valid_coords([svg.x_px, svg.y_px, svg.w_px, svg.h_px])?;
            self.draw_svg(drawing, &svg.svg, [svg.x_px, svg.y_px, svg.w_px, svg.h_px], None)?;
        }
        self.draw_items(drawing, placed.front, styles, specs, transform)
    }

    fn draw_sheet_page(
        &mut self,
        drawing: &mut PageDrawing,
        mut bytes: &[u8],
        styles: &[PaintStyleInput],
        specs: &[ParsedStyle],
    ) -> Result<(), String> {
        fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
            let (head, tail) = rest.split_at_checked(n).ok_or("Truncated sheet page record")?;
            *rest = tail;
            Ok(head)
        }
        fn f64s<const N: usize>(rest: &mut &[u8]) -> Result<[f64; N], String> {
            let mut out = [0.; N];
            for v in &mut out {
                *v = f64::from_le_bytes(take(rest, 8)?.try_into().unwrap());
            }
            Ok(out)
        }
        let mut grid = false;
        // Isolate the page once. Ordinary opaque cells only change the fill and text state.
        drawing.content.save_state();
        while !bytes.is_empty() {
            let tag = u32::from_le_bytes(take(&mut bytes, 4)?.try_into().unwrap());
            if tag == u32::MAX {
                let coords = f64s(&mut bytes)?;
                valid_coords(coords)?;
                if !grid {
                    drawing.content.save_state();
                    let grey = 225. / 255.;
                    drawing.content.set_stroke_rgb(grey, grey, grey).set_line_width(1.);
                    grid = true;
                }
                let [x1, y1, x2, y2] = coords.map(|v| v as f32);
                drawing.content.move_to(x1, y1).line_to(x2, y2);
                continue;
            }
            if grid {
                drawing.content.stroke().restore_state();
                grid = false;
            }
            let [x, y, w, h, tx, ty, tw] = f64s(&mut bytes)?;
            let len = u32::from_le_bytes(take(&mut bytes, 4)?.try_into().unwrap()) as usize;
            let text = std::str::from_utf8(take(&mut bytes, len)?).map_err(|_| "Invalid UTF-8 in sheet page record")?;
            valid_coords([x, y, w, h, tx, ty, tw])?;
            let style = styles.get(tag as usize).ok_or_else(|| format!("Unknown PDF paint style {tag}"))?;
            let run = TextRun { text, bounds: [x + tx, y + ty, tw], spacing: 0., rtl: false, invisible: false };
            self.draw_text(drawing, run, style, &specs[tag as usize], Some([x, y, w, h]))?;
        }
        if grid {
            drawing.content.stroke().restore_state();
        }
        drawing.content.restore_state();
        Ok(())
    }

    fn draw_text(
        &mut self,
        drawing: &mut PageDrawing,
        run: TextRun<'_>,
        style: &PaintStyleInput,
        parsed: &ParsedStyle,
        cell: Option<[f64; 4]>,
    ) -> Result<[f64; 4], String> {
        let TextRun { text, bounds: [x, y, w], spacing, rtl, invisible } = run;
        valid_coords([
            x,
            y,
            w,
            spacing,
            style.shift.unwrap_or(0.),
            style.ascent.unwrap_or(0.),
            style.descent.unwrap_or(0.),
            style.letter_spacing.unwrap_or(0.),
            style.scale.unwrap_or(1.),
            style.outline.unwrap_or(0.),
        ])?;
        let spec = &parsed.font;
        let color = parsed.color;
        let scale = style.scale.filter(|s| *s > 0.).unwrap_or(1.);
        let shaped = self.fonts.shape(text, spec, Some(rtl), style.small_caps, spacing / scale)?;
        let letter = style.letter_spacing.unwrap_or(0.);
        let outline = style.outline.filter(|w| *w > 0.);
        let natural = shaped.width * scale + shaped.spacing_width(letter);
        let baseline = y - style.shift.unwrap_or(0.);
        let ascent = style.ascent.unwrap_or(shaped.ascent);
        let descent = style.descent.unwrap_or(shaped.descent);
        let width = if w > 0. { w } else { natural };
        let rect = [x, baseline - ascent, width, ascent + descent];
        let (draw_x, sx) = if w > 0. && natural > w * 1.005 {
            (x, (w / natural).max(0.5) * scale)
        } else if rtl && natural > 0. && w - natural > 0.5 {
            (x + (w - natural), scale)
        } else {
            (x, scale)
        };
        // The layout box covers the background. Check the painted glyphs separately.
        let clip = cell.filter(|&[cx, cy, cw, ch]| {
            style.decoration.is_some()
                || x < cx
                || x + width.max(shaped.width * sx) > cx + cw
                || baseline - ascent < cy
                || baseline + descent > cy + ch
                || !self.fonts.ink_fits(&shaped, [draw_x, baseline, sx], [cx, cy, cw, ch])
        });
        let isolate = cell.is_none() || clip.is_some() || color.alpha() != 1. || style.decoration.is_some() || outline.is_some();
        if isolate {
            drawing.content.save_state();
        }
        if let Some(clip) = clip {
            clip_rect(&mut drawing.content, clip);
        }
        if invisible || color.alpha() > 0. || drawing.ink.is_some() {
            if invisible {
                // Only for searching: no color.
            } else if let Some(ink) = drawing.ink.clone() {
                self.set_opacity(drawing, ink.alpha, ink.alpha);
                if let Some(mask) = ink.mask {
                    self.set_mask(drawing, mask);
                }
                let name = Name(ink.pattern.as_bytes());
                drawing.content.set_fill_color_space(ColorSpaceOperand::Pattern).set_fill_pattern(None, name);
                drawing.content.set_stroke_color_space(ColorSpaceOperand::Pattern).set_stroke_pattern(None, name);
            } else if cell.is_some() && color.alpha() == 1. && style.decoration.is_none() {
                fill_rgb(&mut drawing.content, color);
            } else {
                self.path_style(drawing, Some(color), Some(color), spec.size / 16., None);
            }
            drawing.content.begin_text();
            if invisible {
                drawing.content.set_text_rendering_mode(TextRenderingMode::Invisible);
            } else if let Some(width) = outline {
                if drawing.ink.is_some() {
                    drawing.content.set_line_width(width as f32);
                } else {
                    self.path_style(drawing, Some(color), Some(color), width, None);
                }
                drawing.content.set_text_rendering_mode(TextRenderingMode::Stroke);
            }
            // The spacing is between the letters, not stretched with them.
            shaped.write_spaced(&mut drawing.content, &self.font_names, [draw_x, baseline], [sx, 1.], letter / scale);
            drawing.content.end_text();
            if color.alpha() > 0. {
                if let Some(decoration) = &style.decoration {
                    if invisible {
                        self.path_style(drawing, Some(color), Some(color), spec.size / 16., None);
                    }
                    draw_decoration(&mut drawing.content, [x, baseline, width, spec.size], decoration);
                }
            }
        }
        if isolate {
            drawing.content.restore_state();
        }
        Ok(rect)
    }

    fn draw_items(
        &mut self,
        drawing: &mut PageDrawing,
        items: &[PaintItemInput],
        styles: &[PaintStyleInput],
        specs: &[ParsedStyle],
        transform: Matrix,
    ) -> Result<(), String> {
        for item in items {
            match item {
                PaintItemInput::Rect { x, y, w, h, fill } => {
                    valid_coords([*x, *y, *w, *h])?;
                    self.draw_rect(drawing, [*x, *y, *w, *h], fill.as_deref())?;
                }
                PaintItemInput::Line { x1, y1, x2, y2, color, w, dash } => {
                    valid_coords([*x1, *y1, *x2, *y2, *w])?;
                    if let Some(color) =
                        visible(Color::parse(color)).filter(|_| *w > 0. && !matches!(dash.as_deref(), Some("none" | "hidden")))
                    {
                        drawing.content.save_state();
                        self.path_style(drawing, None, Some(color), *w, dash.as_deref());
                        if dash.as_deref() == Some("double") {
                            let length = (x2 - x1).hypot(y2 - y1);
                            if length.is_finite() && length > 0. {
                                let (dx, dy) = (-(y2 - y1) * w / (3. * length), (x2 - x1) * w / (3. * length));
                                if finite_f32(dx) && finite_f32(dy) {
                                    drawing.content.set_line_width((w / 3.) as f32);
                                    line(&mut drawing.content, [x1 + dx, y1 + dy, x2 + dx, y2 + dy]);
                                    line(&mut drawing.content, [x1 - dx, y1 - dy, x2 - dx, y2 - dy]);
                                }
                            }
                        } else {
                            line(&mut drawing.content, [*x1, *y1, *x2, *y2]);
                        }
                        drawing.content.restore_state();
                    }
                }
                PaintItemInput::Image { x, y, w, h, media, crop, .. } => {
                    valid_coords([*x, *y, *w, *h])?;
                    if let Some(c) = crop {
                        if !c.iter().all(|v| v.is_finite() && v.abs() <= 1e6) {
                            return Err("Invalid PDF image crop".into());
                        }
                    }
                    self.draw_image(drawing, media, [*x, *y, *w, *h], *crop)?;
                }
                PaintItemInput::Tile { x, y, w, h, media, tx, ty, tw, th } => {
                    valid_coords([*x, *y, *w, *h, *tx, *ty, *tw, *th])?;
                    if *w > 0. && *h > 0. && *tw > 0. && *th > 0. {
                        let mut one = PageDrawing::new(drawing.width, drawing.height)?;
                        self.draw_image(&mut one, media, [0., 0., *tw, *th], None)?;
                        let at = drawing.space.then_local(transform).then_local(Matrix::translate(x + tx, y + ty));
                        self.fill_tiled(drawing, one, [*tw, *th], 0., at, [*x, *y, *w, *h])?;
                    }
                }
                PaintItemInput::Path { x, y, d, fill, stroke, sw, dash, fill_rule } => {
                    let width = sw.unwrap_or(1.);
                    valid_coords([*x, *y, width])?;
                    let fill = visible(fill.as_deref().and_then(Color::parse));
                    let stroke = visible(stroke.as_deref().and_then(Color::parse)).filter(|_| width > 0.);
                    if fill.is_some() || stroke.is_some() {
                        drawing.content.save_state();
                        Matrix::translate(*x, *y).apply(&mut drawing.content);
                        self.path_style(drawing, fill, stroke, width, dash.as_deref());
                        svg_path::path(&mut drawing.content, d)?;
                        paint_path(&mut drawing.content, fill, stroke, fill_rule.as_deref() == Some("evenodd"));
                        drawing.content.restore_state();
                    }
                }
                PaintItemInput::Group { x, y, w, h, rot, fh, fv, clip, path, sw, dash, alpha, tile, ink, behind, items, .. } => {
                    valid_coords([*x, *y, *w, *h, rot.unwrap_or(0.)])?;
                    // The header/footer dimming group is editor chrome. Groups have no export opacity.
                    let local = Matrix::translate(x + w / 2., y + h / 2.)
                        .then_local(Matrix::rotate(rot.unwrap_or(0.)))
                        .then_local(Matrix::scale(if *fh { -1. } else { 1. }, if *fv { -1. } else { 1. }))
                        .then_local(Matrix::translate(-w / 2., -h / 2.));
                    drawing.content.save_state();
                    local.apply(&mut drawing.content);
                    if *clip {
                        clip_rect(&mut drawing.content, [0., 0., *w, *h]);
                    }
                    let inner = transform.then_local(local);
                    let outer = drawing.ink.clone();
                    let dotted = path.as_ref().filter(|_| behind.is_some());
                    if let (Some((front, past)), Some(d), Some(behind)) = (ink, dotted, behind) {
                        let at = inner.then_local(Matrix::translate(*past, *past));
                        drawing.ink = self.dotted_ink(drawing, d, [behind, front], tile.unwrap_or(0.), at)?;
                    } else if let Some((css, _)) = ink {
                        drawing.ink = self.ink(drawing, css, [*w, *h], inner)?;
                    }
                    match (path.as_ref().filter(|_| dotted.is_none()), sw.filter(|w| *w > 0.)) {
                        (Some(d), _) if tile.is_some_and(|t| t > 0.) => {
                            // Dots all over a box, in its color.
                            let size = tile.unwrap_or(1.);
                            valid_coords([size])?;
                            for item in items {
                                let PaintItemInput::Rect { x, y, w, h, fill } = item else { continue };
                                valid_coords([*x, *y, *w, *h])?;
                                let Some(color) = visible(fill.as_deref().and_then(Color::parse)) else { continue };
                                let tile = self.dots(drawing, d, color, size)?;
                                let mut dots = PageDrawing::new(drawing.width, drawing.height)?;
                                dots.content.x_object(Name(b"D"));
                                dots.xobjects.insert(tile, "D".into());
                                self.fill_tiled(drawing, dots, [size; 2], size / 32., drawing.space.then_local(inner), [*x, *y, *w, *h])?;
                            }
                        }
                        (Some(d), Some(width)) => {
                            // What the line is filled with, showing only where the line is.
                            valid_coords([width])?;
                            let mut mask = PageDrawing::new(drawing.width, drawing.height)?;
                            mask.content.set_stroke_gray(1.).set_line_width(width as f32);
                            set_dash(&mut mask.content, dash.as_deref(), width);
                            svg_path::path(&mut mask.content, d)?;
                            mask.content.stroke();
                            let mask = self.form(mask, [0., 0., *w, *h], Group::Mask)?;
                            self.set_mask(drawing, mask);
                            self.draw_together(drawing, items, styles, specs, inner, [0., 0., *w, *h])?;
                        }
                        (Some(d), None) => {
                            svg_path::path(&mut drawing.content, d)?;
                            drawing.content.clip_nonzero().end_path();
                            self.draw_items(drawing, items, styles, specs, inner)?;
                        }
                        (None, _) if alpha.is_some_and(|a| a < 1.) => {
                            self.set_opacity(drawing, alpha.unwrap_or(1.) as f32, 1.);
                            self.draw_together(drawing, items, styles, specs, inner, [0., 0., *w, *h])?;
                        }
                        (None, _) => self.draw_items(drawing, items, styles, specs, inner)?,
                    }
                    drawing.ink = outer;
                    drawing.content.restore_state();
                }
                PaintItemInput::Text { x, y, w, s, text, ws, link, rtl, invisible } => {
                    let style = styles.get(*s).ok_or_else(|| format!("Unknown PDF paint style {s}"))?;
                    let run = TextRun { text, bounds: [*x, *y, *w], spacing: ws.unwrap_or(0.), rtl: *rtl, invisible: *invisible };
                    let rect = self.draw_text(drawing, run, style, &specs[*s], None)?;
                    if let Some(uri) = link.as_deref().filter(|uri| safe_uri(uri)) {
                        self.link(drawing, transform, rect, uri);
                    }
                }
            }
        }
        Ok(())
    }

    /// Draws items as one picture, which a mask or an opacity set before it goes for as a whole.
    fn draw_together(
        &mut self,
        drawing: &mut PageDrawing,
        items: &[PaintItemInput],
        styles: &[PaintStyleInput],
        specs: &[ParsedStyle],
        transform: Matrix,
        rect: [f64; 4],
    ) -> Result<(), String> {
        let mut inner = PageDrawing::new(drawing.width, drawing.height)?;
        inner.space = transform.undone().unwrap_or(Matrix::IDENTITY);
        self.draw_items(&mut inner, items, styles, specs, transform)?;
        drawing.annots.append(&mut inner.annots);
        let id = self.form(inner, rect, Group::Together)?;
        let name = drawing.xobjects.entry(id).or_insert_with(|| format!("Fm{}", id.get()));
        drawing.content.x_object(Name(name.as_bytes()));
        Ok(())
    }

    /// The CSS gradient over a box at `at` as what fills text there.
    fn ink(&mut self, page: &mut PageDrawing, css: &str, [w, h]: [f64; 2], at: Matrix) -> Result<Option<Ink>, String> {
        let Some(gradient) = Gradient::parse(css, w, h) else { return Ok(None) };
        let (space, coords) = placed(&gradient, [0., 0., w, h]);
        let at = page.space.then_local(at).then_local(space);
        if !coords.iter().chain(&at.0).all(|&v| finite_f32(v)) {
            return Ok(None);
        }
        let Some(shading) = self.shading(&gradient, coords, false) else { return Ok(None) };
        let id = self.next.bump();
        self.pdf.shading_pattern(id).shading_ref(shading).matrix(at.0.map(|v| v as f32));
        let pattern = format!("Pa{}", id.get());
        page.patterns.insert(id, pattern.clone());
        let alpha = gradient.stops[0].1.alpha();
        if gradient.stops.iter().all(|(_, c)| c.alpha() == alpha) {
            return Ok(Some(Ink { pattern, alpha, mask: None }));
        }
        let mask = self.gradient_mask(page, &gradient, space, coords, [0., 0., w, h])?;
        Ok(Some(Ink { pattern, alpha: 1., mask }))
    }

    /// A color with dots in another over it, repeated in squares `size` big from where `at` puts them, as
    /// what fills text there.
    fn dotted_ink(&mut self, page: &mut PageDrawing, d: &str, colors: [&str; 2], size: f64, at: Matrix) -> Result<Option<Ink>, String> {
        let at = page.space.then_local(at);
        let [Some(behind), Some(front)] = colors.map(Color::parse) else { return Ok(None) };
        if !at.0.iter().chain([&size]).all(|&v| finite_f32(v)) || size <= 0. {
            return Ok(None);
        }
        // What goes over the next squares hides the lines some viewers show between them, but would show
        // twice there if it's see-through.
        let over = |color: Color| if color.alpha() == 1. { size / 32. } else { 0. };
        let mut square = PageDrawing::new(page.width, page.height)?;
        square.content.save_state();
        self.path_style(&mut square, Some(behind), None, 0., None);
        rectangle(&mut square.content, [0., 0., size + over(behind), size + over(behind)]);
        square.content.fill_nonzero().restore_state();
        if front.alpha() > 0. {
            let dots = self.dots(page, d, front, size)?;
            square.content.x_object(Name(b"D"));
            square.xobjects.insert(dots, "D".into());
        }
        let pattern = self.tiled(page, square, [size; 2], over(front), at)?;
        Ok(Some(Ink { pattern, alpha: 1., mask: None }))
    }

    /// How solid a gradient is along it, to mask what's drawn over `rect` with.
    fn gradient_mask(
        &mut self,
        page: &PageDrawing,
        gradient: &Gradient,
        space: Matrix,
        coords: [f64; 4],
        rect: [f64; 4],
    ) -> Result<Option<Ref>, String> {
        let [x, y, w, h] = rect;
        let Some(shade) = self.shading(gradient, coords, true).filter(|_| finite_f32(x + w) && finite_f32(y + h)) else { return Ok(None) };
        let mut mask = PageDrawing::new(page.width, page.height)?;
        space.apply(&mut mask.content);
        mask.content.shading(Name(b"S"));
        mask.shadings.insert(shade, "S".into());
        self.form(mask, rect, Group::Mask).map(Some)
    }

    /// One of a pattern's squares, `size` big. A deck's cells and shapes share a few, so each is written once.
    fn dots(&mut self, page: &PageDrawing, d: &str, color: Color, size: f64) -> Result<Ref, String> {
        let key = format!("{:?} {size} {d}", color.0);
        if let Some(&id) = self.dots.get(&key) {
            return Ok(id);
        }
        let mut dots = PageDrawing::new(page.width, page.height)?;
        self.path_style(&mut dots, Some(color), None, 0., None);
        // It goes on a little over the next ones, with what they have there: some viewers show a line
        // between squares that only meet.
        for [right, down] in [[0., 0.], [size, 0.], [0., size], [size, size]] {
            dots.content.save_state();
            Matrix::translate(right, down).apply(&mut dots.content);
            svg_path::path(&mut dots.content, d)?;
            dots.content.fill_nonzero().restore_state();
        }
        let id = self.form(dots, [0., 0., size * 1.05, size * 1.05], Group::None)?;
        if self.dots.len() < MAX_SHARED {
            self.dots.insert(key, id);
        }
        Ok(id)
    }

    /// Fills `rect` with `tile`, `size` big and reaching `over` the next ones, repeated from where `at`
    /// puts it.
    fn fill_tiled(
        &mut self,
        page: &mut PageDrawing,
        tile: PageDrawing,
        size: [f64; 2],
        over: f64,
        at: Matrix,
        rect: [f64; 4],
    ) -> Result<(), String> {
        let name = self.tiled(page, tile, size, over, at)?;
        page.content.save_state();
        page.content.set_fill_color_space(ColorSpaceOperand::Pattern).set_fill_pattern(None, Name(name.as_bytes()));
        rectangle(&mut page.content, rect);
        page.content.fill_nonzero().restore_state();
        Ok(())
    }

    /// `tile` as a pattern of the page's, and its name there.
    fn tiled(&mut self, page: &mut PageDrawing, tile: PageDrawing, size: [f64; 2], over: f64, at: Matrix) -> Result<String, String> {
        let id = self.next.bump();
        let data = flate(&tile.content.finish())?;
        let [w, h] = size.map(|v| v as f32);
        let mut pattern = self.pdf.tiling_pattern(id, &data);
        pattern.filter(Filter::FlateDecode);
        pattern.tiling_type(TilingType::ConstantSpacing).paint_type(PaintType::Colored);
        pattern.bbox(Rect::new(0., 0., w + over as f32, h + over as f32)).x_step(w).y_step(h).matrix(at.0.map(|v| v as f32));
        let mut resources = pattern.resources();
        resources.x_objects().pairs(tile.xobjects.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        resources.ext_g_states().pairs(tile.states.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        resources.finish();
        pattern.finish();
        let name = format!("Pa{}", id.get());
        page.patterns.insert(id, name.clone());
        Ok(name)
    }

    fn link(&mut self, page: &mut PageDrawing, transform: Matrix, [x, y, w, h]: [f64; 4], uri: &str) {
        let points = [transform.point(x, y), transform.point(x + w, y), transform.point(x, y + h), transform.point(x + w, y + h)];
        if !points.iter().all(|p| finite_f32(p[0]) && finite_f32(p[1])) {
            return;
        }
        let [x1, y1, x2, y2] =
            points.iter().fold([page.width, page.height, 0., 0.], |[l, b, r, t], &[x, y]| [l.min(x), b.min(y), r.max(x), t.max(y)]);
        let rect = [x1.max(0.), y1.max(0.), x2.min(page.width), y2.min(page.height)];
        if !rect.iter().all(|&v| finite_f32(v)) || rect[0] >= rect[2] || rect[1] >= rect[3] {
            return;
        }
        let id = self.next.bump();
        let mut annot = self.pdf.annotation(id);
        let [l, b, r, t] = rect.map(|v| v as f32);
        annot.subtype(AnnotationType::Link).rect(Rect::new(l, b, r, t)).border(0., 0., 0., None);
        annot.action().action_type(ActionType::Uri).uri(Str(uri.as_bytes()));
        page.annots.push(id);
    }

    fn draw_rect(&mut self, page: &mut PageDrawing, rect: [f64; 4], fill: Option<&str>) -> Result<(), String> {
        let Some(fill) = fill else {
            return Ok(());
        };
        let [_, _, w, h] = rect;
        if !rect.iter().all(|&v| finite_f32(v)) || w <= 0. || h <= 0. {
            return Ok(());
        }
        if let Some(color) = visible(Color::parse(fill)) {
            page.content.save_state();
            self.path_style(page, Some(color), None, 0., None);
            rectangle(&mut page.content, rect);
            page.content.fill_nonzero().restore_state();
        } else if let Some(gradient) = Gradient::parse(fill, w, h) {
            let (space, coords) = placed(&gradient, rect);
            if !coords.iter().chain(&space.0).all(|&v| finite_f32(v)) {
                return Ok(());
            }
            let Some(id) = self.shading(&gradient, coords, false) else {
                return Ok(());
            };
            let name = format!("Sh{}", id.get());
            page.content.save_state();
            clip_rect(&mut page.content, rect);
            let alpha = gradient.stops[0].1.alpha();
            if gradient.stops.iter().all(|(_, c)| c.alpha() == alpha) {
                self.set_opacity(page, alpha, 1.);
            } else if let Some(mask) = self.gradient_mask(page, &gradient, space, coords, rect)? {
                self.set_mask(page, mask);
            }
            space.apply(&mut page.content);
            page.content.shading(Name(name.as_bytes())).restore_state();
            page.shadings.insert(id, name);
        }
        Ok(())
    }

    /// A drawing as a picture of its own, showing what's in `rect`.
    fn form(&mut self, drawing: PageDrawing, [x, y, w, h]: [f64; 4], group: Group) -> Result<Ref, String> {
        let id = self.next.bump();
        let data = flate(&drawing.content.finish())?;
        let mut form = self.pdf.form_xobject(id, &data);
        form.filter(Filter::FlateDecode);
        form.bbox(Rect::new(x as f32, y as f32, (x + w) as f32, (y + h) as f32));
        let mut resources = form.resources();
        resources.pair(Name(b"Font"), Ref::new(4));
        resources.x_objects().pairs(drawing.xobjects.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        resources.ext_g_states().pairs(drawing.states.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        resources.shadings().pairs(drawing.shadings.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        resources.patterns().pairs(drawing.patterns.iter().map(|(&id, name)| (Name(name.as_bytes()), id)));
        resources.finish();
        if group != Group::None {
            let mut attributes = form.group();
            attributes.transparency().isolated(true);
            if group == Group::Mask {
                attributes.color_space().device_gray();
            } else {
                attributes.color_space().device_rgb();
            }
            attributes.finish();
        }
        form.finish();
        Ok(id)
    }

    /// Shows what's drawn next only as much as `form` is white.
    fn set_mask(&mut self, page: &mut PageDrawing, form: Ref) {
        let state = self.next.bump();
        self.pdf.ext_graphics(state).soft_mask().subtype(MaskType::Luminosity).group(form);
        apply_state(page, state);
    }

    /// A gradient's shading. `coords` are where a linear one starts and ends; a radial one goes out
    /// from (0, 0) to the circle of radius 1.
    fn shading(&mut self, gradient: &Gradient, [x1, y1, x2, y2]: [f64; 4], alpha: bool) -> Option<Ref> {
        let radial = matches!(gradient.shape, Shape::Radial { .. });
        let mut stops = gradient.stops.clone();
        let first = stops[0];
        let last = stops[stops.len() - 1];
        if first.0 > 0. {
            stops.insert(0, (0., first.1));
        }
        if last.0 < 1. {
            stops.push((1., last.1));
        }
        let min = stops[0].0;
        let max = stops[stops.len() - 1].0;
        let span = max - min;
        if !min.is_finite() || !max.is_finite() || !span.is_finite() || span <= 0. {
            return None;
        }
        let raw_coords = [x1 + (x2 - x1) * min, y1 + (y2 - y1) * min, x1 + (x2 - x1) * max, y1 + (y2 - y1) * max];
        if !raw_coords.iter().all(|&v| finite_f32(v)) {
            return None;
        }
        let offset = |v: f64| ((v - min) / span) as f32;
        let mut segments = Vec::new();
        for pair in stops.windows(2) {
            let [(start, a), (end, b)] = [pair[0], pair[1]];
            let s = offset(start);
            let e = offset(end);
            if !s.is_finite() || !e.is_finite() || s >= e {
                continue;
            }
            segments.push((e, a, b));
        }
        if segments.is_empty() {
            segments.push((1.0, first.1, last.1));
        }
        let components = |color: Color| {
            if alpha {
                vec![color.alpha()]
            } else {
                color.0[..3].to_vec()
            }
        };
        let segments: Vec<_> = segments.into_iter().map(|(end, a, b)| (end, components(a), components(b))).collect();
        let function = self.ramp(&segments);
        let id = self.next.bump();
        let mut shading = self.pdf.function_shading(id);
        if radial {
            let circles = [0., 0., min.max(0.), 0., 0., max];
            shading.shading_type(FunctionShadingType::Radial).function(function).coords(circles.map(|v| v as f32));
        } else {
            shading.shading_type(FunctionShadingType::Axial).function(function).coords(raw_coords.map(|v| v as f32));
        }
        shading.extend([true, true]);
        if alpha {
            shading.color_space().device_gray();
        } else {
            shading.color_space().device_rgb();
        }
        Some(id)
    }

    /// The function from how far along a gradient is to its color: from each segment's first color to
    /// its second, by where the segment ends. A document's shapes share a few looks, so each is written once.
    fn ramp(&mut self, segments: &[(f32, Vec<f32>, Vec<f32>)]) -> Ref {
        let mut key = vec![segments.len() as u32];
        key.extend(segments.iter().flat_map(|(end, a, b)| std::iter::once(end).chain(a).chain(b)).map(|v| v.to_bits()));
        if let Some(&function) = self.ramps.get(&key) {
            return function;
        }
        let mut functions = Vec::with_capacity(segments.len());
        for (_, a, b) in segments {
            let id = self.next.bump();
            self.pdf.exponential_function(id).domain([0., 1.]).c0(a.iter().copied()).c1(b.iter().copied()).n(1.);
            functions.push(id);
        }
        let function = self.next.bump();
        self.pdf
            .stitching_function(function)
            .domain([0., 1.])
            .functions(functions.iter().copied())
            .bounds(segments[..segments.len() - 1].iter().map(|s| s.0))
            .encode(functions.iter().flat_map(|_| [0., 1.]));
        if self.ramps.len() < MAX_SHARED {
            self.ramps.insert(key, function);
        }
        function
    }
}

/// Where a gradient over a box is drawn, and the space it's drawn in: a radial one is a circle of
/// radius 1 there.
fn placed(gradient: &Gradient, [x, y, w, h]: [f64; 4]) -> (Matrix, [f64; 4]) {
    match gradient.shape {
        Shape::Linear([dx, dy]) => {
            let length = (dx.abs() * w + dy.abs() * h) / 2.;
            let center = [x + w / 2., y + h / 2.];
            let ends = [center[0] - dx * length, center[1] - dy * length, center[0] + dx * length, center[1] + dy * length];
            (Matrix::IDENTITY, ends)
        }
        Shape::Radial { center, radii } => {
            (Matrix::translate(x + center[0], y + center[1]).then_local(Matrix::scale(radii[0], radii[1])), [0., 0., 1., 0.])
        }
    }
}

/// The most gradients, and the most patterns, kept to use again. One past that is written again each time.
const MAX_SHARED: usize = 1024;

const MAX_COORD: f64 = 1e12;

fn finite_f32(v: f64) -> bool {
    v.is_finite() && (v as f32).is_finite()
}

fn valid_coords<const N: usize>(vals: [f64; N]) -> Result<(), String> {
    if vals.iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD) {
        Ok(())
    } else {
        Err("Invalid PDF coordinates".into())
    }
}

fn cropped_rect([x, y, w, h]: [f64; 4], crop: Option<[f64; 4]>) -> [f64; 4] {
    let [l, t, r, b] = match crop {
        Some(c) if c.iter().all(|v| v.is_finite() && v.abs() <= 100.) => c,
        _ => [0.; 4],
    };
    let iw = w / (1. - l - r).max(0.01);
    let ih = h / (1. - t - b).max(0.01);
    let out = [x - l * iw, y - t * ih, iw, ih];
    if out.iter().all(|v| finite_f32(*v)) {
        out
    } else {
        [x, y, w, h]
    }
}

fn visible(color: Option<Color>) -> Option<Color> {
    color.filter(|c| c.alpha() > 0.)
}

fn apply_state(page: &mut PageDrawing, id: Ref) {
    let name = page.states.entry(id).or_insert_with(|| format!("Gs{}", id.get()));
    page.content.set_parameters(Name(name.as_bytes()));
}

fn fill_rgb(content: &mut Content, Color([r, g, b, _]): Color) {
    content.set_fill_rgb(r, g, b);
}

fn stroke_rgb(content: &mut Content, Color([r, g, b, _]): Color) {
    content.set_stroke_rgb(r, g, b);
}

fn rectangle(content: &mut Content, [x, y, w, h]: [f64; 4]) {
    content.rect(x as f32, y as f32, w as f32, h as f32);
}

fn clip_rect(content: &mut Content, rect: [f64; 4]) {
    rectangle(content, rect);
    content.clip_nonzero().end_path();
}

fn paint_path(content: &mut Content, fill: Option<Color>, stroke: Option<Color>, even_odd: bool) {
    match (fill.is_some(), stroke.is_some(), even_odd) {
        (true, true, true) => content.fill_even_odd_and_stroke(),
        (true, true, false) => content.fill_nonzero_and_stroke(),
        (true, false, true) => content.fill_even_odd(),
        (true, false, false) => content.fill_nonzero(),
        (false, true, _) => content.stroke(),
        _ => content.end_path(),
    };
}

fn line(content: &mut Content, [x1, y1, x2, y2]: [f64; 4]) {
    content.move_to(x1 as f32, y1 as f32).line_to(x2 as f32, y2 as f32).stroke();
}

fn set_dash(content: &mut Content, dash: Option<&str>, width: f64) {
    let width = width as f32;
    // As `dashes` in crates/office-engine/src/html.rs, but for round dots.
    let widths = |lengths: &[f32]| lengths.iter().map(|l| l * width).collect();
    let pattern: Vec<f32> = match dash {
        Some("dash") => widths(&[4., 3.]),
        Some("lgDash") => widths(&[8., 3.]),
        Some("dashDot") => widths(&[4., 3., 1., 3.]),
        Some("lgDashDot") => widths(&[8., 3., 1., 3.]),
        Some("lgDashDotDot") => widths(&[8., 3., 1., 3., 1., 3.]),
        Some("dot") => widths(&[1., 3.]),
        Some("sysDash") => widths(&[3., 1.]),
        Some("sysDot") => widths(&[1., 1.]),
        Some("sysDashDot") => widths(&[3., 1., 1., 1.]),
        Some("sysDashDotDot") => widths(&[3., 1., 1., 1., 1., 1.]),
        Some("dashed") => widths(&[3., 2.]),
        Some("dotted") => {
            content.set_line_cap(LineCapStyle::RoundCap);
            vec![0., width * 2.]
        }
        Some(value) => value
            .split(|ch: char| ch == ',' || ch.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|value| value.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default(),
        None => return,
    };
    if pattern.iter().any(|v| *v > 0.) {
        content.set_dash_pattern(pattern, 0.);
    }
}

fn draw_decoration(content: &mut Content, [x, y, w, size]: [f64; 4], decoration: &str) {
    let thickness = (size / 16.).max(0.4);
    let tokens: Vec<_> = decoration.split_whitespace().collect();
    let ends = [("underline", y + size * 0.115), ("line-through", y - size * 0.28), ("overline", y - size * 0.78)];
    if let Some(color) = tokens.iter().find_map(|s| Color::parse(s)) {
        stroke_rgb(content, color);
    }
    let dash = tokens.iter().find(|&&s| matches!(s, "dashed" | "dotted")).copied();
    content.set_line_width(thickness as f32);
    set_dash(content, dash, thickness);
    for (kind, baseline) in ends {
        if !tokens.contains(&kind) {
            continue;
        }
        if tokens.contains(&"wavy") && w > 0. {
            let count = (w / (4. * thickness)).ceil().clamp(1., 10_000.) as usize;
            let step = w / count as f64;
            content.move_to(x as f32, baseline as f32);
            for i in 0..count {
                let left = x + i as f64 * step;
                let bend = if i % 2 == 0 { thickness } else { -thickness };
                content.cubic_to(
                    (left + step / 3.) as f32,
                    (baseline + bend) as f32,
                    (left + 2. * step / 3.) as f32,
                    (baseline + bend) as f32,
                    (left + step) as f32,
                    baseline as f32,
                );
            }
            content.stroke();
        } else {
            line(content, [x, baseline, x + w, baseline]);
            if tokens.contains(&"double") {
                line(content, [x, baseline + 1.8 * thickness, x + w, baseline + 1.8 * thickness]);
            }
        }
    }
}

fn safe_uri(uri: &str) -> bool {
    if uri.chars().any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\') {
        return false;
    }
    let Some((scheme, rest)) = uri.split_once(':') else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("mailto") {
        !rest.is_empty()
    } else if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") {
        rest.strip_prefix("//").is_some_and(|site| !site.is_empty() && !site.starts_with(['/', '?', '#']))
    } else {
        false
    }
}

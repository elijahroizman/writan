//! What the editor's inspector and slide strip read about slides and their frames: positions in
//! pixels, the formatting text and shapes show, tables' shape, slides' layouts, notes and
//! transitions.

use office_core::drawing::{color::say, Color, Fill};
use office_core::model::{Align, Block, Frame, FrameContent, RunProps, Strike, Table};
use office_core::xml::ns;
use serde::Serialize;

use super::draw::{Drawer, Map, SlideCtx};
use super::table_style::{self, TableStyle};
use super::text::{self, Paint};
use super::SlidesView;
use office_engine::measure::Measurer;
use office_engine::para::Ctx;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLook {
    pub font_family: Option<String>,
    /// Points.
    pub font_size: Option<f64>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    /// As [`look::say`] says it.
    pub color: Option<String>,
    pub align: &'static str,
}

impl TextLook {
    /// How text with these properties looks, in `color` unless that's the plain one.
    pub(super) fn of(paint: &Paint, run: &RunProps, color: Option<&Color>, align: Option<Align>) -> TextLook {
        TextLook {
            font_family: run.font.clone().or_else(|| Some(paint.body_font())),
            font_size: Some(run.size.map(|s| s.points()).unwrap_or(18.0)),
            bold: run.bold == Some(true),
            italic: run.italic == Some(true),
            underline: run.underline.as_deref().is_some_and(|u| u != "none"),
            strikethrough: run.strike.is_some_and(|s| s != Strike::None),
            color: color.map(|c| say(c, paint.color(c))),
            align: match align {
                Some(Align::Center) => "center",
                Some(Align::Right) => "right",
                Some(Align::Justify | Align::Distribute) => "justify",
                _ => "left",
            },
        }
    }
}

/// How the text in a table's first cell looks.
fn first_cell(paint: &Paint, t: &Table, style: &TableStyle) -> Option<TextLook> {
    let Block::Paragraph(p) = t.rows.first()?.cells.first()?.blocks.first()? else { return None };
    let part = table_style::text_for(t, style, 0, 0);
    let mut run = RunProps { bold: part.bold, ..Default::default() };
    if let Some(own) = p.runs().next().map(|r| &r.props).or(p.mark.as_deref()) {
        run.overlay(own);
    }
    let color = run.color.clone().or(part.color).unwrap_or_else(|| Color::scheme("tx1"));
    Some(TextLook::of(paint, &run, Some(&color), p.props.align))
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeLook {
    /// `solid` or `none`.
    pub fill_mode: &'static str,
    pub fill_color: Option<String>,
    pub stroke_color: Option<String>,
    /// Points.
    pub stroke_width: f64,
    /// What it's filled with, when that isn't one color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill_kind: Option<&'static str>,
    /// The effects it has, by name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableInfo {
    pub rows: usize,
    pub columns: usize,
    /// Whether there's text that goes when the last row does, and the last column.
    pub last_row_text: bool,
    pub last_column_text: bool,
    pub header: bool,
    pub banded: bool,
    pub style: Option<String>,
    pub text_style: Option<TextLook>,
}

/// A frame as the inspector sees it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Element {
    pub id: String,
    /// `text`, `shape`, `connector`, `image`, `table`, `group`, `chart`, `other`.
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub math_tag: Option<String>,
    /// Left out for one that can't have any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<office_core::drawing::AltText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<office_core::model::Link>,
    /// Where a click goes in a slideshow: `nextslide`, `firstslide`, `endshow`…, or `slide:` and a slide's part.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump: Option<String>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_style: Option<TextLook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape_style: Option<ShapeLook>,
    /// Which of DrawingML's shapes it is, unless its outline is its own, and the adjustments it sets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub adjust: Vec<(String, f64)>,
    /// The shapes a line's ends are attached to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attached: Option<[Option<String>; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<TableInfo>,
    /// All the frame's text, paragraphs on their own lines.
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// A placeholder still where its layout puts it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub from_layout: bool,
    /// A SmartArt diagram with shapes that can be animated one by one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub diagram: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Element>,
    /// The picture's media, for cropping.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    /// The video or sound it plays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<super::Clip>,
    /// Crop shares (left, top, right, bottom), 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f64; 4]>,
}

/// A slide as the strip and inspector see it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideInfo {
    pub id: String,
    pub hidden: bool,
    pub layout: Option<String>,
    pub layout_name: Option<String>,
    pub notes: String,
    /// A title slide, which footers can be kept off.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub title: bool,
    /// The slide number, date and footer it shows.
    pub footers: super::footers::Shown,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition: Option<crate::Transition>,
    /// Whether anything on it is animated.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub animated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<super::CommentView>,
    pub revision: u64,
}

/// A layout new slides can go on.
#[derive(Clone, Debug, Serialize)]
pub struct LayoutInfo {
    pub path: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

impl SlidesView {
    pub fn slide_infos(&self) -> Vec<SlideInfo> {
        self.slides()
            .iter()
            .enumerate()
            .map(|(i, s)| SlideInfo {
                id: s.part.clone().unwrap_or_else(|| format!("new-{}", self.revisions.get(i).copied().unwrap_or(0))),
                hidden: s.hidden,
                layout: s.layout.clone(),
                layout_name: crate::template(&self.doc, s.layout.as_deref()).map(|t| self.layout_title(t)),
                notes: crate::notes_text(&self.doc, i),
                title: self.is_title(s),
                footers: super::footers::shown(s),
                transition: crate::transition(s).filter(|t| !t.kind.is_empty() || !t.on_click || t.after_ms.is_some()),
                animated: crate::timing::has(s) && super::on_demand::read_timing_animates(s),
                comments: if super::comments::has_any(s) { super::on_demand::read_comment_views(s) } else { Vec::new() },
                revision: self.revisions.get(i).copied().unwrap_or(0),
            })
            .collect()
    }

    pub fn layout_infos(&self) -> Vec<LayoutInfo> {
        crate::layouts(&self.doc)
            .into_iter()
            .map(|t| LayoutInfo { path: t.part.clone(), name: self.layout_title(t), kind: t.layout_type.clone() })
            .collect()
    }

    /// A layout's name, and its master's too when another master has one of the same name.
    fn layout_title(&self, t: &crate::Template) -> String {
        let name = |t: &crate::Template| if t.name.is_empty() { t.layout_type.clone().unwrap_or_default() } else { t.name.clone() };
        let own = name(t);
        let master = |t: &crate::Template| crate::template(&self.doc, t.master.as_deref());
        if !crate::layouts(&self.doc).iter().any(|o| o.master != t.master && name(o) == own) {
            return own;
        }
        match master(t).and_then(|m| m.theme.as_ref()).filter(|theme| !theme.name.is_empty()) {
            Some(theme) => format!("{own} ({})", theme.name),
            None => own,
        }
    }

    /// The slide's frames as the inspector sees them. Reuses cached unchanged frames on single-frame edits.
    pub fn elements(&mut self, host: &mut dyn Measurer, index: usize) -> Vec<Element> {
        let theme_ver = self.theme_ver;
        let layouts_ver = self.layouts_ver;
        let can_reuse =
            self.elements_cache.as_ref().is_some_and(|c| c.index == index && c.theme_ver == theme_ver && c.layouts_ver == layouts_ver);
        if can_reuse {
            let mut cache = self.elements_cache.take().unwrap();
            let caret = self.caret_para(index);
            let SlidesView { doc, art, tables, measure, styles, cache: flow_cache, graphics, .. } = self;
            if let Some(slide) = super::designs::slide_in(doc, index) {
                if cache.items.len() == slide.frames.len() && cache.items.iter().zip(&slide.frames).all(|((id, _), f)| *id == f.id) {
                    if !cache.dirty_frames.is_empty() {
                        let mut ctx = Ctx { host, measure, styles };
                        let mut d = Drawer { doc, art, tables, ctx: &mut ctx, cache: flow_cache, graphics, caret };
                        let sctx = SlideCtx::new(doc, art, slide);
                        let part = slide.relationship_part();
                        for dirty_id in cache.dirty_frames.drain(..) {
                            if let Some((slot, f)) = cache.items.iter_mut().zip(&slide.frames).find(|((_, _), f)| f.id == dirty_id) {
                                slot.1 = element(&mut d, &sctx, f, Map::IDENTITY, part);
                            }
                        }
                    }
                    let out: Vec<Element> = cache.items.iter().map(|(_, el)| el.clone()).collect();
                    self.elements_cache = Some(cache);
                    return out;
                }
            }
        }
        let caret = self.caret_para(index);
        let SlidesView { doc, art, tables, measure, styles, cache, graphics, .. } = self;
        let Some(slide) = super::designs::slide_in(doc, index) else { return Vec::new() };
        let mut ctx = Ctx { host, measure, styles };
        let mut d = Drawer { doc, art, tables, ctx: &mut ctx, cache, graphics, caret };
        let sctx = SlideCtx::new(doc, art, slide);
        let out: Vec<Element> = slide.frames.iter().map(|f| element(&mut d, &sctx, f, Map::IDENTITY, slide.relationship_part())).collect();
        let items = slide.frames.iter().map(|f| f.id).zip(out.iter().cloned()).collect();
        self.elements_cache = Some(ElementsCache { index, theme_ver, layouts_ver, items, dirty_frames: Vec::new() });
        out
    }

    /// When only one or a few frames changed on `index` since the last full `elements()` call,
    /// recomputes and returns only those updated `(index_in_slide, Element)` pairs; returns `None`
    /// when a full `elements()` fetch is needed.
    pub fn elements_patch(&mut self, host: &mut dyn Measurer, index: usize) -> Option<Vec<(usize, Element)>> {
        let theme_ver = self.theme_ver;
        let layouts_ver = self.layouts_ver;
        let valid =
            self.elements_cache.as_ref().is_some_and(|c| c.index == index && c.theme_ver == theme_ver && c.layouts_ver == layouts_ver);
        if !valid {
            return None;
        }
        let mut cache = self.elements_cache.take()?;
        let caret = self.caret_para(index);
        let SlidesView { doc, art, tables, measure, styles, cache: flow_cache, graphics, .. } = self;
        let slide = super::designs::slide_in(doc, index)?;
        if cache.items.len() != slide.frames.len() || !cache.items.iter().zip(&slide.frames).all(|((id, _), f)| *id == f.id) {
            return None;
        }
        let mut patched = Vec::new();
        if !cache.dirty_frames.is_empty() {
            let mut ctx = Ctx { host, measure, styles };
            let mut d = Drawer { doc, art, tables, ctx: &mut ctx, cache: flow_cache, graphics, caret };
            let sctx = SlideCtx::new(doc, art, slide);
            let part = slide.relationship_part();
            let mut seen = Vec::new();
            for dirty_id in cache.dirty_frames.drain(..) {
                if seen.contains(&dirty_id) {
                    continue;
                }
                seen.push(dirty_id);
                if let Some((pos, (slot, f))) = cache.items.iter_mut().zip(&slide.frames).enumerate().find(|(_, (_, f))| f.id == dirty_id) {
                    let el = element(&mut d, &sctx, f, Map::IDENTITY, part);
                    slot.1 = el.clone();
                    patched.push((pos, el));
                }
            }
        }
        self.elements_cache = Some(cache);
        Some(patched)
    }
}

pub(crate) struct ElementsCache {
    pub(crate) index: usize,
    pub(crate) theme_ver: u64,
    pub(crate) layouts_ver: u64,
    pub(crate) items: Vec<(u32, Element)>,
    pub(crate) dirty_frames: Vec<u32>,
}

fn element(d: &mut Drawer, sctx: &SlideCtx<'_>, f: &Frame, map: Map, part: Option<&str>) -> Element {
    let b = d.boxed_with(sctx.tpl_layout, sctx.tpl_master, f, map);
    let txbox = f.origin.get().and_then(|o| o.path(ns::P, &["nvSpPr", "cNvSpPr"])).and_then(|c| c.attr("txBox")).is_some_and(|v| v == "1");
    let kind = match &f.content {
        FrameContent::Shape { connector: true, .. } => "connector",
        FrameContent::Shape { .. } if txbox || (f.placeholder.is_some() && f.shape.fill.is_none()) => "text",
        FrameContent::Shape { .. } => "shape",
        FrameContent::Picture { .. } => "image",
        FrameContent::Table { .. } => "table",
        FrameContent::Group { .. } => "group",
        FrameContent::Raw { .. } if d.graphics.is_chart(d.doc, part, &f.content) => "chart",
        FrameContent::Raw { .. } => "other",
    };
    let diagram = matches!(&f.content, FrameContent::Raw { xml, .. } if xml.path(ns::A, &["graphic", "graphicData"]).is_some_and(office_core::formats::diagram::is_diagram));
    let shape_look = match &f.content {
        FrameContent::Shape { .. } => {
            let c = text::cascade_with(d.doc, sctx.art_layout, sctx.art_master, f);
            Some(d.look_with(&sctx.paint, f, &c))
        }
        _ => None,
    };
    let text_style = match &f.content {
        FrameContent::Shape { text: Some(body), .. } => {
            let first = crate::resolve_first_with_templates(d.doc, sctx.tpl_layout, sctx.tpl_master, f);
            let run = first
                .as_ref()
                .and_then(|(_, r)| r.clone())
                .or_else(|| body.paragraphs.first()?.mark.as_deref().cloned())
                .unwrap_or_default();
            let shape = shape_look.as_ref().unwrap();
            Some(TextLook::of(&sctx.paint, &run, run.color.as_ref().or(shape.text_color.as_ref()), first.and_then(|(p, _)| p.align)))
        }
        _ => None,
    };
    let shape_style = shape_look.as_ref().map(|look| ShapeLook {
        fill_mode: if look.fill.is_some() && !matches!(f.shape.fill, Some(Fill::None)) { "solid" } else { "none" },
        fill_color: look.fill.clone(),
        stroke_color: look.line.as_ref().map(|l| l.0.clone()),
        stroke_width: look.line.as_ref().map(|l| (l.1 * 72.0 / 96.0 * 100.0).round() / 100.0).unwrap_or(0.0),
        fill_kind: look.rich_fill.as_ref().map(|rich| rich.name()),
        effects: look.effects.names().into_iter().chain(look.solid.as_ref().map(|_| "3-D")).collect(),
    });
    let table = match &f.content {
        FrameContent::Table { table } => {
            let pr = table.origin.get().and_then(|o| o.child(ns::A, "tblPr"));
            let flag = |k: &str| pr.and_then(|p| p.attr(k)).and_then(office_core::units::parse_bool).unwrap_or(false);
            Some(TableInfo {
                rows: table.rows.len(),
                columns: table.columns.len(),
                last_row_text: table.rows.last().is_some_and(|r| r.cells.iter().any(super::table_cells::says_something)),
                last_column_text: table
                    .rows
                    .iter()
                    .filter_map(|r| r.cells.get(table.columns.len().checked_sub(1)?))
                    .any(super::table_cells::says_something),
                header: flag("firstRow"),
                banded: flag("bandRow"),
                style: table.style.clone(),
                text_style: first_cell(&sctx.paint, table, table_style::style_for(d.tables, table)),
            })
        }
        _ => None,
    };
    let children = match &f.content {
        FrameContent::Group { frames } => {
            let child = map.child(&f.shape.xfrm.clone().unwrap_or_default());
            frames.iter().map(|c| element(d, sctx, c, child, part)).collect()
        }
        _ => Vec::new(),
    };
    let (media, crop) = match &f.content {
        FrameContent::Picture { image } => (Some(image.media.clone()), f.origin.get().and_then(office_core::formats::dml::read_src_rect)),
        _ => (None, None),
    };
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    Element {
        id: f.id.to_string(),
        kind,
        name: f.name.clone(),
        link_tag: f.description.as_deref().filter(|t| t.starts_with(super::EXCEL_LINK_PREFIX)).map(str::to_string),
        math_tag: super::commands::frame_math_tag(f).map(str::to_string),
        alt: super::commands::alt_text(f),
        link: f.link.clone(),
        jump: super::clicks::jump_of(d.doc.package.as_ref(), part, f),
        x: r2(b.x),
        y: r2(b.y),
        width: r2(b.w),
        height: r2(b.h),
        rotation: r2(b.rot),
        flip_horizontal: b.flip_h,
        flip_vertical: b.flip_v,
        text_style,
        shape_style,
        preset: super::shapes::preset_of(f),
        attached: Some(super::connect::attached(f).map(|a| a.map(|(id, _)| id.to_string()))).filter(|a| *a != [None, None]),
        adjust: super::shapes::set_adjustments(f),
        table,
        text: f.paragraphs().iter().map(|p| p.plain_text()).collect::<Vec<_>>().join("\n"),
        placeholder: f.placeholder.as_ref().map(|p| p.kind.clone().unwrap_or_else(|| "body".into())),
        from_layout: f.placeholder.is_some() && f.shape.xfrm.is_none(),
        diagram,
        children,
        media,
        clip: super::clips::clip_of(d.doc, part, sctx.paint.slide(), f),
        crop,
    }
}

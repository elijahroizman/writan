//! Word's drawing that only some documents need (see [`office_engine::on_demand`]): every start
//! downloads Word's module when a recent file is a Word document. Making styles and the format painter
//! are here too, which few documents need either.

use std::rc::Rc;

use office_core::formats::{diagram, pptx};
use office_core::model::{Block, Body, Document, Inline, Paragraph};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item};
use office_engine::edit::{Edit, Splice};
use office_engine::measure::Measurer;
use office_engine::on_demand;
pub use office_engine::on_demand::{arrived, is_here, wanted};
use office_engine::para::Ctx;
use office_engine::pos::{Pos, Selection};
use office_engine::trail::Undone;
use office_slides::view::{Boxed, Graphics, ShapeArt};
use serde_json::Value;

use super::border_art;
use super::controls::{fillable, without_controls};
use super::drawing_edit::DrawingId;
use super::drawings::Shapes;
use super::resolve::resolved_latex_spec;
use super::shape_make::ShapeDraft;
use super::vml;
use super::{
    CellsDraft, ControlDraft, ControlState, FieldsUpdated, LayoutDraft, ListDraft, ParaFormat, RefDraft, RestrictionDraft, StoryId,
    StyleDraft, TableOp, WordView,
};

on_demand! {
    /// The shapes of the SmartArt diagram `data`, which sits in `part`.
    fn diagram(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, part: &str, data: &Element, size: (Emu, Emu), box_size: (f64, f64)
    ) -> Vec<Item>, else placeholder(box_size.0, box_size.1);
    {
        office_slides::view::paint_diagram(doc, ctx, drawn, part, data, size, box_size)
    }

    /// The chart in `data`, which sits in `part`; `None` for one that can't be read.
    fn chart(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, part: &str, data: &Element, w: f64, h: f64
    ) -> Option<Vec<Item>>, else Some(placeholder(w, h));
    {
        let chart = data.elements().find(|e| e.local == "chart")?;
        let target = pptx::chart_part(doc.package.as_ref()?, part, chart)?;
        Some(vec![office_slides::view::paint_chart(doc, ctx, drawn, &target, false, w, h)?])
    }

    /// A shape or text box (`wps:wsp`) and its text. `kept` is as for [`Shapes::drawing`].
    fn shape(
        shapes: &mut Shapes<'_>, ctx: &mut Ctx, part: &str, story: &[Block], shape: &Element, size: (f64, f64), kept: bool
    ) -> Option<Vec<Item>>, else Some(placeholder(size.0, size.1));
    {
        shapes.shape(ctx, part, story, shape, size, kept)
    }

    /// A shape in Word 2007's markup, in today's. Until then, one with nothing to show.
    fn old_shape(shape: &Element, pict: &Element) -> Element, else Element::new(vml::WPS, "wsp");
    {
        vml::shown(shape, pict).unwrap_or_else(|| Element::new(vml::WPS, "wsp"))
    }

    /// The outline and fill of `shape`, a picture's say, drawn the way a slide's are.
    fn outline(doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, part: &str, shape: &Element, b: Boxed) -> Option<ShapeArt>, else None;
    {
        office_slides::view::paint_shape(doc, ctx, drawn, part, shape, b, None)
    }

    /// A picture that's more than a rectangle: cut to `shape`'s outline, with that one's effects and line.
    fn cut_out(
        doc: &Document, ctx: &mut Ctx, drawn: &mut Graphics, part: &str, shape: &Element, b: Boxed, picture: Item
    ) -> Vec<Item>, else vec![picture];
    {
        // (Drawn as if it were what the shape is filled with.)
        let Item::Image { media, crop, .. } = &picture else { return vec![picture] };
        let art = office_slides::view::paint_shape(doc, ctx, drawn, part, shape, b, Some((media.clone(), *crop)));
        art.map_or_else(|| vec![picture], |art| art.with(ctx, Vec::new()))
    }

    /// What's in a group, with the group's effects (`a:effectLst`).
    fn group_effects(doc: &Document, ctx: &mut Ctx, list: &Element, b: Boxed, items: Vec<Item>) -> Vec<Item>, else items;
    {
        office_slides::view::paint_group(doc, ctx, list, b, items)
    }

    /// An equation laid out, from its LaTeX or its Office Math (`eq`). `None` without the math font too.
    fn equation(raw: &Element, eq: &Element, px: f64) -> Option<office_math::Layout>, else None;
    {
        let math = resolved_latex_spec(raw)
            .and_then(|(latex, display, _)| office_math::tex::parse(&latex, display).ok())
            .or_else(|| office_math::omml::read(eq))?;
        office_math::layout(&math, px)
    }

    /// The outlines of an equation, by its key in the layout cache.
    fn equation_paths(key: u64, scale: f64, layout: &office_math::Layout) -> office_math::CachedPaths, else Rc::new([]);
    {
        office_math::cached_paths(key, scale, layout)
    }

    /// A page's borders when they're made of pictures. `None` for a name that isn't one's.
    fn border_art(
        sides: &[Option<border_art::Art>; 4], edges: (f64, f64, f64, f64)
    ) -> Option<Vec<Item>>, else Some(Vec::new());
    {
        border_art::paint(sides, edges)
    }

    /// The LaTeX of an equation in Office Math, and whether it's on a line of its own.
    fn equation_tex(eq: &Element) -> Option<(String, bool)>, else None;
    {
        let math = office_math::omml::read(eq)?;
        Some((office_math::omml::to_tex(&math), math.display))
    }

    /// What the page has to know of the control the caret is in (`control_edit`).
    fn control_state(view: &WordView) -> Option<ControlState>, else None;
    {
        view.control_said_here()
    }

    fn control_outline(view: &WordView) -> Option<(Selection, bool)>, else None;
    {
        view.control_outline()
    }

    fn drop_prompt(view: &mut WordView) -> bool, else false;
    {
        view.drop_prompt()
    }

    fn select_prompt(view: &mut WordView) -> (), else ();
    {
        view.select_prompt()
    }

    fn line_ends(view: &WordView) -> Option<bool>, else None;
    {
        view.line_ends()
    }

    /// Until this is here, nothing in a control is changed: whether that's allowed isn't known.
    fn guard_controls(view: &mut WordView, story: StoryId, splices: &mut Vec<Splice>) -> bool, else true;
    {
        view.guard_controls(story, splices)
    }

    fn put_marks_back(view: &mut WordView, e: Edit) -> Edit, else e;
    {
        view.put_marks_back(e)
    }

    fn rekey_pasted(view: &WordView, blocks: &mut [Block]) -> (), else without_controls(blocks);
    {
        view.rekey_pasted(blocks)
    }

    fn rekey_version(view: &WordView, p: &Paragraph, now: &Paragraph) -> Paragraph, else p.clone();
    {
        view.rekey_version(p, now)
    }

    /// Whether some changes leave alone what a restriction doesn't let anyone change (`restrict`).
    fn restriction_allows(view: &WordView, story: StoryId, splices: &[Splice]) -> bool, else false;
    {
        view.restriction_allows(story, splices)
    }

    fn may_edit(view: &WordView, at: &Pos) -> bool, else false;
    {
        view.may_edit(at)
    }

    fn open_beside(view: &WordView) -> Option<Pos>, else None;
    {
        view.open_beside()
    }

    /// Restricts what can be done with the document, or stops that, as `draft` (a [`RestrictionDraft`]) says.
    fn restrict_as(view: &mut WordView, draft: &Value) -> bool, else false;
    {
        serde_json::from_value(draft.clone()).is_ok_and(|draft: RestrictionDraft| view.restrict(&draft))
    }

    /// Takes back what agents did ([`WordView::collab_undo`]).
    fn undo_agents(view: &mut WordView, clients: &str, from: u64, dry: bool) -> Undone, else Undone::default();
    {
        view.undo_agents(clients, from, dry)
    }

    fn read_password_check(view: &WordView) -> Option<String>, else None;
    {
        Some(view.password_check()?.to_string())
    }

    /// Fills, makes, changes or takes away a content control as `draft` (a [`ControlDraft`]) says.
    fn edit_control(view: &mut WordView, draft: &Value) -> bool, else false;
    {
        serde_json::from_value(draft.clone()).is_ok_and(|draft: ControlDraft| view.change_control(&draft))
    }

    /// The control the caret is in, or with `all` every one in the story being edited, as JSON.
    fn read_controls(view: &WordView, all: bool) -> Option<String>, else None;
    {
        if all {
            return serde_json::to_string(&view.controls_said()).ok();
        }
        serde_json::to_string(&view.control_info()?).ok()
    }

    /// Puts a picture in a picture control: the one with `key`, or the caret's.
    fn picture_control(view: &mut WordView, key: Option<&str>, bytes: Vec<u8>, kind: &str, size: (f64, f64)) -> bool, else false;
    {
        view.fill_picture(key, bytes, kind, size)
    }

    /// Makes, changes or deletes a style as `draft` (a [`StyleDraft`]) says: its id, or why not. The page loads this
    /// before it asks, and until it's here nothing is done.
    fn make_style(view: &mut WordView, draft: &Value) -> Result<String, &'static str>, else Err("loading");
    {
        let draft: StyleDraft = serde_json::from_value(draft.clone()).map_err(|_| "missing")?;
        match &draft.id {
            Some(id) if draft.delete => view.delete_style(id).map(|()| id.clone()),
            _ => view.save_style(&draft),
        }
    }

    /// What `draft` would make, as JSON.
    fn draft_style(view: &WordView, draft: &str) -> Option<String>, else None;
    {
        // By way of a value, as above, or there'd be code for both ways.
        let draft: Value = serde_json::from_str(draft).ok()?;
        let draft: StyleDraft = serde_json::from_value(draft).ok()?;
        serde_json::to_string(&view.style_info(&draft)?).ok()
    }

    /// How the selected paragraphs are besides indents and spacing (a [`ParaFormat`]), as JSON.
    fn read_paragraphs(view: &WordView) -> Option<String>, else None;
    {
        serde_json::to_string(&view.para_format()).ok()
    }

    /// Changes that. Says whether it could.
    fn change_paragraphs(view: &mut WordView, set: &Value) -> bool, else false;
    {
        let Ok(set) = serde_json::from_value::<ParaFormat>(set.clone()) else { return false };
        view.set_para_format(&set);
        true
    }

    /// The list the caret is in (a [`ListLook`](super::list_make::ListLook)), as JSON.
    fn read_list(view: &WordView) -> Option<String>, else None;
    {
        serde_json::to_string(&view.list_look()?).ok()
    }

    /// Changes it, or makes one, as `draft` (a [`ListDraft`]) says. Says whether it could.
    fn change_list(view: &mut WordView, draft: &Value) -> bool, else false;
    {
        let Ok(draft) = serde_json::from_value::<ListDraft>(draft.clone()) else { return false };
        view.save_list(&draft)
    }

    /// The document's list styles, as JSON.
    fn read_list_styles(view: &WordView) -> Option<String>, else None;
    {
        serde_json::to_string(&view.list_styles()).ok()
    }

    /// Starts the caret's list again from a number, or goes on from the one before. Says whether it could.
    fn renumber_list(view: &mut WordView, at: Option<u32>) -> bool, else false;
    {
        view.restart_list(at)
    }

    /// Adds a picture for bullets, and says its id.
    fn add_bullet(view: &mut WordView, bytes: Vec<u8>, kind: &str) -> Option<String>, else None;
    {
        view.add_bullet_picture(bytes, kind)
    }

    /// The pictures beside the text that show `media`, and putting `id` in their place (see `WordView::replace_media`).
    fn pictures_beside(view: &WordView, media: &str) -> Vec<(StoryId, DrawingId)>, else Vec::new();
    {
        view.pictures_beside(media)
    }

    /// What pictures in the text go by that show the part `media`, as one beside it does.
    fn copies_in_text(view: &WordView, media: &str) -> Vec<String>, else Vec::new();
    {
        view.copies_in_text(media)
    }

    fn swap_beside(
        view: &mut WordView, found: &[(StoryId, DrawingId)], old: &str, id: &str, reshape: Option<f64>
    ) -> Option<String>, else None;
    {
        view.swap_beside(found, old, id, reshape)
    }

    /// What the format painter copies, and painting it.
    fn read_look(view: &WordView) -> Option<String>, else None;
    {
        view.read_look()
    }

    fn give_look(view: &mut WordView, look: &str, elsewhere: bool) -> bool, else false;
    {
        view.give_look(look, elsewhere)
    }

    /// The table styles there are to pick, as JSON.
    fn read_table_styles(view: &WordView) -> Option<String>, else None;
    {
        serde_json::to_string(&view.table_styles()).ok()
    }

    /// Puts the caret's table in a style, or turns one of its parts' looks on or off.
    fn dress_table(view: &mut WordView, style: Option<&str>, flag: Option<(&str, bool)>) -> bool, else false;
    {
        style.is_none_or(|id| view.set_table_style(id)) && flag.is_none_or(|(name, on)| view.set_table_flag(name, on))
    }

    /// Accepts or rejects one tracked change of a story, or all there are. Says how many went.
    fn settle_changes(view: &mut WordView, only: Option<(StoryId, usize)>, accept: bool) -> usize, else 0;
    {
        view.review(only, accept)
    }

    /// Changes the caret's table, but for the changes the keyboard makes too.
    fn change_table(view: &mut WordView, op: TableOp) -> (), else ();
    {
        view.change_table(op)
    }

    /// Merges or splits cells, sets columns' widths or says which rows are the table's headers, as `draft` (a
    /// [`CellsDraft`]) says. Says whether it could.
    fn edit_cells(view: &mut WordView, host: &mut dyn Measurer, draft: &Value) -> bool, else false;
    {
        let Ok(draft) = serde_json::from_value::<CellsDraft>(draft.clone()) else { return false };
        view.change_cells(host, &draft)
    }

    /// The blank pages and large gaps, and what causes each ([`PageGap`](super::page_gaps::PageGap)), as JSON.
    fn read_gaps(view: &WordView) -> Option<String>, else None;
    {
        serde_json::to_string(&view.find_page_gaps()).ok()
    }

    /// Closes the one on a page. Says whether it could.
    fn close_page(view: &mut WordView, host: &mut dyn Measurer, page: usize) -> bool, else false;
    {
        view.close_gap(host, page)
    }

    /// Changes sections, their columns and headers, or the watermark, as `draft` (a [`LayoutDraft`]) says. Says whether
    /// it could.
    fn edit_layout(view: &mut WordView, draft: &Value) -> bool, else false;
    {
        let Ok(draft) = serde_json::from_value::<LayoutDraft>(draft.clone()) else { return false };
        view.save_layout(&draft)
    }

    /// The document's watermark (a [`WatermarkDraft`](super::WatermarkDraft)), as JSON.
    fn read_watermark(view: &WordView) -> Option<String>, else None;
    {
        serde_json::to_string(&view.watermark()?).ok()
    }

    /// Adds a picture for a watermark, and says what it goes by.
    fn add_mark(view: &mut WordView, bytes: Vec<u8>, kind: &str) -> Option<String>, else None;
    {
        view.add_watermark_picture(bytes, kind)
    }

    /// Changes the selected drawing, or puts a new one in, as `draft` (a [`ShapeDraft`]) says. Says whether it could.
    fn edit_shape(view: &mut WordView, host: &mut dyn Measurer, draft: &Value) -> bool, else false;
    {
        let Ok(draft) = serde_json::from_value::<ShapeDraft>(draft.clone()) else { return false };
        view.save_shape(host, &draft)
    }

    /// The selected drawing's wrapping and look, as JSON.
    fn read_shape(view: &WordView) -> Option<String>, else None;
    {
        view.shape_info()
    }

    /// Every preset shape's outline in a box, as JSON.
    fn outlines(w: f64, h: f64) -> Option<String>, else None;
    {
        serde_json::to_string(&office_engine::geometry::outlines(w, h)).ok()
    }

    /// Captions, cross-references, bookmarks and tables of figures, as `draft` (a [`RefDraft`]) says. Says whether it could.
    fn edit_references(view: &mut WordView, host: &mut dyn Measurer, draft: &Value) -> bool, else false;
    {
        let Ok(draft) = serde_json::from_value::<RefDraft>(draft.clone()) else { return false };
        view.change_references(host, &draft)
    }

    /// What there is to refer to, and what the caret is in, as JSON.
    fn read_references(view: &WordView) -> Option<String>, else None;
    {
        view.references()
    }

    /// Brings every field up to date.
    fn renew_fields(view: &mut WordView, host: &mut dyn Measurer) -> FieldsUpdated, else FieldsUpdated::default();
    {
        view.update_fields(host)
    }

    /// Updates the table of contents in a block of the body, or only its page numbers.
    fn renew_table(view: &mut WordView, host: &mut dyn Measurer, block: usize, pages: bool) -> FieldsUpdated, else FieldsUpdated::default();
    {
        view.update_table(host, block, pages)
    }

    /// Puts a table of contents in at the caret, or takes the one in a block out. Says whether it could.
    fn edit_table(view: &mut WordView, host: &mut dyn Measurer, out: Option<usize>) -> bool, else false;
    {
        match out {
            Some(block) => view.remove_table(host, block),
            None => view.insert_table_of_contents(host),
        }
    }

    /// Takes the math font. The app sends it once this code is here.
    fn math_font(bytes: Vec<u8>) -> bool, else false;
    {
        office_math::set_font(bytes)
    }
}

/// For the app, which has the font's bytes.
pub fn set_math_font(bytes: Vec<u8>) -> bool {
    math_font(bytes)
}

impl WordView {
    /// How the text at the selection, or the selected drawing or picture, looks (JSON), for
    /// [`WordView::paint_format`]. `None` for a drawing without a look to copy, such as a chart.
    pub fn copy_format(&self) -> Option<String> {
        read_look(self)
    }

    /// Makes the selected text, or the word at the caret, look as copied, as one change. A whole
    /// paragraph, and the one the caret is in, takes the copied paragraph's formatting too, if it was
    /// copied. `elsewhere`: from another document, whose lists aren't here and styles may not be.
    pub fn paint_format(&mut self, look: &str, elsewhere: bool) -> bool {
        give_look(self, look, elsewhere)
    }
}

/// The commands on styles, for the app, which loads this file before it sends one.
pub fn save_style(view: &mut WordView, draft: &Value) -> Result<String, &'static str> {
    make_style(view, draft)
}

pub fn style_info(view: &WordView, draft: &str) -> Option<String> {
    draft_style(view, draft)
}

/// The same for tab stops, borders, shading and what keeps paragraphs together.
pub fn para_format(view: &WordView) -> Option<String> {
    read_paragraphs(view)
}

pub fn set_para_format(view: &mut WordView, set: &Value) -> bool {
    change_paragraphs(view, set)
}

/// The same for the levels of the list the caret is in.
pub fn list_look(view: &WordView) -> Option<String> {
    read_list(view)
}

pub fn save_list(view: &mut WordView, draft: &Value) -> bool {
    change_list(view, draft)
}

pub fn list_styles(view: &WordView) -> Option<String> {
    read_list_styles(view)
}

pub fn restart_list(view: &mut WordView, at: Option<u32>) -> bool {
    renumber_list(view, at)
}

pub fn add_bullet_picture(view: &mut WordView, bytes: Vec<u8>, kind: &str) -> Option<String> {
    add_bullet(view, bytes, kind)
}

/// The same for content controls.
pub fn change_control(view: &mut WordView, draft: &Value) -> bool {
    edit_control(view, draft)
}

pub fn controls(view: &WordView, all: bool) -> Option<String> {
    read_controls(view, all)
}

pub fn fill_picture(view: &mut WordView, key: Option<&str>, bytes: Vec<u8>, kind: &str, size: (f64, f64)) -> bool {
    picture_control(view, key, bytes, kind, size)
}

/// The same for what the document restricts.
pub fn restrict(view: &mut WordView, draft: &Value) -> bool {
    restrict_as(view, draft)
}

pub fn password_check(view: &WordView) -> Option<String> {
    read_password_check(view)
}

/// The same for table styles.
pub fn table_styles(view: &WordView) -> Option<String> {
    read_table_styles(view)
}

pub fn set_table_look(view: &mut WordView, style: Option<&str>, flag: Option<(&str, bool)>) -> bool {
    dress_table(view, style, flag)
}

pub fn change_cells(view: &mut WordView, host: &mut dyn Measurer, draft: &Value) -> bool {
    edit_cells(view, host, draft)
}

/// The same for blank pages and large gaps, which the layout has to be up to date for.
pub fn page_gaps(view: &WordView) -> Option<String> {
    read_gaps(view)
}

pub fn close_gap(view: &mut WordView, host: &mut dyn Measurer, page: usize) -> bool {
    close_page(view, host, page)
}

/// The same for sections, columns, headers and watermarks.
pub fn change_layout(view: &mut WordView, draft: &Value) -> bool {
    edit_layout(view, draft)
}

pub fn watermark(view: &WordView) -> Option<String> {
    read_watermark(view)
}

pub fn add_watermark_picture(view: &mut WordView, bytes: Vec<u8>, kind: &str) -> Option<String> {
    add_mark(view, bytes, kind)
}

/// The same for captions, cross-references, bookmarks and fields.
pub fn change_shape(view: &mut WordView, host: &mut dyn Measurer, draft: &Value) -> bool {
    edit_shape(view, host, draft)
}

pub fn shape_info(view: &WordView) -> Option<String> {
    read_shape(view)
}

pub fn shape_outlines(w: f64, h: f64) -> Option<String> {
    outlines(w, h)
}

pub fn change_references(view: &mut WordView, host: &mut dyn Measurer, draft: &Value) -> bool {
    edit_references(view, host, draft)
}

pub fn references(view: &WordView) -> Option<String> {
    read_references(view)
}

pub fn update_fields(view: &mut WordView, host: &mut dyn Measurer) -> FieldsUpdated {
    renew_fields(view, host)
}

pub fn update_contents(view: &mut WordView, host: &mut dyn Measurer, block: usize, pages_only: bool) -> FieldsUpdated {
    renew_table(view, host, block, pages_only)
}

/// Puts a table of contents in at the caret, or takes out the one in block `out`.
pub fn change_contents(view: &mut WordView, host: &mut dyn Measurer, out: Option<usize>) -> bool {
    edit_table(view, host, out)
}

/// A quiet box where something is that isn't drawn, or not yet.
pub(super) fn placeholder(w: f64, h: f64) -> Vec<Item> {
    if w <= 4.0 || h <= 4.0 {
        return Vec::new();
    }
    vec![Item::Path {
        x: 0.0,
        y: 0.0,
        d: format!("M0 0H{0}V{1}H0Z", r(w), r(h)),
        fill: Some("rgba(127,127,127,0.06)".into()),
        stroke: Some("rgba(127,127,127,0.35)".into()),
        sw: 1.0,
        dash: "dash",
        ink: false,
    }]
}

/// Whether `doc` shows anything drawn from here, so the app can load it before the first layout.
/// It may say yes to a document that turns out not to.
pub fn needed(doc: &Document) -> bool {
    if crate::restriction::restriction(doc).is_some() {
        return true;
    }
    let body = match &doc.body {
        Body::Flow { blocks } => {
            any(blocks)
                || super::controls::fillable(blocks)
                || blocks.iter().any(|b| matches!(b, Block::Paragraph(p) if framed(p.origin.get(), "pPr")))
        }
        _ => false,
    } || framed(doc.origin.get(), "body");
    body || crate::word(doc)
        .is_some_and(|w| w.headers.iter().map(|s| &s.blocks).chain(w.notes.iter().map(|n| &n.blocks)).any(|b| any(b) || fillable(b)))
}

/// Whether the section that `inside` of an element ends has pictures around its pages.
fn framed(el: Option<&Element>, inside: &str) -> bool {
    let borders = el.and_then(|e| e.path(ns::W, &[inside, "sectPr", "pgBorders"]));
    borders.is_some_and(|b| b.elements().any(|side| super::extras::art(side).is_some() || super::extras::own_art(side) != [None; 3]))
}

fn any(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::Paragraph(p) => p.content.iter().any(|i| match i {
            Inline::Raw { xml } => draws(xml),
            Inline::Image(img) => img.origin.get().and_then(|o| o.descendant(ns::PIC, "spPr")).is_some_and(super::drawings::framed),
            _ => false,
        }),
        Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).any(|c| any(&c.blocks)),
        Block::Raw { preview, .. } => any(preview),
    })
}

fn draws(el: &Element) -> bool {
    let this = match el.local.as_str() {
        "graphicData" => diagram::is_diagram(el),
        "wsp" | "wgp" | "wpc" | "chart" | "pict" | "object" | "oMath" | "oMathPara" => true,
        // Use the exact same predicate as `drawings::framed` so on-demand preloading never
        // disagrees with painting (any `effectLst` child such as `a:blur`, fancy lines, or clips).
        "spPr" => super::drawings::framed(el),
        _ => false,
    };
    this || el.elements().any(draws)
}

#[cfg(test)]
pub use office_engine::on_demand::set_here;

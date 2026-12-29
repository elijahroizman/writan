//! Editing the text inside a text box or shape.
//!
//! A box's text is markup inside the paragraph its anchor is in. While it's edited, its blocks are read
//! into a story of their own ([`StoryId::Box`]) that every command works on as on any other. Each change
//! is written back into the markup at once and recorded as a change to that paragraph, so undo, sharing,
//! recovery and Track Changes see nothing new.

use std::sync::Arc;

use office_core::formats::docx::{read_blocks_in, write_blocks};
use office_core::model::{Block, Inline, Paragraph};
use office_core::xml::{ns, Element, Node};
use office_engine::edit::{self, Splice};
use office_engine::flow::{BlockBox, FlowLayout, ParaBox};
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use office_engine::pos::{self, Path, Pos, Selection};

use super::drawing_edit::{at_mut, each_relation, member_name, places_in, relation_id, sum, DrawingId, Place};
use super::drawings::{self, Shapes};
use super::{hit_flow, DrawingBox, DrawingKind, Overlay, StoryId, WordView};

/// A text box: the story its drawing is in, which drawing that is, and which text of a group's.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxPlace {
    pub story: StoryId,
    pub id: DrawingId,
    pub text: usize,
}

/// The box whose text is being edited.
pub struct OpenBox {
    /// Which of [`WordView::box_places`] it is.
    pub n: u32,
    pub place: BoxPlace,
    /// Its text, as the markup has it.
    pub blocks: Vec<Block>,
    /// The id of the paragraph its anchor is in, and of its drawing there.
    para: Option<String>,
    name: Option<String>,
    /// Which shape of a group it's in.
    member: Option<String>,
    content: Element,
    /// Its text changed: a shape that fits its text is to be made to.
    fit: bool,
}

/// Where things in one place go on the page: turned, and moved.
#[derive(Copy, Clone, Debug)]
pub struct Turn {
    cos: f64,
    sin: f64,
    x: f64,
    y: f64,
}

impl Turn {
    pub const NONE: Turn = Turn { cos: 1.0, sin: 0.0, x: 0.0, y: 0.0 };

    pub fn moved(self, dx: f64, dy: f64) -> Turn {
        Turn { x: self.x + dx, y: self.y + dy, ..self }
    }

    /// Turned by some degrees, with everything there so far, around a point.
    pub fn turned(self, degrees: f64, (cx, cy): (f64, f64)) -> Turn {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let at = |x: f64, y: f64| (cx + (x - cx) * cos - (y - cy) * sin, cy + (x - cx) * sin + (y - cy) * cos);
        let (x, y) = at(self.x, self.y);
        Turn { cos: self.cos * cos - self.sin * sin, sin: self.sin * cos + self.cos * sin, x, y }
    }

    fn apply(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (self.x + x * self.cos - y * self.sin, self.y + x * self.sin + y * self.cos)
    }

    fn back(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let (x, y) = (x - self.x, y - self.y);
        (x * self.cos + y * self.sin, y * self.cos - x * self.sin)
    }

    fn degrees(&self) -> f64 {
        self.sin.atan2(self.cos).to_degrees()
    }
}

/// Where a box's text is drawn.
#[derive(Clone)]
pub struct TextArea {
    /// Its markup: a group has several, and older markup is read into newer for drawing.
    pub content: Element,
    pub flow: Arc<FlowLayout>,
    /// From the text's own place to the page.
    pub turn: Turn,
    /// The stretch of it that shows, and the width and height it has.
    pub rows: (f64, f64),
    pub size: (f64, f64),
    /// How much taller than its shape the text is, or shorter, for one that fits its text.
    pub over: Option<f64>,
}

impl TextArea {
    /// The text itself: it's wrapped for drawing.
    fn text(&self) -> &FlowLayout {
        match self.flow.blocks.first() {
            Some(BlockBox::Preview { flow, .. }) => flow,
            _ => &self.flow,
        }
    }

    fn has(&self, at: (f64, f64)) -> bool {
        let (x, y) = self.turn.back(at);
        // (Up to the edge of the shape, near enough.)
        (-4.0..=self.size.0 + 4.0).contains(&x) && (-2.0..=self.size.1 + 2.0).contains(&(y - self.rows.0))
    }

    /// Where the text would start on the page if it weren't turned: it's turned around its middle.
    fn origin(&self) -> (f64, f64) {
        let (cx, cy) = (self.size.0 / 2.0, self.rows.0 + self.size.1 / 2.0);
        let (x, y) = self.turn.apply((cx, cy));
        (x - cx, y - cy)
    }
}

/// Where the texts of a drawing's boxes are in its markup, in order.
fn texts(el: &Element, at: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    if el.is(ns::W, "txbxContent") {
        return out.push(at.clone());
    }
    for (k, n) in el.children.iter().enumerate() {
        if let Node::Element(e) = n {
            at.push(k);
            texts(e, at, out);
            at.pop();
        }
    }
}

/// Where in an inline's markup the text of one of its boxes is: in the version for older Words too.
fn text_places(xml: &Element, nth: usize, text: usize) -> Vec<Vec<usize>> {
    let Some(Place { at, twin }) = places_in(xml).into_iter().nth(nth) else { return Vec::new() };
    let mut out = Vec::new();
    let mut count = None;
    for at in [Some(at), twin].into_iter().flatten() {
        let Some(drawing) = at_ref(xml, &at) else { continue };
        let mut found = Vec::new();
        texts(drawing, &mut Vec::new(), &mut found);
        if *count.get_or_insert(found.len()) == found.len() && text < found.len() {
            out.push([at, found.swap_remove(text)].concat());
        }
    }
    out
}

/// The texts of the boxes in an inline's markup, in the version Word goes by: which of its drawings each is in,
/// and which of that one's texts it is.
pub(super) fn boxes_in(xml: &Element) -> Vec<(usize, usize, &Element)> {
    let mut out = Vec::new();
    for (nth, place) in places_in(xml).into_iter().enumerate() {
        let Some(drawing) = at_ref(xml, &place.at) else { continue };
        let mut found = Vec::new();
        texts(drawing, &mut Vec::new(), &mut found);
        out.extend(found.into_iter().enumerate().filter_map(|(text, at)| Some((nth, text, at_ref(drawing, &at)?))));
    }
    out
}

/// The text of all the paragraphs in some blocks, one to a line, and where each starts in it.
fn all_text(blocks: &[Block]) -> (String, Vec<(Path, usize)>) {
    let mut out = (String::new(), Vec::new());
    let Some((from, to)) = pos::story_start(blocks).zip(pos::story_end(blocks)) else { return out };
    for path in pos::paras_between(blocks, &from.path, &to.path) {
        let text = pos::para(blocks, &path).map(|p| office_engine::text::flat(p).text).unwrap_or_default();
        out.0 += if out.1.is_empty() { "" } else { "\n" };
        out.1.push((path, out.0.len()));
        out.0 += &text;
    }
    out
}

fn at_ref<'a>(mut el: &'a Element, at: &[usize]) -> Option<&'a Element> {
    for &k in at {
        let Some(Node::Element(e)) = el.children.get(k) else { return None };
        el = e;
    }
    Some(el)
}

impl WordView {
    /// The story being edited, or for a box, the one its drawing is in.
    pub(crate) fn host_story(&self) -> StoryId {
        match (self.story, &self.open) {
            (StoryId::Box(_), Some(open)) => open.place.story,
            (StoryId::Box(_), None) => StoryId::Body,
            (story, _) => story,
        }
    }

    /// The text of a box is being edited.
    pub fn editing_box(&self) -> bool {
        matches!(self.story, StoryId::Box(_))
    }

    fn box_markup(&self, place: &BoxPlace) -> Option<&Element> {
        let Inline::Raw { xml } = pos::para(self.blocks(place.story), &place.id.path)?.content.get(place.id.inline)? else { return None };
        at_ref(xml, text_places(xml, place.id.nth, place.text).first()?)
    }

    /// Where in a group the shape a box's text is in is, from the drawing's content.
    pub(super) fn box_inside(&self, place: &BoxPlace) -> Option<Vec<usize>> {
        let Inline::Raw { xml } = pos::para(self.blocks(place.story), &place.id.path)?.content.get(place.id.inline)? else { return None };
        let text = text_places(xml, place.id.nth, place.text).into_iter().next()?;
        let drawing = places_in(xml).into_iter().nth(place.id.nth)?.at;
        // (Its graphic, that's data, and what's in it.)
        let from = drawing.len() + 3;
        let shape = (from..=text.len()).rev().find(|n| at_ref(xml, &text[..*n]).is_some_and(|e| e.local == "wsp"))?;
        Some(text[from..shape].to_vec())
    }

    /// The name of the shape in a group that a box's text is in, if it has one.
    fn member_with(&self, place: &BoxPlace) -> Option<String> {
        let inside = self.box_inside(place).filter(|i| !i.is_empty())?;
        let Inline::Raw { xml } = pos::para(self.blocks(place.story), &place.id.path)?.content.get(place.id.inline)? else { return None };
        let drawing = at_ref(xml, &places_in(xml).get(place.id.nth)?.at)?;
        let content = drawing.path(ns::A, &["graphic", "graphicData"])?.elements().next()?;
        member_name(at_ref(content, &inside)?)
    }

    /// Where the text is that `member` of the group at `place` has now.
    fn place_with(&self, place: &BoxPlace, member: &Option<String>) -> Option<BoxPlace> {
        if self.member_with(place) == *member {
            return Some(place.clone());
        }
        let texts = (0..).map(|text| BoxPlace { text, ..place.clone() }).take_while(|p| self.box_markup(p).is_some());
        texts.into_iter().find(|p| self.member_with(p) == *member)
    }

    /// What the file calls the drawing a box is in.
    fn drawing_id_of(&self, place: &BoxPlace) -> Option<String> {
        let Inline::Raw { xml } = pos::para(self.blocks(place.story), &place.id.path)?.content.get(place.id.inline)? else { return None };
        let el = at_ref(xml, &places_in(xml).get(place.id.nth)?.at)?;
        let id = if el.in_ns(ns::WP) { el.child(ns::WP, "docPr")?.attr("id") } else { el.attr("id") };
        id.map(str::to_string)
    }

    /// Reads a box's text for editing. `false` when there's none at that place.
    fn read_box(&mut self, n: u32) -> bool {
        self.open = None;
        let Some(mut place) = self.box_places.get(n as usize).cloned() else { return false };
        let member = self.box_members[n as usize].clone();
        if member.is_some() {
            let Some(now) = self.place_with(&place, &member) else { return false };
            self.box_places[n as usize] = now.clone();
            place = now;
        }
        let Some(content) = self.box_markup(&place).cloned() else { return false };
        let Some(part) = drawings::story_part(&self.doc, place.story) else { return false };
        let Ok(mut blocks) = read_blocks_in(&mut self.doc, &part, &content) else { return false };
        if pos::story_start(&blocks).is_none() {
            blocks.push(Block::Paragraph(Paragraph::default()));
        }
        let para = pos::para(self.blocks(place.story), &place.id.path).and_then(super::history::para_id).map(str::to_string);
        let name = self.drawing_id_of(&place);
        self.open = Some(OpenBox { n, place, blocks, para, name, member, content, fit: false });
        true
    }

    /// Reads a box's text, and says which story that is now.
    pub(super) fn box_story(&mut self, place: &BoxPlace) -> Option<StoryId> {
        let member = self.member_with(place);
        let known = self.box_places.iter().zip(&self.box_members).position(|(p, m)| p == place && *m == member);
        let n = known.unwrap_or_else(|| {
            self.box_places.push(place.clone());
            self.box_members.push(member);
            self.box_places.len() - 1
        }) as u32;
        self.read_box(n).then_some(StoryId::Box(n))
    }

    /// Starts editing a box's text, with the caret at its end.
    fn open_box(&mut self, place: BoxPlace) -> bool {
        let Some(story) = self.box_story(&place) else { return false };
        self.story = story;
        let end = pos::story_end(self.blocks(self.story)).unwrap_or(Pos::start());
        self.set_selection(Selection::caret(end));
        true
    }

    /// Starts editing the text of the selected drawing, if it has any.
    pub(super) fn open_selected(&mut self) -> bool {
        if !self.picked_in.is_empty() {
            return self.open_picked();
        }
        let Some(id) = self.selected_drawing() else { return false };
        self.open_box(BoxPlace { story: self.story, id, text: 0 })
    }

    /// The same for the shape that's picked, in a group or on its own.
    pub(super) fn open_picked(&mut self) -> bool {
        let Some(id) = self.selected_drawing() else { return false };
        let story = self.story;
        let place = |text| BoxPlace { story, id: id.clone(), text };
        let found = (0..).map_while(|n| self.box_inside(&place(n)).map(|at| (n, at))).find(|(_, at)| *at == self.picked_in);
        found.is_some_and(|(n, _)| self.open_box(place(n)))
    }

    /// Goes back to the story a box is in, with its drawing selected or the caret at its anchor.
    pub fn leave_box(&mut self, pick: bool) {
        let Some(open) = self.open.take() else { return };
        self.story = open.place.story;
        let inside = self.box_inside(&open.place).unwrap_or_default();
        self.pick(open.place.id);
        self.picked_in = inside;
        if !pick {
            let at = self.sel.ordered().0;
            self.set_selection(Selection::caret(at));
        }
    }

    /// After undo, or someone else's change: the story in `mark` as it is now. A box that's gone is left for
    /// the story it was in.
    pub(super) fn settle_box(&mut self) {
        let StoryId::Box(n) = self.story else {
            self.open = None;
            return;
        };
        let story = self.box_places.get(n as usize).map_or(StoryId::Body, |p| p.story);
        if !self.read_box(n) {
            self.story = story;
            self.sel = Selection::caret(pos::story_start(self.blocks(story)).unwrap_or(Pos::start()));
        }
    }

    /// Follows a box to where someone else's change moved it, and reads its text again if that changed.
    pub(super) fn follow_box(&mut self) {
        let Some(open) = &self.open else { return };
        if !self.editing_box() {
            self.open = None;
            return;
        }
        let mut place = open.place.clone();
        let here = |v: &Self, p: &Path| pos::para(v.blocks(place.story), p).and_then(super::history::para_id).map(str::to_string);
        if open.para.is_some() && here(self, &place.id.path) != open.para {
            if let Some(path) = open.para.as_deref().and_then(|id| self.para_path_in(place.story, id)) {
                place.id.path = path;
            }
        }
        // And where in the paragraph: what's typed before it moves it along.
        let same = |v: &Self, p: &BoxPlace| match &open.name {
            Some(_) => v.drawing_id_of(p) == open.name,
            None => v.box_markup(p).is_some_and(|c| c.same_content(&open.content)),
        };
        if !same(self, &place) {
            let count = pos::para(self.blocks(place.story), &place.id.path).map_or(0, |p| p.content.len());
            let there = (0..count).map(|inline| BoxPlace { id: DrawingId { inline, ..place.id.clone() }, ..place.clone() });
            place = there.into_iter().find(|p| same(self, p)).unwrap_or(place);
        }
        // And which shape of a group: one before it can be gone. When its own is, there's nothing to go on typing in.
        let member = open.member.clone();
        if member.is_some() {
            let Some(now) = self.place_with(&place, &member) else {
                self.leave_box(false);
                return self.picked_in.clear();
            };
            place = now;
        }
        let Some(open) = &self.open else { return };
        if place == open.place && self.box_markup(&place) == Some(&open.content) {
            return;
        }
        let mut sel = self.sel.clone();
        let story = place.story;
        let was = std::mem::take(&mut self.open).map_or(Vec::new(), |o| o.blocks);
        if self.open_box(place) {
            // The caret goes along with what someone else typed before it, or took out.
            let (was, now) = (all_text(&was), all_text(self.blocks(self.story)));
            let (a, b) = (was.0.as_bytes(), now.0.as_bytes());
            let same = a.iter().zip(b).take_while(|(a, b)| a == b).count();
            let after = a.iter().rev().zip(b.iter().rev()).take(a.len().min(b.len()) - same).take_while(|(a, b)| a == b).count();
            for pos in [&mut sel.anchor, &mut sel.focus] {
                let Some(k) = was.1.iter().position(|(p, _)| *p == pos.path) else { continue };
                let mut at = was.1[k].1 + pos.offset as usize;
                if at > same || at >= a.len() - after && b.len() > a.len() && at > 0 {
                    at = (at + b.len()).saturating_sub(a.len());
                }
                if let Some((path, from)) = now.1.iter().rev().find(|(_, from)| *from <= at) {
                    *pos = Pos::new(path.clone(), (at - from) as u32);
                }
            }
            self.sel = self.clamp(sel);
        } else {
            self.open = None;
            self.story = story;
            self.sel = Selection::caret(pos::story_start(self.blocks(story)).unwrap_or(Pos::start()));
        }
    }

    /// Records a change made to the open box's blocks: what it makes of the paragraph its anchor is in.
    pub(super) fn record_in_box(&mut self, selection: Option<Selection>, kind: Option<&'static str>) {
        let before = (self.story, self.sel.clone());
        if let Some(sel) = selection {
            self.sel = sel;
        }
        let Some(open) = &self.open else { return };
        let (n, place) = (open.n, open.place.clone());
        let Some(splice) = self.written_box() else { return };
        let story = self.story;
        self.checked = true;
        self.record_as(place.story, vec![splice], before, kind);
        self.checked = false;
        // Read again, for the markup new text and pictures have now.
        self.story = story;
        if self.read_box(n) {
            self.sel = self.clamp(self.sel.clone());
            if let Some(open) = &mut self.open {
                open.fit = true;
            }
        }
    }

    /// Writes the open box's blocks into its markup.
    fn written_box(&mut self) -> Option<Splice> {
        let open = self.open.as_ref()?;
        let place = open.place.clone();
        let part = drawings::story_part(&self.doc, place.story)?;
        let mut pkg = self.doc.package.clone()?;
        let was = pkg.rels_shared(&part).ok()?;
        let mut written = write_blocks(&self.doc, &mut pkg, &part, &open.blocks).ok()?;
        let rels = pkg.rels_shared(&part).ok()?;
        // A link or a picture put in. They're named after what they are, so that two people adding some at
        // once don't give different ones the same name.
        for r in rels.0.iter().filter(|_| was != rels).filter(|r| was.get(&r.id).is_none()) {
            let mut named = r.clone();
            if let Some(from) = pkg.target(&part, r) {
                let (bytes, kind) = (pkg.part_arc(&from).ok()?, pkg.content_type(&from).unwrap_or_default().to_string());
                let to = format!("word/media/image{:x}.{}", sum(&bytes), office_core::opc::names::extension(&from));
                named.target = office_core::opc::names::relative(&part, &to);
                self.put_part(&to, &bytes, &kind);
            }
            named.id = relation_id(&named);
            written.iter_mut().for_each(|e| {
                each_relation(e, &mut |id| {
                    if *id == r.id {
                        id.clone_from(&named.id)
                    }
                })
            });
            self.share_relation(&part, &named);
            self.relate(&part, named);
        }
        let root = self.blocks_mut(place.story);
        edit::change_para(root, &place.id.path, |p| {
            let Some(Inline::Raw { xml }) = p.content.get_mut(place.id.inline) else { return };
            for at in text_places(xml, place.id.nth, place.text) {
                if let Some(content) = at_mut(xml, &at) {
                    content.children = written.iter().cloned().map(Node::Element).collect();
                }
            }
        })
    }

    /// Where the texts of a drawing's boxes are on a page. The drawing's own box on it, too.
    fn text_areas(&mut self, host: &mut dyn Measurer, story: StoryId, id: &DrawingId) -> Option<(usize, Vec<TextArea>, DrawingBox)> {
        self.layout(host);
        let (inside, sel, picked) = (self.story, self.sel.clone(), self.picked.clone());
        let picked_in = std::mem::take(&mut self.picked_in);
        // (Found as if it were selected.)
        self.story = story;
        let shown = pos::para(self.blocks(story), &id.path).and_then(|p| office_engine::text::flat(p).spans.get(id.inline).copied());
        let shown = shown.and_then(|(from, to)| {
            self.sel = Selection { anchor: Pos::new(id.path.clone(), from), focus: Pos::new(id.path.clone(), to) };
            self.picked = Some(id.clone());
            self.selected_drawing_box(host)
        });
        (self.story, self.sel, self.picked, self.picked_in) = (inside, sel, picked, picked_in);
        let shown = shown?;
        let DrawingBox(page, x, y, ..) = shown;
        let part = drawings::story_part(&self.doc, story)?;
        let fields = self.shown_on(page, if let StoryId::Story(i) = story { Some(i) } else { None });
        let fields = fields.fields();
        let WordView { doc, extras, cache, specs, boxes, drawn, measure, styles, .. } = self;
        let blocks = drawings::story_blocks(doc, story);
        let Inline::Raw { xml } = pos::para(blocks, &id.path)?.content.get(id.inline)? else { return None };
        let mut shapes = Shapes::new(doc, extras, cache, specs, boxes, drawn, page, fields);
        let mut areas = shapes.areas(&mut Ctx { host, measure, styles }, &part, blocks, xml, id.nth);
        areas.iter_mut().for_each(|a| a.turn = a.turn.moved(x, y));
        Some((page, areas, shown))
    }

    /// Which text of a drawing an area shows.
    fn text_of(&self, story: StoryId, id: &DrawingId, area: &TextArea) -> Option<usize> {
        let Inline::Raw { xml } = pos::para(self.blocks(story), &id.path)?.content.get(id.inline)? else { return None };
        (0..)
            .map_while(|k| Some((k, at_ref(xml, text_places(xml, id.nth, k).first()?)?)))
            .find(|(_, c)| c.same_content(&area.content))
            .map(|(k, _)| k)
    }

    /// The box with text at a point, when that point is in a drawing's text rather than at its edge.
    pub(super) fn text_at(&mut self, host: &mut dyn Measurer, page: usize, at: (f64, f64), id: &DrawingId) -> Option<BoxPlace> {
        let story = self.host_story();
        let (on, areas, _) = self.text_areas(host, story, id)?;
        let area = areas.iter().rev().find(|a| on == page && a.has(at))?;
        Some(BoxPlace { story, id: id.clone(), text: self.text_of(story, id, area)? })
    }

    /// Starts editing the text of a box at a point of a page.
    pub(super) fn enter_box(&mut self, place: BoxPlace) -> bool {
        if self.editing_box() {
            self.leave_box(true);
        }
        self.open_box(place)
    }

    /// The open box on its page.
    pub(super) fn open_area(&mut self, host: &mut dyn Measurer) -> Option<(usize, TextArea, DrawingBox)> {
        self.layout(host);
        let place = self.open.as_ref()?.place.clone();
        let (page, areas, frame) = self.text_areas(host, place.story, &place.id)?;
        let area = areas.into_iter().find(|a| self.text_of(place.story, &place.id, a) == Some(place.text))?;
        Some((page, area, frame))
    }

    /// Whether a point is in the open box's text.
    pub(super) fn in_box(&mut self, host: &mut dyn Measurer, page: usize, at: (f64, f64)) -> bool {
        self.open_area(host).is_some_and(|(on, area, _)| on == page && area.has(at))
    }

    /// The position in the open box's text nearest a point of a page.
    pub(super) fn hit_box(&mut self, host: &mut dyn Measurer, at: (f64, f64)) -> Option<Pos> {
        let (_, area, _) = self.open_area(host)?;
        let (x, y) = area.turn.back(at);
        let flow = area.text();
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        hit_flow(&mut ctx, flow, x, y.clamp(area.rows.0, area.rows.1.min(flow.height).max(area.rows.0)))
    }

    /// The caret and selection in the open box. Where its text is turned they're as if it weren't, with how
    /// far to turn them around its middle.
    pub(super) fn box_overlay(&mut self, host: &mut dyn Measurer) -> Overlay {
        self.fit_box(host);
        let mut out = Overlay::default();
        let Some((page, area, frame)) = self.open_area(host) else { return out };
        let (ox, oy) = area.origin();
        let WordView { measure, styles, sel, open, .. } = self;
        let Some(open) = open else { return out };
        let mut ctx = Ctx { host, measure, styles };
        super::flow_overlay(&mut ctx, &open.blocks, area.text(), sel, page, (ox, oy), &mut out);
        let DrawingBox(_, x, y, w, h, rot, kind) = frame;
        out.editing = Some(DrawingBox(page, x, y, w, h, rot, DrawingKind { floating: false, ..kind }));
        let rot = area.turn.degrees();
        if rot.abs() > 0.01 {
            let at = (ox, oy + area.rows.0, area.size.0, area.size.1);
            out.turned = Some((at.0, at.1, at.2, at.3, rot));
        }
        out
    }

    /// Makes a shape that fits its text do so after the text changed, as part of that change.
    fn fit_box(&mut self, host: &mut dyn Measurer) {
        if !self.open.as_mut().is_some_and(|o| std::mem::take(&mut o.fit)) {
            return;
        }
        let Some((_, area, _)) = self.open_area(host) else { return };
        let Some(over) = area.over.filter(|o| o.abs() > 1.0) else { return };
        let Some(open) = &self.open else { return };
        let (n, place) = (open.n, open.place.clone());
        let Some(splice) = self.taller_drawing(place.story, &place.id, over) else { return };
        self.record_more(place.story, vec![splice]);
        self.read_box(n);
        self.layout(host);
    }

    /// A paragraph's laid-out box in the open box's text.
    pub(super) fn find_in_box(&mut self, host: &mut dyn Measurer, path: &Path) -> Option<(ParaBox, f64, f64)> {
        let (page, area, _) = self.open_area(host)?;
        let (x, y) = area.origin();
        self.last_area = Some((page, x, y));
        area.text().find(path).map(|(p, x, y)| (p.clone(), x, y))
    }

    /// Whether the open box's text is turned on the page.
    pub(super) fn in_turned_box(&mut self, host: &mut dyn Measurer) -> bool {
        self.editing_box() && self.open_area(host).is_some_and(|(_, area, _)| area.turn.degrees().abs() > 0.01)
    }

    /// Which way the text at `path` in it is turned in its table cell.
    pub(super) fn turn_in_box(&mut self, host: &mut dyn Measurer, path: &Path) -> i8 {
        self.open_area(host).map_or(0, |(_, area, _)| area.text().turn_of(path))
    }

    pub(super) fn box_blocks(&self) -> &[Block] {
        self.open.as_ref().map_or(&[], |o| &o.blocks)
    }
}

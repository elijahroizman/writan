//! The date, the footer and the slide number. Each is a placeholder on the slide itself, which takes
//! its place and look from the slide's layout, and a slide without one doesn't show it: that's how
//! PowerPoint has them, one slide at a time or on all.
//!
//! A layout without a place for one gets it here ([`SStep::Place`]), as the layout of a new deck has none.
//! That shows nothing by itself, so while a deck is shared, undoing the footers leaves it for whoever
//! uses it since.

use std::sync::Arc;

use office_core::drawing::Xfrm;
use office_core::model::{Frame, FrameContent, Inline, Origin, Placeholder as Ph, Run, Slide, TextBody};
use office_core::opc::content_types::types;
use office_core::units::{parse_bool, Emu};
use office_core::xml::{ns, Element, XmlDoc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{SStep, SlidesView};

/// The attributes of `p:presentation` a [`SStep::Setting`] can change: the first slide's number, and
/// whether title slides show footers.
pub(super) const SETTINGS: [&str; 2] = [FIRST_NUMBER, ON_TITLES];
const FIRST_NUMBER: &str = "firstSlideNum";
const ON_TITLES: &str = "showSpecialPlsOnTitleSld";

/// A layout or master that got a place for a footer: its part, and its markup before and after.
pub(super) type Changed = (String, Arc<XmlDoc>, Arc<XmlDoc>);

const DATE: &str = "dt";
const FOOTER: &str = "ftr";
const NUMBER: &str = "sldNum";

struct Kind {
    /// Its placeholder's type.
    ph: &'static str,
    name: &'static str,
    /// The placeholder's `sz`.
    size: &'static str,
    /// Its place among a layout's placeholders. A master counts from 2.
    index: u32,
    /// The field a layout has in it.
    field: &'static str,
    /// Where a master has it, as shares of the slide's width.
    x: f64,
    width: f64,
    align: &'static str,
}

/// As PowerPoint's own templates have them.
const KINDS: [Kind; 3] = [
    Kind { ph: DATE, name: "Date Placeholder", size: "half", index: 10, field: "datetimeFigureOut", x: 0.06875, width: 0.225, align: "l" },
    Kind { ph: FOOTER, name: "Footer Placeholder", size: "quarter", index: 11, field: "", x: 0.33125, width: 0.3375, align: "ctr" },
    Kind {
        ph: NUMBER,
        name: "Slide Number Placeholder",
        size: "quarter",
        index: 12,
        field: "slidenum",
        x: 0.70625,
        width: 0.225,
        align: "r",
    },
];

/// The date on a slide.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DateShown {
    /// The kind of field that keeps it today's (`datetime1`…). Without one it's only text.
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub text: String,
    /// The language of a field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
}

/// What to show or not on some slides. What's left out stays as it is.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Footers {
    pub number: Option<bool>,
    #[serde(deserialize_with = "some")]
    pub date: Option<Option<DateShown>>,
    #[serde(deserialize_with = "some")]
    pub footer: Option<Option<String>>,
}

/// Tells `null` (none) from a field that isn't there (as it is).
fn some<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// What a slide shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shown {
    pub number: bool,
    pub date: Option<DateShown>,
    pub footer: Option<String>,
}

/// Footers' frame ids while shared start here, below everyone's own ([`super::new_frame_id`]).
const SHARED_IDS: u32 = 0xfff0;

/// The kind of footer a frame is, if it's one.
pub(super) fn kind_of(f: &Frame) -> Option<&str> {
    f.placeholder.as_ref()?.kind.as_deref().filter(|k| KINDS.iter().any(|x| x.ph == *k))
}

fn is_kind(f: &Frame, kind: &str) -> bool {
    f.placeholder.as_ref().is_some_and(|p| p.kind.as_deref() == Some(kind))
}

fn field(id: &str, kind: &str, text: &str, lang: Option<&str>) -> Element {
    let lang = lang.map_or_else(|| Element::new(ns::A, "rPr"), |l| Element::new(ns::A, "rPr").with_attr("", "lang", l));
    Element::new(ns::A, "fld")
        .with_attr("", "id", id)
        .with_attr("", "type", kind)
        .with_child(lang)
        .with_child(Element::new(ns::A, "t").with_text(text))
}

/// Any id does for a field. These are the ones PowerPoint's own templates have.
const NUMBER_ID: &str = "{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}";
const DATE_ID: &str = "{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}";

/// The text of a frame with a field or plain text in place of what it says, formatted as that was.
fn with_text(f: &mut Frame, content: Inline) {
    let FrameContent::Shape { text, .. } = &mut f.content else { return };
    let body = text.get_or_insert_with(TextBody::default);
    let mut p = body.paragraphs.first().cloned().unwrap_or_default();
    // The run properties of what was there: a run's, or a field's.
    let was = p.content.iter().find_map(|i| match i {
        Inline::Text(r) => Some(r.clone()),
        Inline::Raw { xml } if xml.is(ns::A, "fld") => {
            let rpr = xml.child(ns::A, "rPr").cloned();
            let props = rpr.as_ref().map(office_core::formats::dml::read_run_props).unwrap_or_default();
            let origin = rpr.map(|r| Origin::new(Element::new(ns::A, "r").with_child(r))).unwrap_or_default();
            Some(Run { props, origin, ..Run::new("") })
        }
        _ => None,
    });
    let content = match (content, was) {
        (Inline::Text(r), Some(was)) => Inline::Text(Run { text: r.text, ..was }),
        (Inline::Raw { mut xml }, Some(was)) => {
            let mut rpr = was.origin.get().and_then(|o| o.child(ns::A, "rPr")).cloned().unwrap_or_else(|| Element::new(ns::A, "rPr"));
            office_core::formats::dml::patch_run_props(&was.props, &mut rpr);
            if let Some(lang) = xml.child(ns::A, "rPr").and_then(|r| r.attr("lang")).map(str::to_string) {
                rpr.set_attr("", "lang", lang);
            }
            xml.remove_children(ns::A, "rPr");
            xml.children.insert(0, office_core::xml::Node::Element(rpr));
            Inline::Raw { xml }
        }
        (content, _) => content,
    };
    p.content = vec![content];
    body.paragraphs = vec![p];
}

/// The field in a frame's text, if there's one.
fn field_of(f: &Frame) -> Option<&Element> {
    f.paragraphs().into_iter().flat_map(|p| &p.content).find_map(|i| match i {
        Inline::Raw { xml } if xml.is(ns::A, "fld") => Some(xml),
        _ => None,
    })
}

pub(super) fn shown(slide: &Slide) -> Shown {
    let of = |kind| slide.frames.iter().find(|f| is_kind(f, kind));
    let text = |f: &Frame| f.paragraphs().iter().map(|p| p.plain_text()).collect::<Vec<_>>().join("\n");
    Shown {
        number: of(NUMBER).is_some(),
        date: of(DATE).map(|f| {
            let field = field_of(f).filter(|x| x.attr("type").is_some_and(|t| t.starts_with("datetime")));
            DateShown {
                format: field.and_then(|x| x.attr("type")).map(str::to_string),
                text: field.and_then(|x| x.child(ns::A, "t")).map(Element::text).unwrap_or_else(|| text(f)),
                lang: field.and_then(|x| x.path(ns::A, &["rPr"])).and_then(|r| r.attr("lang")).map(str::to_string),
            }
        }),
        footer: of(FOOTER).map(text),
    }
}

/// How a layout's placeholder for a footer says its size, and its place.
pub(super) fn place_of(kind: &str) -> Option<(&'static str, u32)> {
    KINDS.iter().find(|k| k.ph == kind).map(|k| (k.size, k.index))
}

/// The field a layout's footer has in it as an example.
pub(super) fn example(kind: &str) -> Option<Element> {
    let k = KINDS.iter().find(|k| k.ph == kind && !k.field.is_empty())?;
    Some(field(if kind == NUMBER { NUMBER_ID } else { DATE_ID }, k.field, if kind == NUMBER { "‹#›" } else { "" }, None))
}

impl SlidesView {
    /// Whether title slides show footers.
    pub fn on_titles(&self) -> bool {
        self.setting(ON_TITLES).and_then(parse_bool).unwrap_or(true)
    }

    /// Whether a slide is a title slide: by its layout, or one of Writan's own.
    pub(super) fn is_title(&self, slide: &Slide) -> bool {
        super::templates::starter_kind(slide) == Some("title")
            || crate::template(&self.doc, slide.layout.as_deref()).is_some_and(|t| t.layout_type.as_deref() == Some("title"))
    }

    pub(super) fn setting(&self, name: &str) -> Option<&str> {
        self.doc.origin.get()?.attr(name)
    }

    pub(super) fn put_setting(&mut self, name: &str, value: Option<&str>) {
        let mut pres = self.doc.origin.get().cloned().unwrap_or_else(|| Element::new(ns::P, "presentation"));
        match value {
            Some(v) => pres.set_attr("", name, v),
            None => {
                pres.remove_attr("", name);
            }
        }
        self.doc.origin = Origin::new(pres);
        // The page reads the settings again with the theme.
        self.theme_ver += 1;
        self.bump_slidenums(0);
    }

    fn set(&mut self, name: &str, value: Option<String>) -> Option<SStep> {
        let before = self.setting(name).map(str::to_string);
        (before != value).then(|| {
            self.put_setting(name, value.as_deref());
            SStep::Setting { name: name.to_string(), before, after: value }
        })
    }

    /// Someone's change to a setting. The last one wins.
    pub(super) fn take_setting(&mut self, step: &Value) -> Option<SStep> {
        let name = step["name"].as_str().filter(|n| SETTINGS.contains(n))?;
        let before = self.setting(name).map(str::to_string);
        let after = step["after"].as_str().map(str::to_string);
        self.put_setting(name, after.as_deref());
        Some(SStep::Setting { name: name.to_string(), before, after })
    }

    /// Makes the first slide's number `n`.
    pub fn set_first_number(&mut self, n: u32) {
        let sel = self.sel.clone();
        if let Some(step) = self.set(FIRST_NUMBER, (n != 1).then(|| n.min(9999).to_string())) {
            self.record(vec![step], sel, None);
        }
    }

    /// Shows or hides footers on slides, as one change.
    pub fn set_footers(&mut self, indexes: &[usize], what: &Footers) {
        let sel = self.sel.clone();
        let steps = self.footer_steps(indexes, what);
        self.record_footers(steps, sel);
    }

    fn record_footers(&mut self, steps: Vec<SStep>, sel: super::Sel) {
        if steps.is_empty() {
            return;
        }
        self.clamp_sel();
        self.slides_meta_ver += 1;
        self.record(steps, sel, None);
        // A footer is as big as its layout has it.
        self.to_fit.clear();
    }

    fn footer_steps(&mut self, indexes: &[usize], what: &Footers) -> Vec<SStep> {
        let mut steps = Vec::new();
        for &index in indexes {
            let Some(before) = self.slides().get(index).cloned() else { continue };
            let mut after = before.clone();
            if let Some(on) = what.number {
                let number = self.first_number() + index as i64;
                self.show(
                    &mut after,
                    NUMBER,
                    on.then(|| Inline::Raw { xml: field(NUMBER_ID, "slidenum", &number.to_string(), None) }),
                    false,
                );
            }
            if let Some(date) = &what.date {
                let content = date.as_ref().map(|d| match &d.format {
                    Some(format) => Inline::Raw { xml: field(DATE_ID, format, &d.text, d.lang.as_deref()) },
                    None => Inline::Text(Run::new(&d.text)),
                });
                self.show(&mut after, DATE, content, true);
            }
            if let Some(footer) = &what.footer {
                self.show(&mut after, FOOTER, footer.as_ref().map(|t| Inline::Text(Run::new(t))), true);
            }
            if after == before {
                continue;
            }
            self.slides_mut()[index] = after.clone();
            self.touch(index);
            steps.push(SStep::Slide { index, before: std::sync::Arc::new(before), after: std::sync::Arc::new(after) });
        }
        steps
    }

    /// The first slide's number.
    pub fn first_number(&self) -> i64 {
        self.setting(FIRST_NUMBER).and_then(|n| n.parse().ok()).unwrap_or(1)
    }

    /// Gives a slide a footer of `kind` that says `content`, or takes it away. With `rewrite`, one it
    /// has says so too.
    fn show(&mut self, slide: &mut Slide, kind: &str, content: Option<Inline>, rewrite: bool) {
        let Some(content) = content else {
            slide.frames.retain(|f| !is_kind(f, kind));
            return;
        };
        if let Some(f) = slide.frames.iter_mut().find(|f| is_kind(f, kind)) {
            if rewrite {
                with_text(f, content);
            }
            return;
        }
        let Some(mut f) = self.new_footer(slide, kind) else { return };
        with_text(&mut f, content);
        slide.frames.push(f);
    }

    /// An empty footer for a slide, in the place its layout has for it.
    fn new_footer(&mut self, slide: &Slide, kind: &str) -> Option<Frame> {
        let Kind { name, size, .. } = KINDS.iter().find(|k| k.ph == kind)?;
        let layout = slide.layout.clone()?;
        self.place_footer(&layout, kind);
        let template = crate::template(&self.doc, Some(&layout))?;
        let index = template.placeholders.iter().find(|p| p.kind == kind)?.index;
        // While shared, the same on every copy: two people adding one at once add the same one.
        let own = SHARED_IDS + KINDS.iter().position(|k| k.ph == kind)? as u32;
        let free = self.replica.is_some() && super::find_frame(&slide.frames, own).is_none();
        let id = if free { own } else { super::new_frame_id(&slide.frames, self.frame_seed()) };
        let mut ph = Element::new(ns::P, "ph").with_attr("", "type", kind).with_attr("", "sz", *size);
        if let Some(i) = index {
            ph.set_attr("", "idx", i.to_string());
        }
        Some(Frame {
            id,
            name: format!("{name} {}", id.saturating_sub(1)),
            description: None,
            decorative: false,
            hidden: false,
            shape: Default::default(),
            placeholder: Some(Ph { kind: Some(kind.to_string()), index }),
            link: None,
            content: FrameContent::Shape { text: Some(TextBody::default()), connector: false },
            origin: Origin::new(crate::placeholder_sp(id, name, ph)),
        })
    }

    /// Shows or hides footers on title slides. Shown, they're the ones the slides after them have.
    pub fn set_title_footers(&mut self, on: bool) {
        let sel = self.sel.clone();
        let Some(step) = self.set(ON_TITLES, (!on).then(|| "0".to_string())) else { return };
        let mut steps = vec![step];
        let titles: Vec<usize> = (0..self.slides().len()).filter(|&i| self.is_title(&self.slides()[i])).collect();
        let what = match on {
            true => self.everywhere(),
            false => Footers { number: Some(false), date: Some(None), footer: Some(None) },
        };
        steps.extend(self.footer_steps(&titles, &what));
        self.record_footers(steps, sel);
    }

    /// What every slide besides the title slides shows: what a new slide gets.
    fn everywhere(&self) -> Footers {
        let all: Vec<Shown> = self.slides().iter().filter(|s| !self.is_title(s)).map(shown).collect();
        let Some(last) = all.last().cloned() else { return Footers::default() };
        Footers {
            number: all.iter().all(|s| s.number).then_some(true),
            date: last.date.filter(|_| all.iter().all(|s| s.date.is_some())).map(Some),
            footer: last.footer.filter(|_| all.iter().all(|s| s.footer.is_some())).map(Some),
        }
    }

    /// Gives a slide that's about to be added what the others show.
    pub(super) fn add_footers(&mut self, slide: &mut Slide, at: usize) {
        if self.is_title(slide) && !self.on_titles() {
            return;
        }
        let what = self.everywhere();
        if what.number.is_some() {
            let number = (self.first_number() + at as i64).to_string();
            self.show(slide, NUMBER, Some(Inline::Raw { xml: field(NUMBER_ID, "slidenum", &number, None) }), false);
        }
        for (kind, there) in [(DATE, what.date.is_some()), (FOOTER, what.footer.is_some())] {
            // As the nearest slide before it has it, formatting and all.
            let near = self.slides()[..at.min(self.slides().len())].iter().rev().chain(self.slides());
            let from = near.filter(|_| there).find_map(|s| s.frames.iter().find(|f| is_kind(f, kind))).cloned();
            if let (Some(from), Some(mut f)) = (from, self.new_footer(slide, kind)) {
                f.content = from.content;
                slide.frames.push(f);
            }
        }
    }

    /// Puts a slide on another layout, with its footers in that one's places. Going to or from a title
    /// slide's takes them off or brings them back, when title slides don't show them.
    pub(super) fn put_on_layout(&mut self, slide: &mut Slide, at: usize, layout: &str) {
        let hid = !self.on_titles() && self.is_title(slide);
        super::templates::clear_starter(slide);
        slide.layout = Some(layout.to_string());
        if !self.on_titles() && self.is_title(slide) {
            slide.frames.retain(|f| kind_of(f).is_none());
        } else if hid && !slide.frames.iter().any(|f| kind_of(f).is_some()) {
            self.add_footers(slide, at);
        }
        self.footers_to_layout(slide);
    }

    /// After a new theme, whose layouts can have no places for footers: the steps that keep them.
    pub(super) fn keep_footers(&mut self) -> Vec<SStep> {
        let mut steps = Vec::new();
        for index in 0..self.slides().len() {
            let before = self.slides()[index].clone();
            let mut after = before.clone();
            self.footers_to_layout(&mut after);
            if after != before {
                self.slides_mut()[index] = after.clone();
                self.touch(index);
                steps.push(SStep::Slide { index, before: std::sync::Arc::new(before), after: std::sync::Arc::new(after) });
            }
        }
        steps
    }

    /// Keeps a slide's footers in their places when it moves to another layout, which can number them
    /// otherwise.
    fn footers_to_layout(&mut self, slide: &mut Slide) {
        let Some(layout) = slide.layout.clone() else { return };
        for Kind { ph: kind, .. } in KINDS {
            if !slide.frames.iter().any(|f| is_kind(f, kind)) {
                continue;
            }
            self.place_footer(&layout, kind);
            let index = crate::template(&self.doc, Some(&layout)).and_then(|t| t.placeholders.iter().find(|p| p.kind == kind)?.index);
            for f in slide.frames.iter_mut().filter(|f| is_kind(f, kind)) {
                if let Some(p) = &mut f.placeholder {
                    p.index = index;
                }
            }
        }
    }

    // ---- places on layouts ----

    /// Makes sure `layout` has a place for a footer of `kind`. A new one goes ahead of the change being
    /// made, as part of it.
    pub(super) fn place_footer(&mut self, layout: &str, kind: &str) {
        let parts = self.add_footer_place(layout, kind);
        if !parts.is_empty() {
            self.placed.push(SStep::Place { layout: layout.to_string(), kind: kind.to_string(), parts: Arc::new(parts), back: false });
        }
    }

    /// Adds a place for a footer of `kind` to a layout, and to its master, unless they have one. Returns
    /// the parts that changed.
    fn add_footer_place(&mut self, layout: &str, kind: &str) -> Vec<Changed> {
        let Some(place) = KINDS.iter().find(|k| k.ph == kind) else { return Vec::new() };
        let Some(template) = crate::template(&self.doc, Some(layout)).filter(|t| t.layout_type.is_some()) else { return Vec::new() };
        if template.placeholders.iter().any(|p| p.kind == kind) {
            return Vec::new();
        }
        let master = template.master.clone();
        // An index no other placeholder of the layout has.
        let taken: Vec<u32> = template.placeholders.iter().filter_map(|p| p.index).collect();
        let index = std::iter::once(place.index).chain(13..).find(|i| !taken.contains(i)).unwrap_or(place.index);
        let has = crate::template(&self.doc, master.as_deref()).is_none_or(|t| t.placeholders.iter().any(|p| p.kind == kind));
        let mut parts = Vec::new();
        if let Some(master) = master.filter(|_| !has) {
            parts.extend(self.add_place(&master, place, place.index - 8, true));
        }
        parts.extend(self.add_place(layout, place, index, false));
        self.templates_changed(&parts);
        parts
    }

    /// Someone's place for a footer, which the layout may have by now.
    pub(super) fn take_place(&mut self, step: &Value) -> Option<SStep> {
        let (layout, kind) = (step["layout"].as_str()?.to_string(), step["kind"].as_str()?.to_string());
        let parts = match step["parts"].as_array() {
            None => self.add_footer_place(&layout, &kind),
            // Taken away again, by undoing it alone.
            Some(parts) => {
                let read = |p: &Value| {
                    let part = p[0].as_str()?.to_string();
                    let was = self.doc.package.as_ref()?.xml_shared(&part).ok()?;
                    Some((part, was, Arc::new(XmlDoc::new(office_core::xml::parse_element(p[1].as_str()?).ok()?))))
                };
                let parts = parts.iter().map(read).collect::<Option<Vec<Changed>>>()?;
                self.put_templates(parts.iter().map(|(part, _, xml)| (part, xml)));
                parts
            }
        };
        Some(SStep::Place { layout, kind, parts: Arc::new(parts), back: step["parts"].is_array() })
    }

    pub(super) fn send_place(layout: &str, kind: &str, parts: &[Changed], back: bool) -> Value {
        let mut out = json!({ "k": "place", "layout": layout, "kind": kind });
        if back {
            out["parts"] = parts.iter().map(|(part, _, xml)| json!([part, xml.root.to_xml_string()])).collect();
        }
        out
    }

    fn add_place(&mut self, part: &str, place: &Kind, index: u32, master: bool) -> Option<Changed> {
        let Kind { ph: kind, name, size, x, width, align, .. } = *place;
        let slide = self.slide_size();
        // PowerPoint has them at two thirds of the size of other text, 12 points.
        let default = crate::template(&self.doc, Some(part)).filter(|_| master).and_then(|t| t.other.first()?.1.size);
        let points = (default.map_or(1800, |s| s.0) * 2 / 3).max(100);
        let pkg = self.doc.package.as_mut()?;
        let was = pkg.xml_shared(part).ok()?;
        let mut xml = (*was).clone();
        let tree = xml.root.child_mut(ns::P, "cSld")?.child_mut(ns::P, "spTree")?;
        fn highest(el: &Element) -> u32 {
            let own = el.is(ns::P, "cNvPr").then(|| el.attr("id")?.parse().ok()).flatten().unwrap_or(1);
            el.elements().map(highest).fold(own, u32::max)
        }
        let id = highest(tree).saturating_add(1);
        let ph = Element::new(ns::P, "ph").with_attr("", "type", kind).with_attr("", "sz", size).with_attr("", "idx", index.to_string());
        let mut sp = crate::placeholder_sp(id, &format!("{name} {}", id - 1), ph);
        let mut body = Element::new(ns::A, "bodyPr");
        let mut list = Element::new(ns::A, "lstStyle");
        if master {
            let share = |side: Emu, k: f64| Emu((side.0 as f64 * k).round() as i64);
            let at = Xfrm {
                x: share(slide.width, x),
                y: share(slide.height, 0.926_85),
                width: share(slide.width, width),
                height: share(slide.height, 0.053_24),
                ..Default::default()
            };
            let pr = sp.child_or_insert(ns::P, "spPr");
            pr.push(at.to_xml(ns::A));
            pr.push(Element::new(ns::A, "prstGeom").with_attr("", "prst", "rect").with_child(Element::new(ns::A, "avLst")));
            body.set_attr("", "anchor", "ctr");
            let gray = Element::new(ns::A, "schemeClr")
                .with_attr("", "val", "tx1")
                .with_child(Element::new(ns::A, "tint").with_attr("", "val", "75000"));
            let look = Element::new(ns::A, "defRPr")
                .with_attr("", "sz", points.to_string())
                .with_child(Element::new(ns::A, "solidFill").with_child(gray));
            list.push(Element::new(ns::A, "lvl1pPr").with_attr("", "algn", align).with_child(look));
        }
        let mut p = Element::new(ns::A, "p");
        if let Some(field) = example(kind) {
            p.push(field);
        }
        sp.push(Element::new(ns::P, "txBody").with_child(body).with_child(list).with_child(p));
        let at = tree.children.iter().position(|n| matches!(n, office_core::xml::Node::Element(e) if e.is(ns::P, "extLst")));
        tree.children.insert(at.unwrap_or(tree.children.len()), office_core::xml::Node::Element(sp));
        pkg.put_xml(part, &xml, if master { types::PPTX_MASTER } else { types::PPTX_LAYOUT });
        Some((part.to_string(), was, pkg.xml_shared(part).ok()?))
    }
}

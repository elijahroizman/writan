//! Making, changing and deleting styles: what the commands do. Few documents ever have it done, so in the
//! app this code loads on demand, once the page is about to need it (`on_demand`). Each command turns into
//! steps ([`StyleStep`]) that need none of it to be undone, sent, merged and recovered.

use office_core::drawing::{Color, Rgb};
use office_core::formats::docx::{patch_para_props, patch_run_props, read_para_props, read_run_props, val, PPR, RPR};
use office_core::model::{Align, Inline, LineSpacing, Origin, ParaProps, Paragraph, Run, RunProps, Strike};
use office_core::sort::sort_by;
use office_core::units::{Emu, FontSize, Percent};
use office_core::xml::{ns, Element, Node};
use office_engine::edit::{self, Splice};
use office_engine::pos;
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::state::display_name;
use super::style_edit::{styles_in, take_markup, take_styles, StyleStep, MOST_SPACING};
use super::{ParaIndents, WStep, WordView};
use crate::styles::{self, place, plain, PBDR};
use crate::{style_markup, word, StyleKind, Styles};

/// How a style looks, or what to change of that. Of a style, a setting that's `None` isn't set by
/// it or the styles it's based on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StyleLook {
    pub font: Option<String>,
    /// Half-points.
    pub size: Option<u32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub small_caps: Option<bool>,
    /// `RRGGBB`.
    pub color: Option<String>,
    /// Space between letters, in twentieths of a point.
    pub spacing: Option<i64>,
    pub align: Option<String>,
    pub line_spacing: Option<f64>,
    pub indents: ParaIndents<Option<i64>>,
}

/// What a style takes over from the selection: its look, and the text itself.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Take {
    Nothing,
    /// The look, and what's in the style already has it from the style.
    Look,
    /// The look, and the selection goes in the style.
    All,
}

/// What to make of a style: the one called `id`, or a new one with the look of the selection.
/// Settings left out stay as they are.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StyleDraft {
    pub id: Option<String>,
    pub name: Option<String>,
    /// A new style is for text, not paragraphs.
    pub character: bool,
    /// What to take over from the selection. A new style takes [`Take::All`] unless this says otherwise, and
    /// one that's there nothing.
    pub take: Option<Take>,
    /// Take the style `id` out instead: one that someone made.
    pub delete: bool,
    /// The style it's based on, or none for `""`.
    pub based_on: Option<String>,
    /// The style of the paragraph after it, or the same one for `""`.
    pub next: Option<String>,
    pub look: StyleLook,
}

/// A style as the page shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleInfo {
    pub name: String,
    pub character: bool,
    /// Made by someone, so it can be renamed and deleted.
    pub custom: bool,
    pub based_on: Option<String>,
    pub next: Option<String>,
    pub look: StyleLook,
}

/// Paragraph markup that isn't a style's: what the paragraph is in, its list, and what the model reads.
const NOT_IN_PPR: [&str; 13] =
    ["pStyle", "framePr", "numPr", "bidi", "spacing", "ind", "jc", "textDirection", "divId", "cnfStyle", "rPr", "sectPr", "pPrChange"];

/// The same of text.
const IN_RPR: [&str; 10] = ["outline", "shadow", "emboss", "imprint", "vanish", "w", "kern", "position", "bdr", "shd"];

/// The formatting set on the selected text, for a style to take over.
#[derive(Default)]
struct Direct {
    para: ParaProps,
    run: RunProps,
    /// What the model leaves out.
    ppr: Vec<Element>,
    rpr: Vec<Element>,
}

fn kept_ppr(e: &Element) -> bool {
    e.in_ns(ns::W) && !NOT_IN_PPR.contains(&e.local.as_str())
}

fn kept_rpr(e: &Element) -> bool {
    e.in_ns(ns::W14) || (e.in_ns(ns::W) && IN_RPR.contains(&e.local.as_str()))
}

fn align_name(a: Align, rtl: bool) -> &'static str {
    match (a, rtl) {
        (Align::Center, _) => "center",
        (Align::Justify | Align::Distribute, _) => "justify",
        (Align::Right, false) | (Align::Left, true) => "right",
        _ => "left",
    }
}

/// Lays what `over` sets on `el`'s children, by name: a paragraph's tab stops and the sides of its
/// border one by one.
fn put(el: &mut Element, over: &[Element], order: &[&[&str]]) {
    for new in over {
        let now = el.elements().find(|e| e.local == new.local && e.ns == new.ns);
        let merged = match (now, new.local.as_str()) {
            (Some(now), "tabs") if new.in_ns(ns::W) => {
                let at = |e: &Element| e.attr_ns(ns::W, "pos").and_then(|p| p.parse::<i64>().ok());
                let mut tabs: Vec<Element> = now.elements().filter(|t| !new.elements().any(|n| at(n) == at(t))).cloned().collect();
                tabs.extend(new.elements().cloned());
                let mut places: Vec<(Option<i64>, usize)> = tabs.iter().map(at).zip(0..).collect();
                sort_by(&mut places, Ord::cmp);
                places.iter().fold(Element::new(ns::W, "tabs"), |el, (_, i)| el.with_child(tabs[*i].clone()))
            }
            (Some(now), "pBdr") => {
                let mut all = now.clone();
                new.elements().for_each(|side| all.place(side.clone(), PBDR));
                all
            }
            _ => new.clone(),
        };
        if new.in_ns(ns::W) {
            el.place(merged, order);
        } else {
            el.children.retain(|n| !matches!(n, Node::Element(e) if e.local == new.local && e.ns == new.ns));
            el.push(merged);
        }
    }
}

/// What a toggle has to be in a style's own markup for its text to come to `want`: bold over bold is off
/// again. `None` when it does already. `default` is what the document's defaults say, which count too.
fn toggled(want: Option<bool>, now: Option<bool>, inherited: Option<bool>, default: bool) -> Option<Option<bool>> {
    let want = want.filter(|w| *w != now.unwrap_or(false))?;
    Some((want != inherited.unwrap_or(false)).then_some(default ^ want))
}

/// What the look of a style is made from.
struct Resolved {
    para: ParaProps,
    run: RunProps,
}

impl WordView {
    fn resolved(&self, styles: &Styles, id: Option<&str>, character: bool) -> Resolved {
        let (para, run) = styles.look(id, character, self.doc.theme.as_ref());
        Resolved { para, run }
    }

    fn look_from(&self, r: &Resolved, character: bool) -> StyleLook {
        let run = &r.run;
        let on = |v: Option<bool>| v.or((!character).then_some(false));
        let mut look = StyleLook {
            font: run.font.clone().or_else(|| (!character).then(|| super::resolve::DEFAULT_FONT.to_string())),
            size: run.size.map(|s| s.half_points()).or((!character).then_some(20)),
            bold: on(run.bold),
            italic: on(run.italic),
            underline: on(run.underline.as_ref().map(|u| u != "none")),
            strike: on(run.strike.map(|s| s != Strike::None)),
            small_caps: on(run.small_caps),
            color: run.color.as_ref().map(|c| super::resolve::paint_color(self.doc.theme.as_ref(), c).rgb.hex()),
            spacing: run.spacing.map(Emu::twips).or((!character).then_some(0)),
            ..Default::default()
        };
        if !character {
            let p = &r.para;
            let all = ParaIndents::of(p);
            look.align = Some(align_name(p.align.unwrap_or(Align::Left), p.rtl == Some(true)).to_string());
            look.line_spacing = match p.line_spacing {
                Some(LineSpacing::Multiple(m)) => Some((m.fraction() * 100.0).round() / 100.0),
                Some(_) => None,
                None => Some(1.0),
            };
            look.indents = ParaIndents {
                left: Some(all.left),
                right: Some(all.right),
                first_line: Some(all.first_line),
                before: Some(all.before),
                after: Some(all.after),
            };
        }
        look
    }

    /// Changes a style's markup to look like `want`, only in what differs from how it looks now. What
    /// comes to the same as in the style it's based on is left to that one.
    fn restyle(&self, styles: &Styles, el: &mut Element, character: bool, want: &StyleLook, caps: Option<bool>) {
        let styles = styles.with(el);
        let base = el.child(ns::W, "basedOn").and_then(|b| b.attr_ns(ns::W, "val")).map(str::to_string);
        let resolved = self.resolved(&styles, el.attr_ns(ns::W, "styleId"), character);
        let now = self.look_from(&resolved, character);
        let from = self.resolved(&styles, base.as_deref(), character);
        let inherited = self.look_from(&from, character);
        let own = |name: &str| el.child(ns::W, name).cloned().unwrap_or_else(|| Element::new(ns::W, name));
        let (mut ppr, mut rpr) = (own("pPr"), own("rPr"));
        let (mut para, mut run) = (read_para_props(&ppr), read_run_props(&rpr));
        let theme = self.theme();

        let default = |f: &dyn Fn(&RunProps) -> bool| !character && f(&styles.default_run);
        if let Some(v) = toggled(want.bold, now.bold, inherited.bold, default(&|r| r.bold == Some(true))) {
            (run.bold, run.bold_complex) = (v, v);
        }
        if let Some(v) = toggled(want.italic, now.italic, inherited.italic, default(&|r| r.italic == Some(true))) {
            (run.italic, run.italic_complex) = (v, v);
        }
        let struck = default(&|r| r.strike.is_some_and(|s| s != Strike::None));
        if let Some(v) = toggled(want.strike, now.strike, inherited.strike, struck) {
            run.strike = v.map(|on| if on { Strike::Single } else { Strike::None });
        }
        if let Some(v) = toggled(want.small_caps, now.small_caps, inherited.small_caps, default(&|r| r.small_caps == Some(true))) {
            run.small_caps = v;
        }
        // Capitals hide small ones.
        let caps = if want.small_caps == Some(true) { Some(false) } else { caps };
        if let Some(v) = toggled(caps, resolved.run.caps, from.run.caps, default(&|r| r.caps == Some(true))) {
            run.caps = v;
        }
        if let Some(on) = want.underline.filter(|on| *on != now.underline.unwrap_or(false)) {
            run.underline = (on != inherited.underline.unwrap_or(false)).then(|| if on { "single" } else { "none" }.to_string());
        }
        if let Some(font) = want.font.as_ref().filter(|f| Some(*f) != now.font.as_ref()) {
            let set = (!font.is_empty() && Some(font) != inherited.font.as_ref()).then(|| font.clone());
            (run.font, run.font_complex) = (set.clone(), set);
        }
        if let Some(size) = want.size.filter(|s| Some(*s) != now.size) {
            let set = (size != 0 && Some(size) != inherited.size).then(|| FontSize::from_half_points(size.clamp(2, 3276)));
            (run.size, run.size_complex) = (set, set);
        }
        if let Some(color) = want.color.as_ref().filter(|c| Some(*c) != now.color.as_ref()) {
            run.color = if Some(color) == inherited.color.as_ref() { None } else { Rgb::parse(color).map(Color::rgb) };
        }
        if let Some(spacing) = want.spacing.filter(|s| Some(*s) != now.spacing) {
            run.spacing = (Some(spacing) != inherited.spacing).then(|| Emu::from_twips(spacing.clamp(-MOST_SPACING, MOST_SPACING)));
        }
        if !character {
            let rtl = resolved.para.rtl == Some(true);
            if let Some(align) = want.align.as_ref().filter(|a| Some(*a) != now.align.as_ref()) {
                para.align = (Some(align) != inherited.align.as_ref()).then(|| super::commands::align_from(align, rtl));
            }
            if let Some(m) = want.line_spacing.filter(|m| Some(*m) != now.line_spacing) {
                let set = LineSpacing::Multiple(Percent((m * f64::from(Percent::WHOLE)).round() as i32));
                para.line_spacing = (Some(m) != inherited.line_spacing).then_some(set);
            }
            let was = para.clone();
            want.indents.set(ParaIndents::of(&resolved.para), rtl, &mut para);
            macro_rules! left_to_base {
                ($($f:ident),*) => { $( if para.$f != was.$f && para.$f.unwrap_or(Emu(0)) == from.para.$f.unwrap_or(Emu(0)) { para.$f = None; } )* };
            }
            left_to_base!(indent_start, indent_end, indent_first_line, space_before, space_after);
        }
        patch_para_props(&para, &mut ppr);
        patch_run_props(&run, &mut rpr, &theme);
        place(el, ppr);
        place(el, rpr);
    }

    /// The formatting set on the paragraph and the text the selection starts with.
    fn direct(&self, character: bool) -> Direct {
        let mut out = Direct::default();
        let Some(p) = self.paragraph() else { return out };
        let run = self.first_run();
        let ppr = p.origin.get().and_then(|o| o.child(ns::W, "pPr"));
        let rpr = match run {
            Some(r) => r.origin.get().and_then(|o| o.child(ns::W, "rPr")),
            None => ppr.and_then(|p| p.child(ns::W, "rPr")),
        };
        out.run = self.pending.clone().or_else(|| run.map(|r| r.props.clone())).or_else(|| p.mark.as_deref().cloned()).unwrap_or_default();
        (out.run.style, out.run.lang, out.run.rtl) = (None, None, None);
        out.rpr = rpr.into_iter().flat_map(Element::elements).filter(|e| kept_rpr(e)).cloned().collect();
        if !character {
            out.para = ParaProps { style: None, level: None, rtl: None, ..p.props.clone() };
            out.ppr = ppr.into_iter().flat_map(Element::elements).filter(|e| kept_ppr(e)).cloned().collect();
        }
        out
    }

    /// Gives a style the formatting `d`.
    fn absorb(&self, styles: &Styles, el: &mut Element, character: bool, d: &Direct) {
        let theme = self.theme();
        let own = |name: &str| el.child(ns::W, name).cloned().unwrap_or_else(|| Element::new(ns::W, name));
        let (mut ppr, mut rpr) = (own("pPr"), own("rPr"));
        let mut para = read_para_props(&ppr);
        para.overlay(&d.para);
        patch_para_props(&para, &mut ppr);
        put(&mut ppr, &d.ppr, PPR);
        // Toggles are worked out below: over a style that has them on, they'd turn it off.
        let mut run = read_run_props(&rpr);
        let over = RunProps {
            bold: None,
            italic: None,
            bold_complex: None,
            italic_complex: None,
            caps: None,
            small_caps: None,
            strike: d.run.strike.filter(|s| *s == Strike::Double),
            ..d.run.clone()
        };
        run.overlay(&over);
        patch_run_props(&run, &mut rpr, &theme);
        put(&mut rpr, &d.rpr, RPR);
        place(el, ppr);
        place(el, rpr);
        let want = StyleLook {
            bold: d.run.bold,
            italic: d.run.italic,
            strike: d.run.strike.map(|s| s != Strike::None),
            small_caps: d.run.small_caps,
            ..Default::default()
        };
        self.restyle(styles, el, character, &want, d.run.caps);
    }

    /// The markup `draft` makes, with the formatting it takes over from the selection. `None` when it can't
    /// be made.
    fn drafted(&self, draft: &StyleDraft) -> Option<(Element, Option<Direct>)> {
        let take = draft.take.unwrap_or(if draft.id.is_some() { Take::Nothing } else { Take::All });
        let mut styles = word(&self.doc)?.styles.clone();
        for id in [&draft.based_on, &draft.next, &draft.id].into_iter().flatten().filter(|id| !id.is_empty()) {
            if styles.get(id).is_none() {
                styles = styles.with(&styles::builtin(id)?);
            }
        }
        let mut el = match &draft.id {
            Some(id) => style_markup(&self.doc, id).map(|(_, el)| el).or_else(|| styles::builtin(id).map(plain))?,
            None => {
                let (kind, name) = if draft.character { (StyleKind::Character, "character") } else { (StyleKind::Paragraph, "paragraph") };
                // From what the selection is in.
                let own = if draft.character { self.text_style() } else { self.paragraph()?.props.style.clone() };
                let own = own.filter(|id| take != Take::Nothing && styles.get(id).is_some_and(|s| s.kind == kind));
                let base = own.or_else(|| styles.default_of(kind).map(|s| s.id.clone()));
                let mut el = Element::new(ns::W, "style")
                    .with_attr(ns::W, "type", name)
                    .with_attr(ns::W, "customStyle", "1")
                    .with_attr(ns::W, "styleId", new_id(&styles, draft.name.as_deref().unwrap_or("Style")))
                    .with_child(value("name", draft.name.as_deref().unwrap_or("").trim()));
                if let Some(base) = &base {
                    place(&mut el, value("basedOn", base));
                }
                place(&mut el, Element::new(ns::W, "qFormat"));
                el
            }
        };
        let id = el.attr_ns(ns::W, "styleId")?.to_string();
        let character = el.attr_ns(ns::W, "type") == Some("character");
        let custom = el.attr_ns(ns::W, "customStyle").is_some();
        let taken = (take != Take::Nothing).then(|| self.direct(character));
        if let Some(taken) = &taken {
            self.absorb(&styles, &mut el, character, taken);
        }
        if let Some(name) = draft.name.as_ref().filter(|_| custom) {
            place(&mut el, value("name", name.trim()));
        }
        // Only on one of its kind, and only a paragraph has one after it.
        let kind = if character { StyleKind::Character } else { StyleKind::Paragraph };
        let other = |s: &String| styles.get(s).is_some_and(|s| s.kind != kind);
        if draft.based_on.as_ref().is_some_and(other) || (draft.next.is_some() && (character || draft.next.as_ref().is_some_and(other))) {
            return None;
        }
        if let Some(base) = &draft.based_on {
            if base.is_empty() {
                el.clear(ns::W, &["basedOn"]);
            } else {
                // Not on itself, by way of others or not.
                if styles.chain(base).iter().any(|s| s.id == id) {
                    return None;
                }
                place(&mut el, value("basedOn", base));
            }
        }
        if let Some(next) = &draft.next {
            el.clear(ns::W, &["next"]);
            if !next.is_empty() && *next != id {
                place(&mut el, value("next", next));
            }
        }
        self.restyle(&styles, &mut el, character, &draft.look, None);
        Some((el, taken))
    }

    /// What the style `draft` makes would be like.
    pub fn style_info(&self, draft: &StyleDraft) -> Option<StyleInfo> {
        let (el, _) = self.drafted(draft)?;
        let mut styles = word(&self.doc)?.styles.with(&el);
        let base = el.child(ns::W, "basedOn").and_then(|b| b.attr_ns(ns::W, "val"));
        if let Some(built_in) = base.filter(|b| styles.get(b).is_none()).and_then(styles::builtin) {
            styles = styles.with(&built_in);
        }
        let s = styles.get(el.attr_ns(ns::W, "styleId")?)?;
        let character = s.kind == StyleKind::Character;
        Some(StyleInfo {
            name: display_name(&s.name),
            character,
            custom: s.custom,
            based_on: s.based_on.clone(),
            next: s.next.clone(),
            look: self.look_from(&self.resolved(&styles, Some(&s.id), character), character),
        })
    }

    /// Whether a style can be called `name`: Word tells its styles apart by name, whatever the case, and
    /// uses some characters for itself.
    pub(super) fn can_be_called(&self, name: &str, id: Option<&str>) -> bool {
        let name = name.trim();
        let Some(w) = word(&self.doc) else { return false };
        let words_own = |n: &str| {
            let id: String = n.split_whitespace().map(display_name).collect();
            styles::builtin(&id)
                .is_some_and(|s| s.child(ns::W, "name").and_then(|e| e.attr_ns(ns::W, "val")).is_some_and(|b| b.eq_ignore_ascii_case(n)))
        };
        let taken = w.styles.styles.iter().any(|s| s.name.to_lowercase() == name.to_lowercase() && Some(s.id.as_str()) != id);
        !name.is_empty() && name.chars().count() <= 253 && !name.contains([',', ';', '{', '}', '\\']) && !taken && !words_own(name)
    }

    /// Makes the style `draft` describes, or changes it. A new one goes on the selected text, whose own
    /// formatting it takes over. Returns its id, or why not: `name`, when it can't be called that, or
    /// `missing`.
    pub fn save_style(&mut self, draft: &StyleDraft) -> Result<String, &'static str> {
        let known = draft.id.as_deref().and_then(|id| word(&self.doc)?.styles.get(id));
        let named = draft.id.is_none() || (draft.name.is_some() && known.is_some_and(|s| s.custom));
        if named && !self.can_be_called(draft.name.as_deref().unwrap_or(""), draft.id.as_deref()) {
            return Err("name");
        }
        let (el, taken) = self.drafted(draft).ok_or("missing")?;
        for id in [&draft.id, &draft.based_on, &draft.next].into_iter().flatten() {
            self.add_style(id);
        }
        let id = el.attr_ns(ns::W, "styleId").ok_or("missing")?.to_string();
        let character = el.attr_ns(ns::W, "type") == Some("character");
        // The list the selection was put in goes along, or that it was taken out of its style's.
        let number = |p: &Paragraph| p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "numPr", "numId"]).and_then(val)).is_some();
        let list = taken.as_ref().filter(|_| !character).and_then(|_| self.paragraph()).filter(|p| number(p));
        let list = list.and_then(|p| crate::list_of(&self.doc, p));
        self.begin_group();
        self.change_style_and_link(&id, el);
        if let Some(taken) = taken {
            if character {
                self.style_text(&id, &taken, &draft.look);
            } else {
                self.style_paragraphs(&id, &taken, &draft.look, draft.take == Some(Take::Look));
            }
        }
        if let Some(list) = list {
            self.style_takes_list(&id, list.clone());
            let mut paras = self.selected_paras();
            for p in &mut paras {
                let same = p.props.style.as_deref() == Some(&id) && number(p) && crate::list_of(&self.doc, p).as_ref() == Some(&list);
                if let Some(mut own) = p.origin.get().filter(|_| same).cloned() {
                    own.child_or_insert(ns::W, "pPr").clear(ns::W, &["numPr"]);
                    p.origin = Origin::new(own);
                    p.props.level = None;
                }
            }
            self.put_selected(paras);
        }
        self.end_group();
        Ok(id)
    }

    /// Deletes a style someone made. Its paragraphs go back to the default style, and the styles based on
    /// it are based on what it was based on.
    pub fn delete_style(&mut self, id: &str) -> Result<(), &'static str> {
        let styles = word(&self.doc).map(|w| w.styles.clone()).ok_or("missing")?;
        let style = styles.get(id).filter(|s| s.custom && !s.default).ok_or("missing")?;
        let ids: Vec<&str> = [Some(id), style.link.as_deref()].into_iter().flatten().collect();
        let gone = |s: &Option<String>| s.as_deref().is_some_and(|s| ids.contains(&s));
        self.begin_group();
        for story in self.stories().collect::<Vec<_>>() {
            let mut paths = Vec::new();
            let mut at = pos::story_start(self.blocks(story)).map(|p| p.path);
            while let Some(path) = at {
                let blocks = self.blocks(story);
                at = pos::next_para(blocks, &path);
                if pos::para(blocks, &path).is_some_and(|p| styles_in(p).any(|s| ids.contains(&s))) {
                    paths.push(path);
                }
            }
            if paths.is_empty() {
                continue;
            }
            let root = self.blocks_mut(story);
            let splices: Vec<Splice> =
                paths.iter().filter_map(|path| edit::change_para(root, path, |p| take_styles(p, &|id| ids.contains(&id)))).collect();
            let here = (self.story, self.sel.clone());
            self.record_as(story, splices, here, None);
        }
        for s in styles.styles.iter().filter(|s| !ids.contains(&s.id.as_str())) {
            if ![&s.based_on, &s.next, &s.link].into_iter().any(gone) {
                continue;
            }
            let Some((_, mut el)) = style_markup(&self.doc, &s.id) else { continue };
            if gone(&s.based_on) {
                let bases = styles.chain(s.based_on.as_deref().unwrap_or_default());
                match bases.into_iter().rev().find(|b| !ids.contains(&b.id.as_str())) {
                    Some(b) => place(&mut el, value("basedOn", &b.id)),
                    None => el.clear(ns::W, &["basedOn"]),
                }
            }
            for (name, _) in [("next", &s.next), ("link", &s.link)].into_iter().filter(|(_, v)| gone(v)) {
                el.clear(ns::W, &[name]);
            }
            self.change_style(&s.id, Some(el));
        }
        self.unlink_styles(&ids, &[]);
        for id in ids {
            self.change_style(id, None);
        }
        self.settle_pending();
        self.end_group();
        Ok(())
    }

    /// Changes a style, and the look of the one that's the same for text.
    fn change_style_and_link(&mut self, id: &str, el: Element) {
        let styles = word(&self.doc).map(|w| &w.styles);
        let link = styles.and_then(|s| s.get(id)).filter(|s| s.kind == StyleKind::Paragraph).and_then(|s| s.link.clone());
        let look = |el: &Element| el.child(ns::W, "rPr").cloned().unwrap_or_else(|| Element::new(ns::W, "rPr"));
        let (was, to) = (style_markup(&self.doc, id).map(|(_, el)| look(&el)), look(&el));
        self.change_style(id, Some(el));
        let Some((link, was)) = link.zip(was) else { return };
        if let Some((_, mut linked)) = style_markup(&self.doc, &link) {
            // Only what changed: the rest may be its own.
            if let Some(merged) = styles::merge(&was, &look(&linked), &to, true) {
                place(&mut linked, merged);
                self.change_style(&link, Some(linked));
            }
        }
    }

    /// Changes, adds or takes out one style, as a step in the undo history.
    pub(super) fn change_style(&mut self, id: &str, after: Option<Element>) {
        let (at, before) = style_markup(&self.doc, id).map_or((u32::MAX as usize, None), |(at, el)| (at, Some(el)));
        let after = after.map(plain);
        if styles::same(before.as_ref(), after.as_ref()) {
            return;
        }
        let step = StyleStep { id: id.to_string(), at, before, after };
        self.put_step(&step, false);
        let steps = vec![WStep::Style(Box::new(step))];
        if self.refuse_steps(&steps) {
            return;
        }
        self.shared_made(&steps);
        let here = (self.story, self.sel.clone());
        self.history.record(steps, here.clone(), here, None);
    }

    /// Puts the selected paragraphs in a style that has taken over the formatting `d`, and takes that off
    /// them; with `only`, those in the style already.
    fn style_paragraphs(&mut self, id: &str, d: &Direct, said: &StyleLook, only: bool) {
        let looks = self.toggle_looks();
        let normal = word(&self.doc).and_then(|w| w.styles.default_of(StyleKind::Paragraph)).is_some_and(|s| s.id == id);
        let mut paras = self.selected_paras();
        for p in &mut paras {
            let own = p.props.style.as_deref();
            if only && own != Some(id) && !(own.is_none() && normal) {
                continue;
            }
            if !only {
                p.props.style = Some(id.to_string());
            }
            macro_rules! taken {
                ($($f:ident),*) => { $( if d.para.$f.is_some() && p.props.$f == d.para.$f { p.props.$f = None; } )* };
            }
            taken!(align, indent_start, indent_end, indent_first_line, space_before, space_after, line_spacing);
            take_markup(&mut p.origin, &["pPr"], &d.ppr);
            if let Some(m) = &mut p.mark {
                take_run(m, d, said, &|_| Vec::new());
            }
            take_markup(&mut p.origin, &["pPr", "rPr"], &d.rpr);
            let props = [p.props.clone()];
            for inline in &mut p.content {
                if let Inline::Text(r) = inline {
                    take_run(&mut r.props, d, said, &|r| looks(r, &props));
                    take_markup(&mut r.origin, &["rPr"], &d.rpr);
                }
            }
        }
        self.put_selected(paras);
        self.pending = None;
    }

    /// The same for the selected text.
    fn style_text(&mut self, id: &str, d: &Direct, said: &StyleLook) {
        let looks = self.toggle_looks();
        let mut lists = Vec::new();
        for p in self.selected_paras() {
            // What a caret types next, or what the text has.
            let mut formats: Vec<RunProps> = Vec::new();
            if self.sel.is_collapsed() {
                formats.push(self.pending.clone().unwrap_or_else(|| text::props_at(&p, self.sel.focus.offset)));
            }
            for r in p.runs().map(|r| &r.props).chain(p.mark.as_deref()).chain([&RunProps::default()]) {
                if !formats.contains(r) {
                    formats.push(r.clone());
                }
            }
            let kind = [p.props.clone()];
            let with = |was: RunProps| {
                let mut r = RunProps { style: Some(id.to_string()), ..was.clone() };
                take_run(&mut r, d, said, &|r| looks(r, &kind));
                (was, r)
            };
            lists.push(formats.into_iter().map(with).collect());
        }
        self.swap_formats(&lists);
        if !self.sel.is_collapsed() && !d.rpr.is_empty() {
            let sel = self.sel.clone();
            let root = self.blocks_mut(self.story);
            let splices = edit::change_runs(root, &sel, &|r| take_markup(&mut r.origin, &["rPr"], &d.rpr));
            self.record(splices, None, None);
        }
    }

    pub(super) fn selected_paras(&self) -> Vec<Paragraph> {
        let blocks = self.blocks(self.story);
        let (from, to) = self.sel.ordered();
        pos::paras_between(blocks, &from.path, &to.path).iter().filter_map(|path| pos::para(blocks, path)).cloned().collect()
    }

    fn paragraph(&self) -> Option<&Paragraph> {
        pos::para(self.blocks(self.story), &self.sel.start().path)
    }

    /// The run the selection starts with.
    fn first_run(&self) -> Option<&Run> {
        let at = self.sel.start();
        let p = self.paragraph()?;
        let typed = self.sel.is_collapsed();
        let flat = text::flat(p);
        p.content.iter().zip(&flat.spans).find_map(|(inline, (_, end))| match inline {
            Inline::Text(r) if *end > at.offset || (typed && *end == at.offset) => Some(r),
            _ => None,
        })
    }

    /// The style of the text the selection starts with.
    fn text_style(&self) -> Option<String> {
        let typed = self.pending.as_ref().or(self.first_run().map(|r| &r.props));
        typed.or(self.paragraph()?.mark.as_deref())?.style.clone()
    }

    /// Works out what's on of a run's toggles in paragraphs, by the styles as they're now.
    fn toggle_looks(&self) -> impl Fn(&RunProps, &[ParaProps]) -> Vec<[bool; 7]> + 'static {
        let styles = word(&self.doc).map(|w| w.styles.clone()).unwrap_or_default();
        move |r, paras| {
            let look = |p: &ParaProps| {
                let r = styles.resolve_run(p, r, None);
                let struck = r.strike.is_some_and(|s| s != Strike::None);
                let on = [r.bold, r.italic, r.bold_complex, r.italic_complex, r.caps, r.small_caps, Some(struck)];
                on.map(|v| v == Some(true))
            };
            paras.iter().map(look).collect()
        }
    }
}

fn value(name: &str, v: &str) -> Element {
    Element::new(ns::W, name).with_attr(ns::W, "val", v)
}

/// An id for a new style, made from its name as Word makes one.
pub(super) fn new_id(styles: &Styles, name: &str) -> String {
    let id: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).take(200).collect();
    let id = if id.is_empty() { "Style".to_string() } else { id };
    let free = |id: &String| styles.get(id).is_none() && styles::builtin(id).is_none();
    std::iter::once(id.clone()).chain((1..).map(|n| format!("{id}{n}"))).find(free).unwrap_or(id)
}

/// Takes off text what its style has taken over, or `said` something else about.
fn take_run(r: &mut RunProps, d: &Direct, said: &StyleLook, look: &dyn Fn(&RunProps) -> Vec<[bool; 7]>) {
    macro_rules! taken {
        ($($f:ident),*) => { $( if d.run.$f.is_some() && r.$f == d.run.$f { r.$f = None; } )* };
    }
    taken!(font, font_east_asian, font_complex, size, size_complex, underline, color, highlight, baseline, spacing);
    // On in both its paragraph's style and its own is off, so these go only where that changes nothing.
    let free = r.style.is_none();
    macro_rules! taken_alike {
        ($($f:ident $said:ident),*) => { $( if d.run.$f.is_some() && r.$f == d.run.$f {
            let was = if free || said.$said.is_some() { None } else { Some(look(r)) };
            let own = r.$f.take();
            if was.is_some_and(|was| look(r) != was) {
                r.$f = own;
            }
        } )* };
    }
    taken_alike!(bold bold, italic italic, bold_complex bold, italic_complex italic, strike strike, caps small_caps, small_caps small_caps);
}

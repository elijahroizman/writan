//! What's drawn on a slide or a master.

use std::fmt::Write;

use office_legacy::package::LARGEST_PART;
use office_legacy::xml::escape;

use crate::odf::draw::{self, Look, Placed};
use crate::odf::text::ink;
use crate::odf::{address, color, path, percent, Element, Styles};

use super::text::{Full, Setting};
use super::{class, is_dark, Deck, Part};

/// The place on a layout a shape fills: `p:ph`'s attributes, and how its text looks there by level.
pub struct Holder {
    pub tag: String,
    pub base: Vec<Full>,
}

/// A text box, or a shape that has text in it.
struct Body<'a> {
    text: Option<&'a Element>,
    /// Its text always wraps, as a frame's does.
    frame: bool,
}

impl<'a> Deck<'a> {
    /// The style a shape names: its family and name.
    fn style_of(e: &'a Element) -> (&'static str, Option<&'a str>) {
        match e.attr("presentation:style-name") {
            Some(name) => ("presentation", Some(name)),
            None => ("graphic", e.attr("draw:style-name")),
        }
    }

    fn look(styles: &Styles<'a>, e: &'a Element) -> Look<'a> {
        let (family, name) = Self::style_of(e);
        Look::of(styles, family, name, "style:graphic-properties").or(Look::of(styles, "graphic", None, "style:graphic-properties"))
    }

    /// How text in a shape of this style looks, by level, and its style's own list.
    pub fn levels(
        &self,
        styles: &Styles<'a>,
        family: &str,
        name: Option<&str>,
        paragraphs: Option<&str>,
    ) -> (Vec<Full>, Option<&'a Element>) {
        let chain = name.map(|n| styles.chain(family, n)).unwrap_or_default();
        let start = super::text::plain().with_all(styles.family_default("graphic"), &self.fonts);
        let more = paragraphs.map(|n| styles.chain("paragraph", n)).unwrap_or_default();
        let list = chain.iter().filter_map(|s| s.child("style:graphic-properties")).find_map(|g| g.child("text:list-style"));
        // Text by level has a style for each: `Default-outline1` to 9.
        let outline = chain.iter().enumerate().find_map(|(at, s)| Some((at, s.attr("style:name")?.strip_suffix("outline1")?)));
        let levels = match outline {
            Some((at, prefix)) => (1..=9)
                .map(|n| {
                    let level = styles.chain("presentation", &format!("{prefix}outline{n}"));
                    let level = if level.is_empty() { chain[at..].to_vec() } else { level };
                    let all = start.clone().with_all(level.into_iter().rev(), &self.fonts);
                    all.with_all(chain[..at].iter().rev().copied(), &self.fonts).with_all(more.iter().rev().copied(), &self.fonts)
                })
                .collect(),
            None => vec![start.with_all(chain.iter().rev().copied(), &self.fonts).with_all(more.iter().rev().copied(), &self.fonts)],
        };
        (levels, list)
    }

    pub fn shape(&mut self, part: &mut Part<'a>, e: &'a Element, holder: Option<&Holder>, out: &mut String) {
        if out.len() > LARGEST_PART {
            return;
        }
        match e.name.as_str() {
            "draw:a" => {
                let click = e.attr("xlink:href").map(|h| self.click(part, h)).unwrap_or_default();
                let outer = std::mem::replace(&mut part.click, click);
                e.elements().for_each(|e| self.shape(part, e, None, out));
                part.click = outer;
            }
            "draw:g" => self.group(part, e, out),
            "draw:frame" => self.frame(part, e, holder, out),
            "draw:rect"
            | "draw:ellipse"
            | "draw:circle"
            | "draw:line"
            | "draw:polygon"
            | "draw:polyline"
            | "draw:path"
            | "draw:regular-polygon"
            | "draw:connector"
            | "draw:custom-shape"
            | "draw:caption"
            | "draw:measure" => {
                self.drawn(part, e, Placed::of(e), Body { text: Some(e), frame: false }, holder, out);
            }
            _ => {}
        }
    }

    fn frame(&mut self, part: &mut Part<'a>, e: &'a Element, holder: Option<&Holder>, out: &mut String) {
        let mut at = Placed::of(e);
        if let Some(text) = e.child("draw:text-box") {
            if at.h == 0.0 {
                at.h = text.attr("fo:min-height").and_then(crate::odf::emu).unwrap_or(0) as f64;
            }
            return self.drawn(part, e, at, Body { text: Some(text), frame: true }, holder, out);
        }
        if let Some(table) = e.child("table:table") {
            return self.table(part, e, table, &at, out);
        }
        if let Some(picture) = self.media.best(e.all("draw:image")) {
            if at.w == 0.0 || at.h == 0.0 {
                let Some((w, h)) = picture.size else { return };
                (at.w, at.h) = (w * 12_700.0, h * 12_700.0);
            }
            let styles = part.styles.clone();
            let look = Self::look(&styles, e);
            let mirror = look.get("style:mirror").unwrap_or("none");
            at.flip = (at.flip.0 ^ mirror.contains("horizontal"), at.flip.1 ^ mirror.contains("vertical"));
            let [l, t, r, b] = draw::crop(look.get("fo:clip"), picture.size);
            let fill = draw::fill(&look, &styles, &mut self.media, (at.w, at.h), "none").unwrap_or_default();
            out.push_str("<p:pic><p:nvPicPr>");
            self.name(part, e, "Picture", out);
            _ = write!(
                out,
                "<p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"media/{}\">{}</a:blip>\
                 <a:srcRect l=\"{l}\" t=\"{t}\" r=\"{r}\" b=\"{b}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{}{}{fill}{}{}</p:spPr></p:pic>",
                picture.file,
                draw::recolored(&look),
                at.write("a:xfrm"),
                path::preset("rect"),
                draw::line(&look, &styles, "none").unwrap_or_default(),
                draw::shadow(&look)
            );
            return;
        }
        // An empty place. A picture that's in another file is left out.
        if holder.is_some() {
            self.drawn(part, e, at, Body { text: None, frame: true }, holder, out);
        }
    }

    /// `p:cNvPr`: the shape's number, name, description, and what clicking it does.
    pub fn name(&mut self, part: &mut Part<'a>, e: &'a Element, kind: &str, out: &mut String) {
        let known = e.attr("draw:id").or_else(|| e.attr("xml:id")).and_then(|id| part.ids.remove(id));
        let id = known.unwrap_or_else(|| part.next_id());
        // Connectors after it still name it.
        if let Some(name) = e.attr("draw:id").or_else(|| e.attr("xml:id")) {
            part.ids.insert(name, id);
        }
        let name = e.attr("draw:name").filter(|n| !n.is_empty()).map_or(format!("{kind} {}", id - 1), str::to_string);
        _ = write!(out, "<p:cNvPr id=\"{id}\" name=\"{}\"", escape(&name));
        let text = |name: &str| e.child(name).map(|t| t.text()).filter(|t| !t.trim().is_empty());
        if let Some(text) = text("svg:desc").or_else(|| text("svg:title")) {
            _ = write!(out, " descr=\"{}\"", escape(&text));
        }
        let mut click = part.click.clone();
        let listener = e.child("office:event-listeners").and_then(|l| l.child("presentation:event-listener"));
        if let Some(l) = listener {
            let jump = |to: &str| format!("<a:hlinkClick r:id=\"\" action=\"ppaction://hlinkshowjump?jump={to}\"/>");
            click = match l.attr("presentation:action") {
                Some("next-page") => jump("nextslide"),
                Some("previous-page") => jump("previousslide"),
                Some("first-page") => jump("firstslide"),
                Some("last-page") => jump("lastslide"),
                Some("stop") => jump("endshow"),
                _ => l.attr("xlink:href").map(|h| self.click(part, h)).unwrap_or(click),
            };
        }
        if click.is_empty() {
            out.push_str("/>");
        } else {
            _ = write!(out, ">{click}</p:cNvPr>");
        }
    }

    fn click(&self, part: &mut Part<'a>, to: &str) -> String {
        link(&self.names, part.folder, &mut part.relations, to)
    }

    /// A shape with its outline, look and text.
    fn drawn(&mut self, part: &mut Part<'a>, e: &'a Element, at: Placed, body: Body<'a>, holder: Option<&Holder>, out: &mut String) {
        let styles = part.styles.clone();
        let mut look = Self::look(&styles, e);
        // A place whose style isn't based on its master's gets that all the same.
        let (family, name) = Self::style_of(e);
        let kind = match class(e) {
            "outline" => "outline1",
            other => other,
        };
        let above = format!("{}-{kind}", part.master);
        let above =
            Some(above.as_str()).filter(|n| holder.is_some() && !part.master.is_empty() && styles.style("presentation", n).is_some());
        let own = name.map(|n| styles.chain(family, n)).unwrap_or_default();
        let above = above.filter(|_| !own.iter().any(|s| s.attr("style:name").is_some_and(|n| n.ends_with(&format!("-{kind}")))));
        if above.is_some() {
            look = Look::of(&styles, family, name, "style:graphic-properties").or(Look::of(
                &styles,
                "presentation",
                above,
                "style:graphic-properties",
            ));
        }
        let line = draw::is_line(e);
        let usual = if body.frame { "none" } else { "solid" };
        let warp = draw::warp(e);
        let mut fill =
            if line { "<a:noFill/>".into() } else { draw::fill(&look, &styles, &mut self.media, (at.w, at.h), usual).unwrap_or_default() };
        let mut edge = draw::line(&look, &styles, usual).unwrap_or_default();
        let mut geometry = draw::outline(e, &look, &at);
        let has_text = body
            .text
            .is_some_and(|t| t.elements().any(|p| matches!(p.name.as_str(), "text:p" | "text:h" | "text:list") && !p.text().is_empty()));

        if line && !has_text && holder.is_none() && geometry.starts_with("<a:prstGeom") {
            out.push_str("<p:cxnSp><p:nvCxnSpPr>");
            self.name(part, e, "Connector", out);
            out.push_str("<p:cNvCxnSpPr>");
            for (tag, end) in [("stCxn", "start"), ("endCxn", "end")] {
                let id = e.attr(&format!("draw:{end}-shape")).and_then(|s| part.ids.get(s));
                let site = e.attr(&format!("draw:{end}-glue-point")).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                if let Some(id) = id {
                    // A shape's own points come after the four that all have.
                    _ = write!(out, "<a:{tag} id=\"{id}\" idx=\"{}\"/>", if site < 4 { site } else { (site - 4).min(3) });
                }
            }
            _ = write!(
                out,
                "</p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr>{}{geometry}{edge}{}</p:spPr></p:cxnSp>",
                at.write("a:xfrm"),
                draw::shadow(&look)
            );
            return;
        }

        let shadow = draw::shadow(&look);
        let (mut now, mut list) = self.levels(&styles, family, name, e.attr("draw:text-style-name"));
        if above.is_some() {
            let more = e.attr("draw:text-style-name").map(|n| styles.chain("paragraph", n)).unwrap_or_default();
            let (levels, theirs) = self.levels(&styles, "presentation", above, None);
            now = levels.into_iter().map(|l| l.with_all(more.iter().chain(&own).rev().copied(), &self.fonts)).collect();
            list = list.or(theirs);
        }
        if matches!(look.get("style:writing-mode"), Some("rl-tb" | "rl")) {
            now.iter_mut().for_each(|l| l.para.rtl = Some(true));
        }
        if warp.is_some() {
            // The letters have the shape's fill, and there's nothing else.
            let color = look.get("draw:fill-color").and_then(ink);
            now.iter_mut().for_each(|l| l.chars.color = color.or(l.chars.color));
            (fill, edge) = ("<a:noFill/>".into(), "<a:ln><a:noFill/></a:ln>".into());
            geometry = path::preset("rect");
        }
        let kind = if body.frame { "Text" } else { "Shape" };
        out.push_str("<p:sp><p:nvSpPr>");
        self.name(part, e, kind, out);
        match holder {
            Some(h) => _ = write!(out, "<p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph {}/></p:nvPr></p:nvSpPr>", h.tag),
            None if body.frame => out.push_str("<p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr>"),
            None => out.push_str("<p:cNvSpPr/><p:nvPr/></p:nvSpPr>"),
        }
        _ = write!(out, "<p:spPr>{}{geometry}{fill}{edge}{shadow}</p:spPr>", at.write("a:xfrm"));
        if !has_text && holder.is_none() {
            out.push_str("</p:sp>");
            return;
        }

        let behind = match look.get("draw:fill").unwrap_or(usual) {
            "solid" => {
                look.get("draw:fill-color").and_then(color).filter(|_| look.get("draw:opacity").and_then(percent).unwrap_or(100.0) > 50.0)
            }
            _ => None,
        };
        let dark = if warp.is_some() { false } else { behind.map_or(part.dark, is_dark) };
        let (mut attrs, mut inner) = draw::body(&look);
        if body.frame && !look.is("draw:auto-grow-width", "true") || !body.frame && e.name != "draw:custom-shape" {
            attrs = attrs.replace("wrap=\"none\"", "wrap=\"square\"");
        }
        let mode = [family, "graphic"]
            .iter()
            .zip([name, None])
            .find_map(|(f, n)| Look::of(&styles, f, n, "style:paragraph-properties").get("style:writing-mode"));
        if !attrs.starts_with("vert=") {
            let turn = [draw::vertical(mode), draw::text_turn(e)].into_iter().find(|v| !v.is_empty()).unwrap_or("");
            attrs.insert_str(0, turn);
        }
        // Text turns with a shape that's upside down, but not here.
        if at.flip.1 {
            attrs.insert_str(0, "rot=\"10800000\" ");
        }
        let base = match holder {
            Some(h) if h.base.is_empty() => vec![Full::default()],
            Some(h) => h.base.clone(),
            None => vec![self.other.clone()],
        };
        let mut text = String::new();
        let sides = look.sides("fo:padding").map(|p| p.and_then(crate::odf::emu).unwrap_or(0) as f64);
        let shrunk = {
            let (names, folder, relations) = (&self.names, part.folder, &mut part.relations);
            let mut setting = Setting {
                styles: &styles,
                fonts: &self.fonts,
                fields: &part.fields,
                now,
                base,
                list,
                dark,
                link: &mut |to| link(names, folder, relations, to),
                measured: Vec::new(),
                guid: part.guid,
            };
            match body.text {
                Some(t) => setting.write(&mut text, t),
                None => text.push_str("<a:p/>"),
            }
            part.guid = setting.guid;
            let room = |side: f64, a: f64, b: f64| ((side - a - b) / 635.0).clamp(0.0, 1e6) as i32;
            setting.shrink(room(at.w, sides[1], sides[3]), room(at.h, sides[0], sides[2]))
        };
        if let Some(share) = shrunk.filter(|_| inner == "<a:normAutofit/>") {
            inner = format!("<a:normAutofit fontScale=\"{}\"/>", share * 1000);
        }
        _ = write!(out, "<p:txBody><a:bodyPr {attrs}>{}{inner}</a:bodyPr><a:lstStyle/>{text}</p:txBody></p:sp>", warp.unwrap_or_default());
    }

    fn group(&mut self, part: &mut Part<'a>, e: &'a Element, out: &mut String) {
        let mut all = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        bounds(e, &mut all);
        let [l, t, r, b] = all;
        if r < l || b < t || part.groups >= draw::DEEPEST_GROUP {
            return;
        }
        let (mut head, mut inside) = (String::new(), String::new());
        self.name(part, e, "Group", &mut head);
        let click = std::mem::take(&mut part.click);
        part.groups += 1;
        e.elements().for_each(|e| self.shape(part, e, None, &mut inside));
        part.groups -= 1;
        part.click = click;
        if inside.is_empty() {
            return;
        }
        let (w, h) = ((r - l).max(1.0), (b - t).max(1.0));
        _ = write!(
            out,
            "<p:grpSp><p:nvGrpSpPr>{head}<p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"{l:.0}\" y=\"{t:.0}\"/><a:ext cx=\"{w:.0}\" cy=\"{h:.0}\"/>\
             <a:chOff x=\"{l:.0}\" y=\"{t:.0}\"/><a:chExt cx=\"{w:.0}\" cy=\"{h:.0}\"/></a:xfrm></p:grpSpPr>{inside}</p:grpSp>"
        );
    }
}

/// The box around everything in a group.
fn bounds(e: &Element, all: &mut [f64; 4]) {
    for e in e.elements() {
        match e.name.as_str() {
            "draw:g" | "draw:a" => bounds(e, all),
            name if name.starts_with("draw:") && name != "draw:glue-point" => {
                let b = Placed::of(e).bounds();
                *all = [all[0].min(b[0]), all[1].min(b[1]), all[2].max(b[2]), all[3].max(b[3])];
            }
            _ => {}
        }
    }
}

/// `a:hlinkClick` to an address, or to a slide by its name.
pub fn link(
    names: &std::collections::HashMap<&str, usize>,
    folder: &str,
    relations: &mut office_legacy::package::Relations,
    to: &str,
) -> String {
    let to = to.trim();
    if let Some(name) = to.strip_prefix('#') {
        let name = crate::odf::percent_decoded(name);
        // By its name, or the one LibreOffice shows for a slide without.
        let numbered =
            || name.strip_prefix("Slide ")?.parse().ok().filter(|n| (1..=names.values().copied().max().unwrap_or(0)).contains(n));
        let Some(n) = names.get(name.as_str()).copied().or_else(numbered) else { return String::new() };
        let id = relations.to("slide", &format!("{folder}slide{n}.xml"));
        return format!("<a:hlinkClick r:id=\"{id}\" action=\"ppaction://hlinksldjump\"/>");
    }
    if to.is_empty() {
        return String::new();
    }
    format!("<a:hlinkClick r:id=\"{}\"/>", relations.web(&address(to)))
}

//! Tables on slides. A cell's look is its own style's, on top of the one the table's template has for
//! where it is.

use std::fmt::Write;

use crate::odf::draw::{self, Look, Placed};
use crate::odf::text::border;
use crate::odf::{color, emu, Element, Styles};
use crate::word::model::Ink;

use super::text::{Full, Setting};
use super::{is_dark, Deck, Part};

const MOST_COLUMNS: usize = 1000;
const MOST_CELLS: usize = 100_000;

fn count(e: &Element, name: &str) -> usize {
    e.attr(name).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).max(1)
}

fn rows<'a>(e: &'a Element, out: &mut Vec<&'a Element>) {
    for r in e.elements() {
        match r.name.as_str() {
            "table:table-row" => (0..count(r, "table:number-rows-repeated").min(1000)).for_each(|_| out.push(r)),
            "table:table-header-rows" | "table:table-rows" | "table:table-row-group" => rows(r, out),
            _ => {}
        }
    }
}

fn columns<'a>(e: &'a Element, out: &mut Vec<&'a Element>) {
    for c in e.elements() {
        match c.name.as_str() {
            "table:table-column" => (0..count(c, "table:number-columns-repeated").min(MOST_COLUMNS)).for_each(|_| out.push(c)),
            "table:table-columns" | "table:table-header-columns" | "table:table-column-group" => columns(c, out),
            _ => {}
        }
    }
}

struct Slot<'a> {
    cell: Option<&'a Element>,
    /// Covered by the one to the left, or above.
    left: bool,
    above: bool,
}

impl<'a> Deck<'a> {
    pub fn table(&mut self, part: &mut Part<'a>, frame: &'a Element, e: &'a Element, at: &Placed, out: &mut String) {
        let styles = part.styles.clone();
        let (mut across, mut down) = (Vec::new(), Vec::new());
        columns(e, &mut across);
        rows(e, &mut down);
        across.truncate(MOST_COLUMNS);
        down.truncate(MOST_CELLS / across.len().max(1));
        if across.is_empty() || down.is_empty() {
            return;
        }
        let side = |family: &str, group: &str, e: &Element, names: [&str; 2]| {
            let props = e.attr("table:style-name").and_then(|n| styles.style(family, n)).and_then(|s| s.child(group));
            names.iter().find_map(|n| emu(props?.attr(n)?)).filter(|v| *v > 0)
        };
        let widths: Vec<i64> = across
            .iter()
            .map(|c| {
                side("table-column", "style:table-column-properties", c, ["style:column-width"; 2])
                    .unwrap_or((at.w / across.len() as f64) as i64)
            })
            .collect();
        let heights: Vec<i64> = down
            .iter()
            .map(|r| {
                side("table-row", "style:table-row-properties", r, ["style:row-height", "style:min-row-height"])
                    .unwrap_or((at.h / down.len() as f64) as i64)
            })
            .collect();

        let template = e.attr("table:template-name").and_then(|n| {
            let all = self.file.styles.child("office:styles")?.all("table:table-template");
            all.into_iter().find(|t| t.attr("table:name").or_else(|| t.attr("text:style-name")) == Some(n))
        });
        let uses = |what: &str| e.attr(&format!("table:use-{what}-styles")) == Some("true");
        let region = |row: usize, column: usize| -> Option<&'a str> {
            let banded = row.saturating_sub(uses("first-row") as usize);
            let places = [
                (uses("first-row") && row == 0, "table:first-row"),
                (uses("last-row") && row + 1 == down.len(), "table:last-row"),
                (uses("first-column") && column == 0, "table:first-column"),
                (uses("last-column") && column + 1 == across.len(), "table:last-column"),
                (uses("banding-rows") && banded % 2 == 0, "table:odd-rows"),
                (uses("banding-rows") && banded % 2 == 1, "table:even-rows"),
                (uses("banding-columns") && column % 2 == 0, "table:odd-columns"),
                (uses("banding-columns") && column % 2 == 1, "table:even-columns"),
                (true, "table:body"),
            ];
            places.iter().filter(|p| p.0).find_map(|p| template?.child(p.1)?.attr("table:style-name"))
        };

        // Which cells the merged ones cover.
        let mut slots: Vec<Vec<Slot>> = down
            .iter()
            .map(|r| {
                let mut row: Vec<Slot> = Vec::new();
                for c in r.elements() {
                    let real = c.name == "table:table-cell";
                    if real || c.name == "table:covered-table-cell" {
                        for _ in 0..count(c, "table:number-columns-repeated").min(across.len() - row.len()) {
                            row.push(Slot { cell: real.then_some(c), left: false, above: false });
                        }
                    }
                }
                row.resize_with(across.len(), || Slot { cell: None, left: false, above: false });
                row
            })
            .collect();
        for row in 0..slots.len() {
            for column in 0..across.len() {
                let Some(c) = slots[row][column].cell.filter(|_| !slots[row][column].left && !slots[row][column].above) else { continue };
                let (wide, tall) = (count(c, "table:number-columns-spanned"), count(c, "table:number-rows-spanned"));
                if wide == 1 && tall == 1 {
                    continue;
                }
                for (y, r) in slots.iter_mut().enumerate().skip(row).take(tall) {
                    for (x, s) in r.iter_mut().enumerate().skip(column).take(wide) {
                        (s.left, s.above) = (x > column, y > row);
                    }
                }
            }
        }

        out.push_str("<p:graphicFrame><p:nvGraphicFramePr>");
        self.name(part, frame, "Table", out);
        let (w, h) = (widths.iter().sum::<i64>() as f64, heights.iter().sum::<i64>() as f64);
        _ = write!(
            out,
            "<p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>{}\
             <a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid>",
            Placed { w, h, turn: 0.0, flip: (false, false), ..*at }.write("p:xfrm")
        );
        widths.iter().for_each(|w| _ = write!(out, "<a:gridCol w=\"{w}\"/>"));
        out.push_str("</a:tblGrid>");
        for (y, row) in slots.iter().enumerate() {
            _ = write!(out, "<a:tr h=\"{}\">", heights[y]);
            for (x, slot) in row.iter().enumerate() {
                out.push_str("<a:tc");
                if let Some(c) = slot.cell.filter(|_| !slot.left && !slot.above) {
                    let (wide, tall) = (count(c, "table:number-columns-spanned"), count(c, "table:number-rows-spanned"));
                    for (name, n, most) in [("rowSpan", tall, slots.len() - y), ("gridSpan", wide, across.len() - x)] {
                        if n.min(most) > 1 {
                            _ = write!(out, " {name}=\"{}\"", n.min(most));
                        }
                    }
                } else {
                    out.push_str(if slot.left { " hMerge=\"1\"" } else { "" });
                    out.push_str(if slot.above { " vMerge=\"1\"" } else { "" });
                }
                out.push('>');
                let own = slot
                    .cell
                    .and_then(|c| c.attr("table:style-name"))
                    .or_else(|| down[y].attr("table:default-cell-style-name"))
                    .or_else(|| across[x].attr("table:default-cell-style-name"));
                self.cell(part, &styles, slot.cell, [own, region(y, x)], out);
                out.push_str("</a:tc>");
            }
            out.push_str("</a:tr>");
        }
        out.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
    }

    fn cell(&mut self, part: &mut Part<'a>, styles: &Styles<'a>, e: Option<&'a Element>, names: [Option<&str>; 2], out: &mut String) {
        // The cell's own style, then the template's.
        let look = |group: &str| {
            let [own, region] = names.map(|n| n.map(|n| Look::of(styles, "table-cell", Some(n), group)).unwrap_or_default());
            own.or(region)
        };
        let (shape, paper, lines) = (
            look("style:graphic-properties").or(look("loext:graphic-properties")),
            look("style:table-cell-properties"),
            look("style:paragraph-properties"),
        );
        let get = |name: &str| shape.get(name).or_else(|| paper.get(name));
        let mut full = super::text::plain().with_all(styles.family_default("graphic"), &self.fonts);
        full = full.with_all(styles.chain("graphic", "standard").into_iter().rev(), &self.fonts);
        for name in names.iter().rev().flatten() {
            full = full.with_all(styles.chain("table-cell", name).into_iter().rev(), &self.fonts);
        }
        let mut fill = draw::fill(&shape, styles, &mut self.media, (1e6, 4e5), "");
        let mut behind = shape.get("draw:fill-color").filter(|_| shape.is("draw:fill", "solid")).and_then(color);
        if fill.is_none() {
            behind = paper.get("fo:background-color").and_then(color);
            fill = behind.map(|c| draw::solid(c, 1.0));
        }
        let dark = behind.map_or(part.dark, is_dark);
        let mut text = String::new();
        {
            let (names, folder, relations) = (&self.names, part.folder, &mut part.relations);
            let mut setting = Setting {
                styles,
                fonts: &self.fonts,
                fields: &part.fields,
                now: vec![full],
                // PowerPoint has a table's text its own way, so all of it is said.
                base: vec![Full::default()],
                list: shape.child("text:list-style"),
                dark,
                link: &mut |to| super::shape::link(names, folder, relations, to),
                measured: Vec::new(),
                guid: part.guid,
            };
            match e {
                Some(e) => setting.write(&mut text, e),
                None => text.push_str("<a:p/>"),
            }
            part.guid = setting.guid;
        }
        let padding = shape.sides("fo:padding");
        let more = paper.sides("fo:padding");
        let side = |i: usize| padding[i].or(more[i]).and_then(emu).unwrap_or(0).clamp(0, 50_000_000);
        _ = write!(
            out,
            "<a:txBody><a:bodyPr/><a:lstStyle/>{text}</a:txBody><a:tcPr marL=\"{}\" marR=\"{}\" marT=\"{}\" marB=\"{}\"",
            side(1),
            side(3),
            side(0),
            side(2)
        );
        out.push_str(match get("draw:textarea-vertical-align").or(get("style:vertical-align")) {
            Some("middle") => " anchor=\"ctr\">",
            Some("bottom") => " anchor=\"b\">",
            _ => ">",
        });
        let (a, b) = (lines.sides("fo:border"), paper.sides("fo:border"));
        for (tag, i) in [("lnL", 1), ("lnR", 3), ("lnT", 0), ("lnB", 2)] {
            let Some(line) = a[i].or(b[i]).map(|v| border(v, None)) else { continue };
            if line.style == "nil" {
                _ = write!(out, "<a:{tag}><a:noFill/></a:{tag}>");
                continue;
            }
            let ink = if let Ink::Rgb(r, g, b) = line.color { [r, g, b] } else { [0; 3] };
            _ = write!(out, "<a:{tag} w=\"{}\">{}</a:{tag}>", line.size as i64 * 12_700 / 8, draw::solid(ink, 1.0));
        }
        out.push_str(fill.as_deref().unwrap_or("<a:noFill/>"));
        out.push_str("</a:tcPr>");
    }
}

//! A chart, which is a document of its own inside the sheet's.

use super::super::book::Font;
use super::super::chart::*;
use super::drawing::{fill, line};
use super::formula::{Names, Translator};
use super::{area_of, split_list};
use crate::odf::{color, emu, points, Element, Styles};

/// LibreOffice's colors for series that have none.
const COLORS: [[u8; 3]; 12] = [
    [0x00, 0x45, 0x86],
    [0xFF, 0x42, 0x0E],
    [0xFF, 0xD3, 0x20],
    [0x57, 0x9D, 0x1C],
    [0x7E, 0x00, 0x21],
    [0x83, 0xCA, 0xFF],
    [0x31, 0x40, 0x04],
    [0xAE, 0xCF, 0x00],
    [0x4B, 0x1F, 0x6F],
    [0xFF, 0x95, 0x0E],
    [0xC5, 0x00, 0x0B],
    [0x00, 0x84, 0xD1],
];

struct Reader<'a> {
    styles: Styles<'a>,
    names: &'a Names,
    /// The chart's own copy of its cells, by row.
    table: Vec<Vec<Option<Point>>>,
}

/// Reads the chart in an object's content.
pub fn read(part: &Element, names: &Names) -> Option<Chart> {
    let root = part.child("office:body")?.child("office:chart")?.child("chart:chart")?;
    let reader = Reader { styles: Styles::of_part(part), names, table: table(root) };
    reader.chart(root)
}

fn table(root: &Element) -> Vec<Vec<Option<Point>>> {
    let mut out = Vec::new();
    for t in root.all("table:table").take(1) {
        for (r, _) in super::lines(t, true).into_iter().take(MOST_POINTS) {
            let cells = r.all("table:table-cell").take(1024).map(|c| match c.attr("office:value").and_then(|v| v.parse::<f64>().ok()) {
                Some(v) => v.is_finite().then_some(Point::Number(v)),
                None => Some(super::plain_text(c)).filter(|t| !t.is_empty()).map(Point::Text),
            });
            out.push(cells.collect());
        }
    }
    out
}

fn kind_of(class: &str) -> Option<Kind> {
    Some(match class.rsplit(':').next()? {
        "bar" => Kind::Column,
        "line" => Kind::Line,
        "area" => Kind::Area,
        "circle" => Kind::Pie,
        "ring" => Kind::Doughnut,
        "scatter" => Kind::Scatter,
        "bubble" => Kind::Bubble,
        "radar" => Kind::Radar(false),
        "filled-radar" => Kind::Radar(true),
        "stock" => Kind::Stock,
        _ => return None,
    })
}

impl<'a> Reader<'a> {
    fn get(&self, e: &Element, group: &str, p: &str) -> Option<&'a str> {
        self.styles.property("chart", e.attr("chart:style-name")?, group, p)
    }

    fn chart_property(&self, e: &Element, p: &str) -> Option<&'a str> {
        self.get(e, "style:chart-properties", p)
    }

    fn is(&self, e: &Element, p: &str) -> bool {
        self.chart_property(e, p) == Some("true")
    }

    fn look(&self, e: &Element) -> Look {
        let get = |p: &str| self.get(e, "style:graphic-properties", p);
        Look { fill: fill(&get), line: line(&get) }
    }

    /// An axis's or a gridline's own line, which can have a color and not say it's a line.
    fn stroke(&self, e: &Element) -> Look {
        let get = |p: &str| match (p, self.get(e, "style:graphic-properties", p)) {
            ("draw:stroke", None) => self.get(e, "style:graphic-properties", "svg:stroke-color").map(|_| "solid"),
            (_, found) => found,
        };
        Look { fill: None, line: line(&get) }
    }

    fn letters(&self, e: &Element) -> Letters {
        let get = |p: &str| self.get(e, "style:text-properties", p);
        let family = get("fo:font-family").unwrap_or("Liberation Sans").trim_matches(['\'', '"']).to_string();
        let font = Font {
            name: family,
            size: (get("fo:font-size").and_then(points).unwrap_or(10.0) * 20.0).clamp(20.0, 8000.0) as u32,
            bold: get("fo:font-weight") == Some("bold"),
            italic: get("fo:font-style").is_some_and(|s| s != "normal"),
            ..Font::default()
        };
        let turn = self.chart_property(e, "style:rotation-angle").and_then(|a| a.trim_end_matches("deg").parse::<f64>().ok());
        let turn = turn.map(|t| t.rem_euclid(360.0) as i32).filter(|t| *t != 0).map(|t| if t > 180 { 360 - t } else { -t });
        Letters { font: Some((font, get("fo:color").and_then(color))), turn, stacked: false }
    }

    fn title(&self, e: &Element) -> Option<Title> {
        let lines: Vec<String> = e.all("text:p").map(|p| p.text()).collect();
        let text = lines.join("\n");
        if text.trim().is_empty() {
            return None;
        }
        Some(Title { text: vec![(text, Letters::default())], letters: self.letters(e), look: self.look(e), ..Title::default() })
    }

    fn chart(&self, root: &Element) -> Option<Chart> {
        let kind = root.attr("chart:class").and_then(kind_of)?;
        let plot = root.child("chart:plot-area")?;
        let mut out = Chart { look: self.look(root), blanks: "gap", ..Chart::default() };
        out.title = root.child("chart:title").and_then(|t| self.title(t));
        // Excel has no subtitles, so it's the title's second line.
        if let Some(sub) = root.child("chart:subtitle").and_then(|t| self.title(t)) {
            match &mut out.title {
                Some(t) => t.text.push((format!("\n{}", sub.plain()), sub.letters)),
                None => out.title = Some(sub),
            }
        }
        out.legend = root.child("chart:legend").map(|l| Legend {
            side: match l.attr("chart:legend-position") {
                Some("start") => "l",
                Some("top" | "top-start" | "top-end") => "t",
                Some("bottom" | "bottom-start" | "bottom-end") => "b",
                _ => "r",
            },
            look: self.look(l),
            letters: self.letters(l),
            ..Legend::default()
        });
        out.blanks = match self.chart_property(plot, "chart:treat-empty-cells") {
            Some("use-zero") => "zero",
            Some("ignore") => "span",
            _ => "gap",
        };
        out.all_cells = self.is(plot, "chart:include-hidden-cells");
        if let Some(wall) = plot.child("chart:wall") {
            out.plot = self.look(wall);
        }
        let solid = self.is(plot, "chart:three-dimensional");
        if solid {
            out.turned = Some(Turned { up: 15, around: 20, right_angles: true, perspective: 30, height: None, depth: 100 });
        }
        for a in plot.all("chart:axis") {
            out.axes.extend(self.axis(a, kind));
        }
        let sideways = self.is(plot, "chart:vertical");
        // Categories are kept with the axis they're on.
        let categories = plot.all("chart:axis").find_map(|a| a.child("chart:categories")?.attr("table:cell-range-address"));
        let mut lines_after = self.chart_property(plot, "chart:lines-used").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        let all: Vec<&Element> = plot.all("chart:series").take(256).collect();
        // The last so many series of a chart of columns are lines.
        let first_line = all.len().saturating_sub(std::mem::take(&mut lines_after));
        let mut column = 1;
        for (n, s) in all.iter().enumerate() {
            let own = s.attr("chart:class").and_then(kind_of).unwrap_or(kind);
            let own = match own {
                Kind::Column if sideways => Kind::Bar,
                Kind::Column if n >= first_line => Kind::Line,
                k => k,
            };
            let second = s.attr("chart:attached-axis").is_some_and(|a| a.starts_with("secondary"));
            let at = out.groups.iter().position(|g| g.kind == own && g.second == second).unwrap_or_else(|| {
                out.groups.push(self.group(plot, own, second, solid));
                out.groups.len() - 1
            });
            let series = self.series(s, n, own, categories, &mut column);
            out.groups[at].series.push(series);
        }
        out.groups.retain(|g| !g.series.is_empty());
        // Stock charts have three or four lines, and nothing else.
        for g in out.groups.iter_mut().filter(|g| g.kind == Kind::Stock) {
            if !(3..=4).contains(&g.series.len()) {
                g.kind = Kind::Line;
            }
            g.high_low = Some(Look::default());
        }
        (!out.groups.is_empty()).then_some(out)
    }

    fn group(&self, plot: &Element, kind: Kind, second: bool, solid: bool) -> Group {
        let number = |p: &str| self.chart_property(plot, p).and_then(|v| v.parse::<i32>().ok());
        let axis = plot.all("chart:axis").find(|a| a.attr("chart:dimension") == Some("y"));
        let on_axis = |p: &str| axis.and_then(|a| self.chart_property(a, p)).and_then(|v| v.parse::<i32>().ok());
        let stacks = matches!(kind, Kind::Column | Kind::Bar | Kind::Line | Kind::Area);
        Group {
            kind,
            second,
            stacked: if !stacks {
                0
            } else if self.is(plot, "chart:percentage") {
                2
            } else {
                self.is(plot, "chart:stacked") as u8
            },
            solid: solid && !matches!(kind, Kind::Doughnut | Kind::Scatter | Kind::Bubble | Kind::Radar(_) | Kind::Stock),
            deep: self.is(plot, "chart:deep"),
            gap: Some(on_axis("chart:gap-width").unwrap_or(100).clamp(0, 500) as u16),
            overlap: on_axis("chart:overlap").unwrap_or(0).clamp(-100, 100) as i16,
            vary: kind.is_round(),
            // From the top and to the right in Excel, and from the right and to the left here.
            first_angle: (90 - number("chart:angle-offset").unwrap_or(90)).rem_euclid(360) as u16,
            hole: 50,
            bubble_scale: 100,
            markers: true,
            ..Group::default()
        }
    }

    /// The points of a column of the chart's own table, and its heading.
    fn column(&self, n: usize) -> (Vec<(u32, Point)>, Option<String>) {
        let cell = |r: &Vec<Option<Point>>| r.get(n).cloned().flatten();
        let mut rows = self.table.iter();
        let head = match rows.next().and_then(cell) {
            Some(Point::Text(t)) => Some(t),
            _ => None,
        };
        (rows.enumerate().filter_map(|(i, r)| Some((i as u32, cell(r)?))).collect(), head)
    }

    fn place(&self, text: &str) -> Option<String> {
        let list: Option<Vec<String>> =
            split_list(text).into_iter().map(|p| Translator { names: self.names, shift: (0, 0) }.reference(p)).collect();
        let list = list.filter(|l| l.iter().all(|f| f.contains('!') && !f.contains("#REF!")))?;
        // Charts always have fixed places.
        let fixed: Option<Vec<String>> = list
            .iter()
            .map(|f| {
                let (_, a) = area_of(split_list(text).first()?, self.names)?;
                let sheet = f.rsplit_once('!')?.0;
                if list.len() > 1 {
                    return Some(f.clone());
                }
                let end = |row: u32, col: u32| format!("${}${}", super::super::book::Column(col), row + 1);
                Some(if a.is_cell() {
                    format!("{sheet}!{}", end(a.top, a.left))
                } else {
                    format!("{sheet}!{}:{}", end(a.top, a.left), end(a.bottom, a.right))
                })
            })
            .collect();
        let fixed = fixed?;
        Some(if fixed.len() > 1 { format!("({})", fixed.join(",")) } else { fixed.into_iter().next()? })
    }

    fn series(&self, s: &Element, n: usize, kind: Kind, categories: Option<&str>, column: &mut usize) -> Series {
        let mut out = Series { order: n as u32, ..Series::default() };
        let numbers = |points: Vec<(u32, Point)>| points.into_iter().filter(|p| matches!(p.1, Point::Number(_))).collect();
        // A scatter chart's x comes first in its table, and a bubble chart's y and x.
        let domains: Vec<&str> = s.all("chart:domain").filter_map(|d| d.attr("table:cell-range-address")).collect();
        let mut across = None;
        let mut data = |place: &str| {
            let (points, _) = self.column(*column);
            *column += 1;
            Data { formula: self.place(place), points: numbers(points), format: None }
        };
        let mut up = None;
        match (kind, &domains[..]) {
            (Kind::Bubble, [y, x, ..]) => {
                up = Some(data(y));
                across = Some(data(x));
            }
            (_, [x, ..]) => across = Some(data(x)),
            _ => {}
        }
        let (points, head) = self.column(*column);
        *column += 1;
        let values =
            Data { formula: s.attr("chart:values-cell-range-address").and_then(|a| self.place(a)), points: numbers(points), format: None };
        if kind == Kind::Bubble {
            (out.values, out.sizes) = (up.unwrap_or_default(), Some(values));
        } else {
            out.values = values;
        }
        let name = s.attr("chart:label-cell-address").and_then(|a| self.place(a));
        if name.is_some() || head.is_some() {
            out.name = Some(Data { formula: name, points: head.map(|h| (0, Point::Text(h))).into_iter().collect(), format: None });
        }
        out.categories = across.or_else(|| {
            let formula = categories.and_then(|c| self.place(c));
            let points = self.column(0).0;
            // Without any, the table counts them.
            (formula.is_some()).then_some(Data { formula, points, format: None })
        });
        let base = COLORS[n % COLORS.len()];
        let (look, marker) = self.painted(s, kind, base);
        (out.look, out.marker) = (look, marker);
        out.smooth = self.chart_property(s, "chart:interpolation").is_some_and(|i| i.contains("spline"));
        out.explosion = self.chart_property(s, "chart:pie-offset").and_then(|v| v.parse().ok()).unwrap_or(0);
        out.labels = self.labels(s, kind);
        let mut at = 0u32;
        for p in s.all("chart:data-point") {
            let count = p.attr("chart:repeated").and_then(|r| r.parse::<u32>().ok()).unwrap_or(1).max(1);
            if p.attr("chart:style-name").is_some() {
                for n in at..at.saturating_add(count.min(1000)) {
                    let base = if kind.is_round() { COLORS[n as usize % COLORS.len()] } else { base };
                    let (look, marker) = self.painted(p, kind, base);
                    let explosion = self.chart_property(p, "chart:pie-offset").and_then(|v| v.parse().ok()).unwrap_or(0);
                    out.points.push((n, Own { look, marker, explosion }));
                    if let Some(labels) = self.labels(p, kind) {
                        out.own_labels.push((n, Some(labels)));
                    }
                }
            }
            at = at.saturating_add(count);
            if at > 4000 {
                break;
            }
        }
        for t in s.all("chart:regression-curve") {
            let kind = match self.chart_property(t, "chart:regression-type") {
                Some("logarithmic") => "log",
                Some("exponential") => "exp",
                Some("power") => "power",
                Some("polynomial") => "poly",
                Some("moving-average") => "movingAvg",
                Some("none") => continue,
                _ => "linear",
            };
            let number = |p: &str| self.chart_property(t, p).and_then(|v| v.parse::<f64>().ok());
            let equation = t.child("chart:equation");
            out.trends.push(Trend {
                kind,
                n: number(if kind == "poly" { "chart:regression-max-degree" } else { "chart:regression-period" }).unwrap_or(2.0) as u8,
                forward: number("chart:regression-extrapolate-forward").unwrap_or(0.0),
                backward: number("chart:regression-extrapolate-backward").unwrap_or(0.0),
                equation: equation.is_some_and(|e| e.attr("chart:display-equation") != Some("false")),
                fit: equation.is_some_and(|e| e.attr("chart:display-r-square") == Some("true")),
                look: Look { fill: None, line: self.look(t).line },
                ..Trend::default()
            });
        }
        out
    }

    /// How a series or a point is painted, and its marks.
    fn painted(&self, e: &Element, kind: Kind, base: [u8; 3]) -> (Look, Option<Marker>) {
        let get = |p: &str| self.get(e, "style:graphic-properties", p);
        if !matches!(kind, Kind::Line | Kind::Scatter | Kind::Radar(false) | Kind::Stock) {
            let own = self.look(e);
            // A color without saying it's a fill is one.
            let paint = get("draw:fill-color").and_then(color).unwrap_or(base);
            return (
                Look { fill: Some(own.fill.unwrap_or_else(|| solid(paint))), line: Some(own.line.unwrap_or_else(|| NO_LINE.into())) },
                None,
            );
        }
        let paint = get("svg:stroke-color").and_then(color).unwrap_or(base);
        let width = get("svg:stroke-width").and_then(emu).filter(|w| *w > 0).unwrap_or(28_800).min(1_000_000) as u32;
        let hidden = get("draw:stroke") == Some("none");
        let dash = if get("draw:stroke") == Some("dash") { "dash" } else { "" };
        let look = Look { fill: None, line: Some(if hidden { NO_LINE.into() } else { super::super::chart::line(width, paint, dash) }) };
        let shape = match (self.chart_property(e, "chart:symbol-type"), self.chart_property(e, "chart:symbol-name")) {
            (Some("none") | None, _) => "none",
            (Some("automatic"), _) => "square",
            (_, Some("diamond")) => "diamond",
            (_, Some("circle")) => "circle",
            (_, Some("star" | "asterisk")) => "star",
            (_, Some("x")) => "x",
            (_, Some("plus")) => "plus",
            (_, Some("horizontal-bar" | "vertical-bar")) => "dash",
            (_, Some(name)) if name.starts_with("arrow") => "triangle",
            _ => "square",
        };
        let size = self.chart_property(e, "chart:symbol-width").and_then(points).unwrap_or(7.0) as u8;
        let inside = get("draw:fill-color").and_then(color).unwrap_or(paint);
        let marker = Marker { shape, size, look: Look { fill: Some(solid(inside)), line: Some(NO_LINE.into()) } };
        (look, Some(marker))
    }

    fn labels(&self, e: &Element, _: Kind) -> Option<Labels> {
        let number = self.chart_property(e, "chart:data-label-number").unwrap_or("none");
        let out = Labels {
            value: matches!(number, "value" | "value-and-percentage"),
            percent: matches!(number, "percentage" | "value-and-percentage"),
            category: self.is(e, "chart:data-label-text"),
            series: self.is(e, "chart:data-label-series"),
            key: self.is(e, "chart:data-label-symbol"),
            place: match self.chart_property(e, "chart:label-position") {
                Some("top") => Some("t"),
                Some("bottom") => Some("b"),
                Some("left") => Some("l"),
                Some("right") => Some("r"),
                Some("center") => Some("ctr"),
                Some("outside") => Some("outEnd"),
                Some("inside") => Some("inEnd"),
                Some("near-origin") => Some("inBase"),
                _ => None,
            },
            letters: self.letters(e),
            ..Labels::default()
        };
        out.shows().then_some(out)
    }

    fn axis(&self, a: &Element, kind: Kind) -> Option<Axis> {
        let first = match a.attr("chart:dimension")? {
            "x" => true,
            "y" => false,
            // Into the depth, which Excel can do without.
            _ => return None,
        };
        let number = |p: &str| self.chart_property(a, p).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
        let is = |p: &str| self.is(a, p);
        let grid = |class: &str| a.all("chart:grid").find(|g| g.attr("chart:class").unwrap_or("major") == class).map(|g| self.stroke(g));
        let ticks = |inside: bool, outside: bool| match (inside, outside) {
            (true, true) => "cross",
            (true, false) => "in",
            (false, true) => "out",
            _ => "none",
        };
        let major = number("chart:interval-major");
        Some(Axis {
            kind: if first && !kind.is_xy() { AxisKind::Category } else { AxisKind::Value },
            second: a.attr("chart:name").is_some_and(|n| n.starts_with("secondary")),
            hidden: self.chart_property(a, "chart:visible") == Some("false"),
            reversed: is("chart:reverse-direction"),
            log: is("chart:logarithmic"),
            min: number("chart:minimum"),
            max: number("chart:maximum"),
            major,
            minor: major.zip(number("chart:interval-minor-divisor")).map(|(m, d)| m / d).filter(|v| v.is_finite()),
            grid: grid("major"),
            minor_grid: grid("minor"),
            title: a.child("chart:title").and_then(|t| self.title(t)),
            ticks: ticks(is("chart:tick-marks-major-inner"), is("chart:tick-marks-major-outer")),
            minor_ticks: ticks(is("chart:tick-marks-minor-inner"), is("chart:tick-marks-minor-outer")),
            labels: if self.chart_property(a, "chart:display-label") == Some("false") {
                "none"
            } else {
                match self.chart_property(a, "chart:axis-label-position") {
                    Some("outside-start") => "low",
                    Some("outside-end") => "high",
                    _ => "nextTo",
                }
            },
            letters: self.letters(a),
            look: self.stroke(a),
            between: true,
            ..Axis::default()
        })
    }
}

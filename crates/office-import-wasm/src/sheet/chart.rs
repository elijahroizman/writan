//! A chart, whatever file it came from, written as DrawingML.

use std::fmt::Write;

use office_legacy::package::Relations;
use office_legacy::xml::escape;

use super::book::{Book, Cell, Font, Parts, Value};
use super::formula::place_of;
use super::write::{address, cut, fits, formula, number};

/// The most points of one series to keep with the chart. Its cells have them all.
pub const MOST_POINTS: usize = 32_000;
/// The most values to look up in cells, of all the charts in a file.
pub const ALL_POINTS: usize = 2_000_000;

/// How something is painted, as written: its fill and its line. `None` is however Excel likes.
#[derive(Clone, Default)]
pub struct Look {
    pub fill: Option<String>,
    pub line: Option<String>,
}

impl Look {
    fn write(&self, out: &mut String) {
        if self.fill.is_some() || self.line.is_some() {
            out.push_str("<c:spPr>");
            out.push_str(self.fill.as_deref().unwrap_or(""));
            out.push_str(self.line.as_deref().unwrap_or(""));
            out.push_str("</c:spPr>");
        }
    }
}

pub fn solid([r, g, b]: [u8; 3]) -> String {
    format!("<a:solidFill><a:srgbClr val=\"{r:02X}{g:02X}{b:02X}\"/></a:solidFill>")
}

/// A line this wide, in DrawingML's units.
pub fn line(width: u32, color: [u8; 3], dash: &str) -> String {
    let dash = if dash.is_empty() { String::new() } else { format!("<a:prstDash val=\"{dash}\"/>") };
    format!("<a:ln w=\"{}\">{}{dash}</a:ln>", width.min(20_116_800), solid(color))
}

pub const NO_FILL: &str = "<a:noFill/>";
pub const NO_LINE: &str = "<a:ln><a:noFill/></a:ln>";

/// Text on a chart: its font, its color and how far it's turned, in degrees to the right.
#[derive(Clone, Default)]
pub struct Letters {
    pub font: Option<(Font, Option<[u8; 3]>)>,
    pub turn: Option<i32>,
    /// Letters that stand on top of each other.
    pub stacked: bool,
}

impl Letters {
    fn props(&self, out: &mut String, tag: &str) {
        let Some((f, color)) = &self.font else {
            let _ = write!(out, "<a:{tag}/>");
            return;
        };
        let _ = write!(out, "<a:{tag} sz=\"{}\" b=\"{}\" i=\"{}\"", (f.size * 5).clamp(100, 400_000), f.bold as u8, f.italic as u8);
        match f.underline {
            0 => {}
            2 | 0x22 => out.push_str(" u=\"dbl\""),
            _ => out.push_str(" u=\"sng\""),
        }
        if f.strike {
            out.push_str(" strike=\"sngStrike\"");
        }
        out.push('>');
        if let Some(c) = color {
            out.push_str(&solid(*c));
        }
        let face = escape(cut(&f.name, 31)).into_owned();
        let _ = write!(out, "<a:latin typeface=\"{face}\"/><a:ea typeface=\"{face}\"/><a:cs typeface=\"{face}\"/></a:{tag}>");
    }

    fn body(&self, out: &mut String) {
        out.push_str("<a:bodyPr");
        if let Some(turn) = self.turn {
            let _ = write!(out, " rot=\"{}\"", turn.clamp(-90, 90) * 60_000);
        }
        out.push_str(if self.stacked {
            " vert=\"wordArtVert\"/>"
        } else if self.turn.is_some() {
            " vert=\"horz\"/>"
        } else {
            "/>"
        });
    }

    fn write(&self, out: &mut String) {
        if self.font.is_none() && self.turn.is_none() && !self.stacked {
            return;
        }
        out.push_str("<c:txPr>");
        self.body(out);
        out.push_str("<a:lstStyle/><a:p><a:pPr>");
        self.props(out, "defRPr");
        out.push_str("</a:pPr><a:endParaRPr lang=\"en-US\"/></a:p></c:txPr>");
    }
}

#[derive(Clone, Debug)]
pub enum Point {
    Number(f64),
    Text(String),
}

/// Values from cells, and what they were.
#[derive(Clone, Default)]
pub struct Data {
    pub formula: Option<String>,
    pub points: Vec<(u32, Point)>,
    pub format: Option<String>,
}

impl Data {
    fn fill_in(&mut self, book: &Book, room: &mut usize) {
        // The first of several areas says enough.
        let first = self.formula.as_deref().and_then(|f| f.trim_start_matches('(').split(',').next());
        let Some((sheet, area)) = first.and_then(place_of) else { return };
        let Some(sheet) = book.sheets.iter().find(|s| s.name == sheet) else { return };
        let cell = |row: u32, col: u32| {
            let cells = &sheet.rows.get(&row)?.cells;
            cells.binary_search_by_key(&col, |c| c.col).ok().map(|at| &cells[at])
        };
        if self.format.is_none() {
            let style = cell(area.top, area.left).and_then(|c| book.styles.cells.list.get(c.style as usize));
            self.format = style.map(|x| book.styles.code(x.format)).filter(|c| *c != "General").map(str::to_string);
        }
        if !self.points.is_empty() {
            return;
        }
        let places = (area.top..=area.bottom).flat_map(|row| (area.left..=area.right).map(move |col| (row, col)));
        for (n, (row, col)) in places.take(MOST_POINTS).enumerate() {
            let Some(left) = room.checked_sub(1) else { return };
            *room = left;
            let point = match cell(row, col) {
                Some(Cell { value: Value::Number(v), .. }) => Point::Number(*v),
                Some(Cell { value: Value::Shared(t), .. }) => match book.texts.list.get(*t as usize) {
                    Some(t) => Point::Text(t.string()),
                    None => continue,
                },
                Some(Cell { value: Value::Text(t), .. }) => Point::Text(t.to_string()),
                _ => continue,
            };
            self.points.push((n as u32, point));
        }
    }

    fn is_text(&self) -> bool {
        self.points.iter().any(|p| matches!(p.1, Point::Text(_)))
    }

    /// `tag` is `cat`, `val` and the like. Values are always numbers.
    fn write(&self, out: &mut String, tag: &str) {
        let numbers = matches!(tag, "val" | "yVal" | "bubbleSize" | "plus" | "minus");
        let text = !numbers && self.is_text();
        let kind = if text { "str" } else { "num" };
        let f = self.formula.as_deref().filter(|f| fits(f, 8192));
        if f.is_none() && self.points.is_empty() {
            return;
        }
        let _ = write!(out, "<c:{tag}>");
        let cache = match f {
            Some(f) => {
                let _ = write!(out, "<c:{kind}Ref><c:f>{}</c:f>", formula(f));
                "Cache"
            }
            None => "Lit",
        };
        if f.is_none() || !self.points.is_empty() {
            let _ = write!(out, "<c:{kind}{cache}>");
            if !text {
                let _ = write!(out, "<c:formatCode>{}</c:formatCode>", escape(self.format.as_deref().unwrap_or("General")));
            }
            let points = || self.points.iter().take(MOST_POINTS);
            let _ = write!(out, "<c:ptCount val=\"{}\"/>", points().map(|p| p.0 + 1).max().unwrap_or(0));
            for (n, p) in points() {
                let value = match p {
                    Point::Number(v) if v.is_finite() => {
                        let mut text = String::new();
                        number(&mut text, *v);
                        text
                    }
                    Point::Text(t) if text => escape(t).into_owned(),
                    _ => continue,
                };
                let _ = write!(out, "<c:pt idx=\"{n}\"><c:v>{value}</c:v></c:pt>");
            }
            let _ = write!(out, "</c:{kind}{cache}>");
        }
        if f.is_some() {
            let _ = write!(out, "</c:{kind}Ref>");
        }
        let _ = write!(out, "</c:{tag}>");
    }
}

/// Where something is, in shares of the chart: its left, top, width and height.
#[derive(Clone, Copy)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub size: Option<(f64, f64)>,
    /// Without what's around the plot area, its axes' labels.
    pub inner: bool,
}

fn layout(out: &mut String, place: &Option<Place>) {
    let Some(p) = place.filter(|p| [p.x, p.y].iter().all(|v| (0.0..1.0).contains(v))) else {
        return;
    };
    out.push_str("<c:layout><c:manualLayout>");
    if p.inner {
        out.push_str("<c:layoutTarget val=\"inner\"/>");
    }
    out.push_str("<c:xMode val=\"edge\"/><c:yMode val=\"edge\"/>");
    let _ = write!(out, "<c:x val=\"{:.5}\"/><c:y val=\"{:.5}\"/>", p.x, p.y);
    if let Some((w, h)) = p.size.filter(|(w, h)| *w > 0.0 && *h > 0.0) {
        let _ = write!(out, "<c:w val=\"{:.5}\"/><c:h val=\"{:.5}\"/>", w.min(1.0 - p.x), h.min(1.0 - p.y));
    }
    out.push_str("</c:manualLayout></c:layout>");
}

#[derive(Clone, Default)]
pub struct Title {
    /// Its text in pieces, or the cell that has it.
    pub text: Vec<(String, Letters)>,
    pub formula: Option<String>,
    pub letters: Letters,
    pub look: Look,
    pub place: Option<Place>,
}

impl Title {
    pub fn plain(&self) -> String {
        self.text.iter().map(|t| t.0.as_str()).collect()
    }

    fn write(&self, out: &mut String) {
        out.push_str("<c:title>");
        self.text(out);
        layout(out, &self.place);
        out.push_str("<c:overlay val=\"0\"/>");
        self.look.write(out);
        if self.formula.is_some() {
            self.letters.write(out);
        }
        out.push_str("</c:title>");
    }

    fn text(&self, out: &mut String) {
        out.push_str("<c:tx>");
        if let Some(f) = &self.formula {
            let _ = write!(out, "<c:strRef><c:f>{}</c:f><c:strCache><c:ptCount val=\"1\"/>", formula(f));
            let _ = write!(out, "<c:pt idx=\"0\"><c:v>{}</c:v></c:pt></c:strCache></c:strRef></c:tx>", escape(&self.plain()));
            return;
        }
        out.push_str("<c:rich>");
        self.letters.body(out);
        out.push_str("<a:lstStyle/><a:p><a:pPr>");
        self.letters.props(out, "defRPr");
        out.push_str("</a:pPr>");
        for (text, letters) in &self.text {
            for (n, line) in text.split(['\n', '\r']).enumerate() {
                if n > 0 {
                    out.push_str("</a:p><a:p>");
                }
                if !line.is_empty() {
                    out.push_str("<a:r>");
                    if letters.font.is_some() { letters } else { &self.letters }.props(out, "rPr");
                    let _ = write!(out, "<a:t>{}</a:t></a:r>", escape(line));
                }
            }
        }
        out.push_str("</a:p></c:rich></c:tx>");
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Kind {
    #[default]
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Doughnut,
    /// A pie whose smallest slices are another (`true`: a bar) beside it.
    OfPie(bool),
    Scatter,
    Bubble,
    /// Filled or not.
    Radar(bool),
    /// Colored or only lines.
    Surface(bool),
    Stock,
}

impl Kind {
    pub fn is_round(self) -> bool {
        matches!(self, Kind::Pie | Kind::Doughnut | Kind::OfPie(_))
    }

    /// Both its axes have numbers.
    pub fn is_xy(self) -> bool {
        matches!(self, Kind::Scatter | Kind::Bubble)
    }
}

/// One of a line's marks: its shape, its size and how it's painted.
#[derive(Clone, Default)]
pub struct Marker {
    pub shape: &'static str,
    pub size: u8,
    pub look: Look,
}

impl Marker {
    fn write(&self, out: &mut String) {
        let _ = write!(out, "<c:marker><c:symbol val=\"{}\"/>", self.shape);
        if self.shape != "none" {
            let _ = write!(out, "<c:size val=\"{}\"/>", self.size.clamp(2, 72));
            self.look.write(out);
        }
        out.push_str("</c:marker>");
    }
}

#[derive(Clone, Default)]
pub struct Labels {
    pub value: bool,
    pub category: bool,
    pub series: bool,
    pub percent: bool,
    pub size: bool,
    pub key: bool,
    /// `outEnd`, `ctr`…
    pub place: Option<&'static str>,
    pub format: Option<String>,
    pub separator: Option<String>,
    pub letters: Letters,
    pub look: Look,
    /// Text someone typed instead.
    pub text: Option<Title>,
}

impl Labels {
    pub fn shows(&self) -> bool {
        self.value || self.category || self.series || self.percent || self.size
    }

    fn write(&self, out: &mut String, kind: Kind) {
        if let Some(text) = &self.text {
            text.text(out);
        }
        if let Some(f) = &self.format {
            let _ = write!(out, "<c:numFmt formatCode=\"{}\" sourceLinked=\"0\"/>", escape(f));
        }
        self.look.write(out);
        self.letters.write(out);
        // Excel calls a file corrupt over a place this kind of chart doesn't have.
        let places: &[&str] = match kind {
            Kind::Column | Kind::Bar => &["ctr", "inBase", "inEnd", "outEnd"],
            Kind::Pie | Kind::OfPie(_) => &["bestFit", "ctr", "inEnd", "outEnd"],
            Kind::Line | Kind::Scatter | Kind::Bubble | Kind::Stock => &["b", "ctr", "l", "r", "t"],
            _ => &[],
        };
        if let Some(place) = self.place.filter(|p| places.contains(p)) {
            let _ = write!(out, "<c:dLblPos val=\"{place}\"/>");
        }
        let shown = [
            ("LegendKey", self.key),
            ("Val", self.value),
            ("CatName", self.category),
            ("SerName", self.series),
            ("Percent", self.percent),
            ("BubbleSize", self.size),
        ];
        for (name, on) in shown {
            let _ = write!(out, "<c:show{name} val=\"{}\"/>", on as u8);
        }
        if let Some(s) = &self.separator {
            let _ = write!(out, "<c:separator>{}</c:separator>", escape(s));
        }
    }
}

/// How one point differs from its series.
#[derive(Clone, Default)]
pub struct Own {
    pub look: Look,
    pub marker: Option<Marker>,
    pub explosion: u16,
}

#[derive(Clone, Default)]
pub struct Trend {
    pub name: Option<String>,
    /// `linear`, `poly`…
    pub kind: &'static str,
    /// A polynomial's order, or how many points an average has.
    pub n: u8,
    pub forward: f64,
    pub backward: f64,
    pub intercept: Option<f64>,
    pub equation: bool,
    pub fit: bool,
    pub look: Look,
}

#[derive(Clone, Default)]
pub struct Errors {
    pub across: bool,
    /// `both`, `plus` or `minus`.
    pub sides: &'static str,
    /// `fixedVal`, `percentage`, `stdDev`, `stdErr` or `cust`.
    pub kind: &'static str,
    pub value: f64,
    pub custom: [Option<Data>; 2],
    pub no_caps: bool,
    pub look: Look,
}

#[derive(Clone, Default)]
pub struct Series {
    pub order: u32,
    pub name: Option<Data>,
    pub categories: Option<Data>,
    pub values: Data,
    pub sizes: Option<Data>,
    pub look: Look,
    pub marker: Option<Marker>,
    pub smooth: bool,
    pub explosion: u16,
    pub points: Vec<(u32, Own)>,
    pub labels: Option<Labels>,
    pub own_labels: Vec<(u32, Option<Labels>)>,
    pub trends: Vec<Trend>,
    pub errors: Vec<Errors>,
}

#[derive(Clone, Default)]
pub struct Group {
    pub kind: Kind,
    /// 1 on top of each other, 2 as shares of all.
    pub stacked: u8,
    pub solid: bool,
    /// Series stand behind each other, not side by side.
    pub deep: bool,
    pub gap: Option<u16>,
    pub overlap: i16,
    pub vary: bool,
    pub first_angle: u16,
    pub hole: u8,
    pub bubble_scale: u16,
    /// Bubbles' sizes are their widths, not their areas.
    pub by_width: bool,
    pub drop_lines: Option<Look>,
    pub high_low: Option<Look>,
    /// Boxes between the first and last line: how far apart, going up, and going down.
    pub boxes: Option<(u16, Look, Look)>,
    pub markers: bool,
    pub second: bool,
    pub series: Vec<Series>,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum AxisKind {
    #[default]
    Category,
    Date,
    Value,
    /// Into the depth of a 3-D chart.
    Series,
}

#[derive(Clone, Default)]
pub struct Axis {
    pub kind: AxisKind,
    pub second: bool,
    pub hidden: bool,
    pub reversed: bool,
    pub log: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub major: Option<f64>,
    pub minor: Option<f64>,
    pub grid: Option<Look>,
    pub minor_grid: Option<Look>,
    pub title: Option<Title>,
    /// A number format, if not the cells' own.
    pub format: Option<String>,
    /// The cells' own.
    pub linked: Option<String>,
    /// `none`, `in`, `out`, `cross`.
    pub ticks: &'static str,
    pub minor_ticks: &'static str,
    /// `none`, `low`, `high`, `nextTo`.
    pub labels: &'static str,
    pub letters: Letters,
    pub look: Look,
    /// Where the other axis crosses this one.
    pub crossed_at: Option<f64>,
    pub crossed_at_end: bool,
    /// Values are at the middle of categories, not at their edge.
    pub between: bool,
    pub label_skip: u16,
    pub tick_skip: u16,
}

#[derive(Clone, Default)]
pub struct Legend {
    /// `r`, `l`, `t`, `b` or `tr`.
    pub side: &'static str,
    pub place: Option<Place>,
    pub look: Look,
    pub letters: Letters,
    /// Entries that were taken out.
    pub hidden: Vec<u32>,
}

/// How a 3-D chart is turned.
#[derive(Clone, Default)]
pub struct Turned {
    pub up: i16,
    pub around: u16,
    pub right_angles: bool,
    pub perspective: u16,
    pub height: Option<u16>,
    pub depth: u16,
}

#[derive(Clone, Default)]
pub struct Chart {
    pub title: Option<Title>,
    pub groups: Vec<Group>,
    pub axes: Vec<Axis>,
    pub legend: Option<Legend>,
    pub look: Look,
    pub plot: Look,
    pub walls: Option<Look>,
    pub floor: Option<Look>,
    pub plot_place: Option<Place>,
    pub letters: Letters,
    pub turned: Option<Turned>,
    /// What an empty cell is: `gap`, `zero` or `span`.
    pub blanks: &'static str,
    pub all_cells: bool,
    pub rounded: bool,
    pub data_table: bool,
    pub from_1904: bool,
}

fn flag(out: &mut String, tag: &str, on: bool) {
    let _ = write!(out, "<c:{tag} val=\"{}\"/>", on as u8);
}

fn val(out: &mut String, tag: &str, v: f64) {
    let _ = write!(out, "<c:{tag} val=\"");
    number(out, v);
    out.push_str("\"/>");
}

impl Series {
    fn write(&self, out: &mut String, n: usize, g: &Group) {
        let kind = g.kind;
        let _ = write!(out, "<c:ser><c:idx val=\"{0}\"/><c:order val=\"{0}\"/>", n);
        if let Some(name) = &self.name {
            let text = match name.points.first() {
                Some((_, Point::Text(t))) => t.clone(),
                Some((_, Point::Number(v))) => v.to_string(),
                None => String::new(),
            };
            out.push_str("<c:tx>");
            match &name.formula {
                Some(f) => {
                    let _ = write!(out, "<c:strRef><c:f>{}</c:f>", formula(f));
                    let _ = write!(
                        out,
                        "<c:strCache><c:ptCount val=\"1\"/><c:pt idx=\"0\"><c:v>{}</c:v></c:pt></c:strCache></c:strRef>",
                        escape(&text)
                    );
                }
                None => _ = write!(out, "<c:v>{}</c:v>", escape(&text)),
            }
            out.push_str("</c:tx>");
        }
        self.look.write(out);
        let marked = matches!(kind, Kind::Line | Kind::Scatter | Kind::Radar(_) | Kind::Stock) && !g.solid;
        let bars = matches!(kind, Kind::Column | Kind::Bar);
        if bars || kind == Kind::Bubble {
            flag(out, "invertIfNegative", false);
        }
        if let Some(m) = self.marker.as_ref().filter(|_| marked) {
            m.write(out);
        }
        if kind.is_round() && self.explosion > 0 {
            let _ = write!(out, "<c:explosion val=\"{}\"/>", self.explosion.min(400));
        }
        if !matches!(kind, Kind::Surface(_)) {
            for (at, own) in &self.points {
                let _ = write!(out, "<c:dPt><c:idx val=\"{at}\"/>");
                if bars || kind == Kind::Bubble {
                    flag(out, "invertIfNegative", false);
                }
                if let Some(m) = own.marker.as_ref().filter(|_| marked) {
                    m.write(out);
                }
                flag(out, "bubble3D", false);
                if kind.is_round() && own.explosion > 0 {
                    let _ = write!(out, "<c:explosion val=\"{}\"/>", own.explosion.min(400));
                }
                own.look.write(out);
                out.push_str("</c:dPt>");
            }
            self.write_labels(out, kind);
        }
        if !kind.is_round() && !matches!(kind, Kind::Radar(_) | Kind::Surface(_)) && !g.solid {
            self.trends.iter().filter(|_| g.stacked == 0).for_each(|t| t.write(out));
            let most = if matches!(kind, Kind::Scatter | Kind::Bubble | Kind::Area) { 2 } else { 1 };
            // Bars and lines have only those along their values.
            self.errors.iter().filter(|e| kind.is_xy() || !e.across).take(most).for_each(|e| e.write(out, kind));
        }
        let (across, up) = if kind.is_xy() { ("xVal", "yVal") } else { ("cat", "val") };
        if let Some(c) = &self.categories {
            c.write(out, across);
        }
        self.values.write(out, up);
        if kind == Kind::Bubble {
            if let Some(s) = &self.sizes {
                s.write(out, "bubbleSize");
            }
            flag(out, "bubble3D", false);
        }
        if matches!(kind, Kind::Line | Kind::Scatter | Kind::Stock) {
            flag(out, "smooth", self.smooth);
        }
        out.push_str("</c:ser>");
    }

    fn write_labels(&self, out: &mut String, kind: Kind) {
        if self.labels.is_none() && self.own_labels.is_empty() {
            return;
        }
        out.push_str("<c:dLbls>");
        for (at, own) in &self.own_labels {
            let _ = write!(out, "<c:dLbl><c:idx val=\"{at}\"/>");
            match own.as_ref().filter(|o| o.shows() || o.text.is_some()) {
                Some(own) => own.write(out, kind),
                None => out.push_str("<c:delete val=\"1\"/>"),
            }
            out.push_str("</c:dLbl>");
        }
        self.labels.clone().unwrap_or_default().write(out, kind);
        if kind.is_round() {
            flag(out, "showLeaderLines", true);
        }
        out.push_str("</c:dLbls>");
    }
}

impl Trend {
    fn write(&self, out: &mut String) {
        out.push_str("<c:trendline>");
        if let Some(name) = self.name.as_deref().filter(|n| !n.is_empty()) {
            let _ = write!(out, "<c:name>{}</c:name>", escape(name));
        }
        self.look.write(out);
        let _ = write!(out, "<c:trendlineType val=\"{}\"/>", self.kind);
        match self.kind {
            "poly" => _ = write!(out, "<c:order val=\"{}\"/>", self.n.clamp(2, 6)),
            "movingAvg" => _ = write!(out, "<c:period val=\"{}\"/>", self.n.max(2)),
            _ => {}
        }
        for (tag, v) in [("forward", self.forward), ("backward", self.backward)] {
            if v > 0.0 && v.is_finite() {
                val(out, tag, v);
            }
        }
        if let Some(v) = self.intercept.filter(|v| v.is_finite()) {
            val(out, "intercept", v);
        }
        flag(out, "dispRSqr", self.fit);
        flag(out, "dispEq", self.equation);
        out.push_str("</c:trendline>");
    }
}

impl Errors {
    fn write(&self, out: &mut String, kind: Kind) {
        out.push_str("<c:errBars>");
        if kind.is_xy() {
            let _ = write!(out, "<c:errDir val=\"{}\"/>", if self.across { "x" } else { "y" });
        }
        let _ = write!(out, "<c:errBarType val=\"{}\"/><c:errValType val=\"{}\"/>", self.sides, self.kind);
        flag(out, "noEndCap", self.no_caps);
        if self.kind == "cust" {
            for (tag, data) in ["plus", "minus"].iter().zip(&self.custom) {
                if let Some(data) = data {
                    data.write(out, tag);
                }
            }
        } else if self.kind != "stdErr" && self.value.is_finite() {
            val(out, "val", self.value);
        }
        self.look.write(out);
        out.push_str("</c:errBars>");
    }
}

impl Group {
    fn write(&self, out: &mut String, next: &mut usize, axes: &str) {
        let grouping = |out: &mut String, plain: &str| {
            let name = [plain, "stacked", "percentStacked"][self.stacked.min(2) as usize];
            let _ = write!(out, "<c:grouping val=\"{name}\"/>");
        };
        let three = if self.solid { "3D" } else { "" };
        let tag = match self.kind {
            Kind::Column | Kind::Bar => format!("bar{three}Chart"),
            Kind::Line => format!("line{three}Chart"),
            Kind::Area => format!("area{three}Chart"),
            Kind::Pie => format!("pie{three}Chart"),
            Kind::Surface(_) => format!("surface{three}Chart"),
            Kind::Doughnut => "doughnutChart".into(),
            Kind::OfPie(_) => "ofPieChart".into(),
            Kind::Scatter => "scatterChart".into(),
            Kind::Bubble => "bubbleChart".into(),
            Kind::Radar(_) => "radarChart".into(),
            Kind::Stock => "stockChart".into(),
        };
        let _ = write!(out, "<c:{tag}>");
        match self.kind {
            Kind::Column | Kind::Bar => {
                let _ = write!(out, "<c:barDir val=\"{}\"/>", if self.kind == Kind::Bar { "bar" } else { "col" });
                grouping(out, if self.solid && self.deep { "standard" } else { "clustered" });
            }
            Kind::Line | Kind::Area => grouping(out, "standard"),
            Kind::Radar(filled) => {
                let _ = write!(out, "<c:radarStyle val=\"{}\"/>", if filled { "filled" } else { "marker" });
            }
            Kind::Scatter => out.push_str("<c:scatterStyle val=\"lineMarker\"/>"),
            Kind::OfPie(bar) => _ = write!(out, "<c:ofPieType val=\"{}\"/>", if bar { "bar" } else { "pie" }),
            Kind::Surface(filled) => flag(out, "wireframe", !filled),
            _ => {}
        }
        if !matches!(self.kind, Kind::Surface(_) | Kind::Stock) {
            flag(out, "varyColors", self.vary);
        }
        for s in &self.series {
            s.write(out, *next, self);
            *next += 1;
        }
        let line = |out: &mut String, tag: &str, look: &Option<Look>| {
            if let Some(look) = look {
                let _ = write!(out, "<c:{tag}>");
                look.write(out);
                let _ = write!(out, "</c:{tag}>");
            }
        };
        match self.kind {
            Kind::Column | Kind::Bar => {
                let _ = write!(out, "<c:gapWidth val=\"{}\"/>", self.gap.unwrap_or(150).min(500));
                let overlap = if self.stacked > 0 { 100 } else { self.overlap.clamp(-100, 100) };
                if overlap != 0 && !self.solid {
                    let _ = write!(out, "<c:overlap val=\"{overlap}\"/>");
                }
                if self.solid {
                    out.push_str("<c:shape val=\"box\"/>");
                }
            }
            Kind::Line | Kind::Stock | Kind::Area => {
                line(out, "dropLines", &self.drop_lines);
                if self.kind != Kind::Area && !self.solid {
                    line(out, "hiLowLines", &self.high_low);
                    if let Some((gap, up, down)) = &self.boxes {
                        let _ = write!(out, "<c:upDownBars><c:gapWidth val=\"{}\"/>", (*gap).min(500));
                        line(out, "upBars", &Some(up.clone()));
                        line(out, "downBars", &Some(down.clone()));
                        out.push_str("</c:upDownBars>");
                    }
                    if self.kind == Kind::Line {
                        flag(out, "marker", self.markers);
                    }
                }
            }
            Kind::Pie if !self.solid => _ = write!(out, "<c:firstSliceAng val=\"{}\"/>", self.first_angle % 360),
            Kind::Doughnut => {
                let _ =
                    write!(out, "<c:firstSliceAng val=\"{}\"/><c:holeSize val=\"{}\"/>", self.first_angle % 360, self.hole.clamp(10, 90));
            }
            Kind::OfPie(_) => _ = write!(out, "<c:gapWidth val=\"{}\"/>", self.gap.unwrap_or(100).min(500)),
            Kind::Bubble => {
                let _ = write!(out, "<c:bubbleScale val=\"{}\"/>", self.bubble_scale.clamp(1, 300));
                flag(out, "showNegBubbles", false);
                if self.by_width {
                    out.push_str("<c:sizeRepresents val=\"w\"/>");
                }
            }
            _ => {}
        }
        if !self.kind.is_round() {
            out.push_str(axes);
        }
        let _ = write!(out, "</c:{tag}>");
    }
}

/// An axis's number in the chart.
fn axis_id(kind: AxisKind, second: bool) -> u32 {
    let n = match kind {
        AxisKind::Category | AxisKind::Date => 1,
        AxisKind::Value => 2,
        AxisKind::Series => 3,
    };
    if second {
        n + 10
    } else {
        n
    }
}

impl Axis {
    /// `across` for the one that has the categories, or a scatter chart's first, and `crossed` the axis
    /// it crosses, which says where.
    fn write(&self, out: &mut String, across: bool, group: &Group, crossed: Option<&Axis>) {
        let numbers = group.kind.is_xy();
        let tag = match self.kind {
            _ if numbers => "valAx",
            AxisKind::Category => "catAx",
            AxisKind::Date => "dateAx",
            AxisKind::Value => "valAx",
            AxisKind::Series => "serAx",
        };
        let id = axis_id(
            if self.kind == AxisKind::Series {
                AxisKind::Series
            } else if across {
                AxisKind::Category
            } else {
                AxisKind::Value
            },
            self.second,
        );
        let _ = write!(out, "<c:{tag}><c:axId val=\"{id}\"/><c:scaling>");
        let is_value = tag == "valAx";
        if self.log && is_value {
            out.push_str("<c:logBase val=\"10\"/>");
        }
        let _ = write!(out, "<c:orientation val=\"{}\"/>", if self.reversed { "maxMin" } else { "minMax" });
        if is_value || tag == "dateAx" {
            let positive = |v: &f64| v.is_finite() && (!self.log || *v > 0.0);
            for (name, v) in [("max", self.max), ("min", self.min)] {
                if let Some(v) = v.filter(positive) {
                    val(out, name, v);
                }
            }
        }
        out.push_str("</c:scaling>");
        flag(out, "delete", self.hidden);
        // Sideways bars have their categories on the left.
        let flat = across != (group.kind == Kind::Bar);
        let opposite = crossed.is_some_and(|c| c.crossed_at_end != c.reversed);
        let side = match (flat, opposite) {
            (true, false) => "b",
            (true, true) => "t",
            (false, false) => "l",
            (false, true) => "r",
        };
        let _ = write!(out, "<c:axPos val=\"{side}\"/>");
        for (name, grid) in [("majorGridlines", &self.grid), ("minorGridlines", &self.minor_grid)] {
            if let Some(look) = grid {
                let _ = write!(out, "<c:{name}>");
                look.write(out);
                let _ = write!(out, "</c:{name}>");
            }
        }
        if let Some(title) = &self.title {
            title.write(out);
        }
        match &self.format {
            Some(f) => _ = write!(out, "<c:numFmt formatCode=\"{}\" sourceLinked=\"0\"/>", escape(f)),
            None => {
                let own = self.linked.as_deref().unwrap_or("General");
                let _ = write!(out, "<c:numFmt formatCode=\"{}\" sourceLinked=\"1\"/>", escape(own));
            }
        }
        let or = |v: &'static str, other: &'static str| if v.is_empty() { other } else { v };
        let _ = write!(
            out,
            "<c:majorTickMark val=\"{}\"/><c:minorTickMark val=\"{}\"/><c:tickLblPos val=\"{}\"/>",
            or(self.ticks, "out"),
            or(self.minor_ticks, "none"),
            or(self.labels, "nextTo")
        );
        self.look.write(out);
        self.letters.write(out);
        let other = if across || self.kind == AxisKind::Series { AxisKind::Value } else { AxisKind::Category };
        let _ = write!(out, "<c:crossAx val=\"{}\"/>", axis_id(other, self.second));
        match crossed {
            Some(c) if c.crossed_at_end => out.push_str("<c:crosses val=\"max\"/>"),
            Some(Axis { crossed_at: Some(v), .. }) if v.is_finite() => val(out, "crossesAt", *v),
            _ => out.push_str("<c:crosses val=\"autoZero\"/>"),
        }
        let step = |out: &mut String, tag: &str, v: Option<f64>| {
            if let Some(v) = v.filter(|v| v.is_finite() && *v > 0.0) {
                val(out, tag, v);
            }
        };
        match tag {
            "valAx" => {
                let between = !numbers && crossed.is_none_or(|c| c.between);
                let _ = write!(out, "<c:crossBetween val=\"{}\"/>", if between { "between" } else { "midCat" });
                step(out, "majorUnit", self.major);
                step(out, "minorUnit", self.minor);
            }
            "catAx" => {
                out.push_str("<c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/>");
                self.skips(out);
                out.push_str("<c:noMultiLvlLbl val=\"0\"/>");
            }
            "dateAx" => {
                out.push_str("<c:auto val=\"1\"/><c:lblOffset val=\"100\"/>");
            }
            _ => self.skips(out),
        }
        let _ = write!(out, "</c:{tag}>");
    }

    fn skips(&self, out: &mut String) {
        for (tag, n) in [("tickLblSkip", self.label_skip), ("tickMarkSkip", self.tick_skip)] {
            if n > 1 {
                let _ = write!(out, "<c:{tag} val=\"{n}\"/>");
            }
        }
    }
}

impl Chart {
    /// Keeps the chart to be written, and gives what a drawing calls it.
    pub fn keep(self, parts: &mut Parts) -> String {
        parts.charts.push(self);
        format!("../charts/chart{}.xml", parts.charts.len())
    }

    /// Adds what the chart's cells say and the chart doesn't: their number format, and their values.
    pub fn fill_in(&mut self, book: &Book, room: &mut usize) {
        for g in &mut self.groups {
            for s in &mut g.series {
                let own = [s.name.as_mut(), s.categories.as_mut(), Some(&mut s.values), s.sizes.as_mut()];
                own.into_iter().flatten().for_each(|d| d.fill_in(book, room));
            }
            let first = g.series.first();
            for a in self.axes.iter_mut().filter(|a| a.second == g.second && a.linked.is_none()) {
                a.linked = first.and_then(|s| match a.kind {
                    AxisKind::Value => s.values.format.clone(),
                    _ => s.categories.as_ref()?.format.clone(),
                });
            }
        }
    }

    pub fn xml(&self) -> String {
        let mut out = String::from(
            "<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">",
        );
        flag(&mut out, "date1904", self.from_1904);
        flag(&mut out, "roundedCorners", self.rounded);
        out.push_str("<c:chart>");
        if let Some(title) = &self.title {
            title.write(&mut out);
        }
        flag(&mut out, "autoTitleDeleted", self.title.is_none());
        if let Some(t) = &self.turned {
            out.push_str("<c:view3D>");
            let _ = write!(out, "<c:rotX val=\"{}\"/>", t.up.clamp(-90, 90));
            if let Some(h) = t.height {
                let _ = write!(out, "<c:hPercent val=\"{}\"/>", h.clamp(5, 500));
            }
            let _ = write!(out, "<c:rotY val=\"{}\"/><c:depthPercent val=\"{}\"/>", t.around % 361, t.depth.clamp(20, 2000));
            flag(&mut out, "rAngAx", t.right_angles);
            let _ = write!(out, "<c:perspective val=\"{}\"/></c:view3D>", t.perspective.min(240));
            for (tag, look) in [("floor", &self.floor), ("sideWall", &self.walls), ("backWall", &self.walls)] {
                if let Some(look) = look {
                    let _ = write!(out, "<c:{tag}><c:thickness val=\"0\"/>");
                    look.write(&mut out);
                    let _ = write!(out, "</c:{tag}>");
                }
            }
        }
        out.push_str("<c:plotArea>");
        layout(&mut out, &self.plot_place);
        let mut next = 0;
        let depth = |second: bool| !second && self.axes.iter().any(|a| a.kind == AxisKind::Series);
        // Groups on an axis there's none of go on the first, and a round chart has none at all.
        let has_second = self.axes.iter().any(|a| a.second);
        for g in &self.groups {
            let second = g.second && has_second;
            let (c, v) = (axis_id(AxisKind::Category, second), axis_id(AxisKind::Value, second));
            let mut axes = format!("<c:axId val=\"{c}\"/><c:axId val=\"{v}\"/>");
            if g.solid && depth(second) {
                axes.push_str("<c:axId val=\"3\"/>");
            } else if matches!(g.kind, Kind::Surface(_))
                || (g.solid && matches!(g.kind, Kind::Line | Kind::Area | Kind::Column | Kind::Bar))
            {
                axes.push_str("<c:axId val=\"0\"/>");
            }
            g.write(&mut out, &mut next, &axes);
        }
        for second in [false, true] {
            let Some(group) = self.groups.iter().find(|g| !g.kind.is_round() && (g.second && has_second) == second) else { continue };
            let mut found: Vec<Axis> = self.axes.iter().filter(|a| a.second == second && a.kind != AxisKind::Series).cloned().collect();
            // Always one of each, which can be hidden.
            let is_value = |a: &Axis| a.kind == AxisKind::Value;
            if group.kind.is_xy() {
                found.resize_with(2, || Axis { kind: AxisKind::Value, second, hidden: true, ..Axis::default() });
            } else {
                if !found.iter().any(|a| !is_value(a)) {
                    found.insert(0, Axis { second, hidden: true, between: true, ..Axis::default() });
                }
                if !found.iter().any(is_value) {
                    found.push(Axis { kind: AxisKind::Value, second, hidden: true, ..Axis::default() });
                }
                found.sort_by_key(is_value);
                found.dedup_by_key(|a| is_value(a));
            }
            found[0].write(&mut out, true, group, Some(&found[1]));
            found[1].write(&mut out, false, group, Some(&found[0]));
            if let Some(series) = self.axes.iter().find(|a| a.kind == AxisKind::Series && a.second == second && group.solid) {
                series.write(&mut out, false, group, None);
            }
        }
        if self.data_table {
            out.push_str(
                "<c:dTable><c:showHorzBorder val=\"1\"/><c:showVertBorder val=\"1\"/><c:showOutline val=\"1\"/><c:showKeys val=\"1\"/></c:dTable>",
            );
        }
        self.plot.write(&mut out);
        out.push_str("</c:plotArea>");
        if let Some(l) = &self.legend {
            let _ = write!(out, "<c:legend><c:legendPos val=\"{}\"/>", l.side);
            for n in &l.hidden {
                let _ = write!(out, "<c:legendEntry><c:idx val=\"{n}\"/><c:delete val=\"1\"/></c:legendEntry>");
            }
            layout(&mut out, &l.place);
            out.push_str("<c:overlay val=\"0\"/>");
            l.look.write(&mut out);
            l.letters.write(&mut out);
            out.push_str("</c:legend>");
        }
        flag(&mut out, "plotVisOnly", !self.all_cells);
        let _ = write!(out, "<c:dispBlanksAs val=\"{}\"/></c:chart>", if self.blanks.is_empty() { "gap" } else { self.blanks });
        self.look.write(&mut out);
        self.letters.write(&mut out);
        out.push_str("</c:chartSpace>");
        out
    }
}

/// A chart's frame in a drawing. `xfrm` is where it is in its group, or nothing.
pub fn frame(relations: &mut Relations, target: &str, id: u32, name: &str, xfrm: &str) -> String {
    format!(
        "<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{id}\" name=\"{}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>\
         {}<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\">\
         <c:chart xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" r:id=\"{}\"/></a:graphicData></a:graphic></xdr:graphicFrame>",
        escape(name),
        if xfrm.is_empty() { "<xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm>" } else { xfrm },
        relations.to("chart", &address(target))
    )
}

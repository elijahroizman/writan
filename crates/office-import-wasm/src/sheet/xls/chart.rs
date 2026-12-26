//! Charts: a substream of their own, in a sheet or as one ([MS-XLS] 2.2.3 and 2.1.7.20.1).

use std::collections::HashMap;

use office_legacy::color::DEFAULT_SCHEME;
use office_legacy::paint::{self, Pattern, Pictures};
use office_legacy::picture;
use office_legacy::records::{records, u16_at, u32_at, Bytes};
use office_legacy::shape::Props;

use super::super::book::{self, Book, Color, Font};
use super::super::chart::*;
use super::super::formula::From;
use super::biff::{id, Recs};
use super::sheet::rk;
use super::Globals;

mod part {
    pub const CHART: u16 = 0x1002;
    pub const SERIES: u16 = 0x1003;
    pub const DATA_FORMAT: u16 = 0x1006;
    pub const LINE_FORMAT: u16 = 0x1007;
    pub const MARKER_FORMAT: u16 = 0x1009;
    pub const AREA_FORMAT: u16 = 0x100A;
    pub const PIE_FORMAT: u16 = 0x100B;
    pub const ATTACHED_LABEL: u16 = 0x100C;
    pub const SERIES_TEXT: u16 = 0x100D;
    pub const CHART_FORMAT: u16 = 0x1014;
    pub const LEGEND: u16 = 0x1015;
    pub const BAR: u16 = 0x1017;
    pub const LINE: u16 = 0x1018;
    pub const PIE: u16 = 0x1019;
    pub const AREA: u16 = 0x101A;
    pub const SCATTER: u16 = 0x101B;
    pub const EXTRA_LINE: u16 = 0x101C;
    pub const AXIS: u16 = 0x101D;
    pub const TICK: u16 = 0x101E;
    pub const VALUE_RANGE: u16 = 0x101F;
    pub const CATEGORY_RANGE: u16 = 0x1020;
    pub const AXIS_LINE: u16 = 0x1021;
    pub const DEFAULT_TEXT: u16 = 0x1024;
    pub const TEXT: u16 = 0x1025;
    pub const FONT: u16 = 0x1026;
    pub const OBJECT_LINK: u16 = 0x1027;
    pub const FRAME: u16 = 0x1032;
    pub const BEGIN: u16 = 0x1033;
    pub const END: u16 = 0x1034;
    pub const PLOT_AREA: u16 = 0x1035;
    pub const CHART_3D: u16 = 0x103A;
    pub const DROP_BAR: u16 = 0x103D;
    pub const RADAR: u16 = 0x103E;
    pub const SURFACE: u16 = 0x103F;
    pub const RADAR_AREA: u16 = 0x1040;
    pub const AXIS_PARENT: u16 = 0x1041;
    pub const LEGEND_EXCEPTION: u16 = 0x1043;
    pub const SHEET_PROPERTIES: u16 = 0x1044;
    pub const SERIES_TO_GROUP: u16 = 0x1045;
    pub const SERIES_PARENT: u16 = 0x104A;
    pub const TREND: u16 = 0x104B;
    pub const FORMAT: u16 = 0x104E;
    pub const POSITION: u16 = 0x104F;
    pub const TEXT_RUNS: u16 = 0x1050;
    pub const LINK: u16 = 0x1051;
    pub const ERROR_BARS: u16 = 0x105B;
    pub const SERIES_FORMAT: u16 = 0x105D;
    pub const OF_PIE: u16 = 0x1061;
    pub const DATE_RANGE: u16 = 0x1062;
    pub const DATA_TABLE: u16 = 0x1063;
    pub const VALUES_KIND: u16 = 0x1065;
    pub const FILL: u16 = 0x1066;
    pub const LABEL_CONTENTS: u16 = 0x86B;
}

/// How deep parts may nest. Excel's own are under ten.
const DEEPEST: usize = 24;

/// A record and those between its `Begin` and `End`.
struct Node<'a> {
    id: u16,
    data: &'a [u8],
    children: Vec<Node<'a>>,
}

impl<'a> Node<'a> {
    fn all(&self, id: u16) -> impl Iterator<Item = &Node<'a>> {
        self.children.iter().filter(move |c| c.id == id)
    }

    fn child(&self, id: u16) -> Option<&Node<'a>> {
        self.all(id).next()
    }

    fn u16(&self, at: usize) -> u16 {
        u16_at(self.data, at).unwrap_or(0)
    }

    fn real(&self, at: usize) -> Option<f64> {
        Some(f64::from_le_bytes(self.data.get(at..at + 8)?.try_into().ok()?)).filter(|v| v.is_finite())
    }
}

/// Reads records up to the end of what holds them.
fn nodes<'a>(recs: &mut Recs<'a>, depth: usize) -> Vec<Node<'a>> {
    let mut out: Vec<Node> = Vec::new();
    while let Some(rec) = recs.next() {
        match rec.id {
            id::EOF => {
                // For what holds this to end as well.
                recs.at = rec.at;
                break;
            }
            part::END => break,
            part::BEGIN if depth < DEEPEST => {
                let inside = nodes(recs, depth + 1);
                if let Some(last) = out.last_mut() {
                    last.children.extend(inside);
                }
            }
            _ => out.push(Node { id: rec.id, data: rec.data, children: Vec::new() }),
        }
    }
    out
}

/// Colors series have when nobody chose any: places in the palette, for lines and for what's filled.
fn automatic(n: usize, filled: bool) -> u16 {
    let first = if filled { 24 } else { 32 };
    let n = n % 56;
    // To the palette's end, then around.
    8 + ((first - 8 + n) % 56) as u16
}

/// The patterns a chart's fills have, which are kept with them. Other pictures stay out.
struct Patterns;

impl Pictures for Patterns {
    fn picture(&mut self, _: &Props, _: u16) -> Option<String> {
        None
    }

    fn pattern(&mut self, props: &Props, id: u16, _: [u8; 3], _: [u8; 3]) -> Option<Pattern> {
        let dots = picture::dots(&records(props.data(id)?).next()?)?;
        picture::pattern_name(dots).map(Pattern::Preset)
    }
}

struct Reader<'g, 'a> {
    globals: &'g Globals<'a>,
    book: &'g Book,
    /// Each series's cached values: 1 values, 2 categories, 3 sizes.
    cached: HashMap<(u16, u16), Vec<(u32, Point)>>,
}

/// Reads the chart whose substream goes on from `recs`.
pub fn read(globals: &Globals, mut recs: Recs, book: &Book) -> Option<Chart> {
    let all = {
        let mut all = Vec::new();
        // An end too many isn't the end of the chart.
        while recs.peek().is_some_and(|r| r.id != id::EOF) {
            all.extend(nodes(&mut recs, 0));
        }
        all
    };
    let root = all.iter().find(|n| n.id == part::CHART)?;
    let reader = Reader { globals, book, cached: cached(globals, &all) };
    reader.chart(root)
}

fn cached(globals: &Globals, all: &[Node]) -> HashMap<(u16, u16), Vec<(u32, Point)>> {
    let mut out: HashMap<_, Vec<(u32, Point)>> = HashMap::new();
    let mut kind = 1;
    for n in all {
        let mut data = Bytes(n.data.get(6..).unwrap_or(&[]));
        let point = match n.id {
            part::VALUES_KIND => {
                kind = n.u16(0);
                continue;
            }
            id::NUMBER | 0x03 => n.real(6).map(Point::Number),
            id::RK => u32_at(n.data, 6).map(|v| Point::Number(rk(v))),
            id::LABEL | 0x04 => globals.letters.counted(&mut data, false).map(Point::Text),
            id::BOOL_OR_ERROR => match n.data.get(6..8) {
                Some([v, 0]) => Some(Point::Number(*v as f64)),
                Some([v, _]) => Some(Point::Text(book::error(*v).into())),
                _ => None,
            },
            _ => continue,
        };
        if let Some(point) = point {
            let points = out.entry((n.u16(2), kind)).or_default();
            if points.len() < MOST_POINTS {
                points.push((n.u16(0) as u32, point));
            }
        }
    }
    out
}

impl Reader<'_, '_> {
    fn code(&self, n: u16) -> Option<String> {
        Some(self.book.styles.code(n)).filter(|c| *c != "General").map(str::to_string)
    }

    fn palette(&self, n: u16) -> [u8; 3] {
        self.globals.looks.rgb(n).unwrap_or_default()
    }

    fn chart(&self, root: &Node) -> Option<Chart> {
        let mut chart = Chart { from_1904: self.book.from_1904, ..Chart::default() };
        chart.look = root.child(part::FRAME).map(|f| self.frame(f)).unwrap_or_default();
        chart.look.fill.get_or_insert_with(|| NO_FILL.into());
        chart.look.line.get_or_insert_with(|| NO_LINE.into());
        let mut placed_by_hand = false;
        if let Some(p) = root.child(part::SHEET_PROPERTIES) {
            chart.all_cells = p.u16(0) & 2 == 0;
            placed_by_hand = p.u16(0) & 8 != 0;
            chart.blanks = ["gap", "zero", "span"].get(*p.data.get(2)? as usize).copied().unwrap_or("gap");
        }
        // The font everything has: the default for what can be made larger with the chart, or for all.
        let mut wanted = None;
        for n in &root.children {
            match n.id {
                part::DEFAULT_TEXT => wanted = Some(n.u16(0)),
                part::TEXT => {
                    if matches!(wanted.take(), Some(2 | 3)) {
                        chart.letters = self.letters(n);
                        chart.letters.turn = None;
                    }
                }
                _ => {}
            }
        }

        let mut series_of: Vec<Vec<Series>> = Vec::new();
        for parent in root.all(part::AXIS_PARENT) {
            let second = parent.u16(0) == 1;
            for f in parent.all(part::CHART_FORMAT) {
                let (group, turned, legend) = self.group(f, second);
                chart.groups.push(group);
                series_of.push(Vec::new());
                chart.turned = chart.turned.or(turned);
                chart.legend = chart.legend.or(legend);
            }
            let has_plot = parent.child(part::PLOT_AREA).is_some();
            if let (true, Some(frame)) = (!second && has_plot, parent.child(part::FRAME)) {
                chart.plot = self.frame(frame);
            }
            if let Some(p) = parent.child(part::POSITION).filter(|_| placed_by_hand && !second) {
                chart.plot_place = position(p);
            }
            for a in parent.all(part::AXIS) {
                let axis = self.axis(a, second, &mut chart);
                chart.axes.push(axis);
            }
            for t in parent.all(part::TEXT) {
                let kind = match t.child(part::OBJECT_LINK).map(|l| l.u16(0)) {
                    Some(2) => 1,
                    Some(3) => 0,
                    Some(7) => 2,
                    _ => continue,
                };
                let title = self.title(t);
                let wanted = [AxisKind::Category, AxisKind::Value, AxisKind::Series][kind];
                let of_kind = |a: &&mut Axis| a.second == second && (a.kind == wanted || (a.kind == AxisKind::Date && kind == 0));
                if let Some(axis) = chart.axes.iter_mut().find(of_kind) {
                    axis.title = title;
                }
            }
        }
        if chart.groups.is_empty() {
            return None;
        }

        // Trends and error bars are series too, of another one.
        let list: Vec<&Node> = root.all(part::SERIES).take(256).collect();
        let mut places = Vec::new();
        for (n, node) in list.iter().enumerate() {
            let group = node.child(part::SERIES_TO_GROUP).map_or(0, |g| g.u16(0) as usize).min(chart.groups.len() - 1);
            let is_plain = node.child(part::SERIES_PARENT).is_none();
            places.push(is_plain.then(|| {
                series_of[group].push(self.series(node, n as u16, &chart.groups[group]));
                (group, series_of[group].len() - 1)
            }));
        }
        for (n, node) in list.iter().enumerate() {
            let Some(parent) = node.child(part::SERIES_PARENT).and_then(|p| (p.u16(0) as usize).checked_sub(1)) else { continue };
            let Some((group, at)) = places.get(parent).copied().flatten() else { continue };
            let series = &mut series_of[group][at];
            let look = node.child(part::DATA_FORMAT).and_then(|f| f.child(part::LINE_FORMAT)).and_then(|l| self.line(l, [0; 3]));
            let look = Look { fill: None, line: look };
            if let Some(t) = node.child(part::TREND) {
                series.trends.push(trend(t, look, self.text_of(node)));
            } else if let Some(e) = node.child(part::ERROR_BARS) {
                self.errors(e, node, n as u16, look, series);
            }
        }
        // Labels and titles, by what they're linked to.
        for t in root.all(part::TEXT) {
            let Some(link) = t.child(part::OBJECT_LINK) else { continue };
            match link.u16(0) {
                1 => chart.title = self.title(t),
                4 => {
                    let Some((group, at)) = places.get(link.u16(2) as usize).copied().flatten() else { continue };
                    let labels = self.labels(t);
                    let series = &mut series_of[group][at];
                    match link.u16(4) {
                        0xFFFF => series.labels = Some(labels),
                        point if series.own_labels.len() < 4000 => {
                            let deleted = t.u16(24) & 0x40 != 0;
                            series.own_labels.push((point as u32, (!deleted).then_some(labels)));
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        for (group, mut series) in chart.groups.iter_mut().zip(series_of) {
            series.sort_by_key(|s| s.order);
            for s in &mut series {
                s.points.sort_by_key(|p| p.0);
                s.points.dedup_by_key(|p| p.0);
                s.own_labels.sort_by_key(|p| p.0);
                s.own_labels.dedup_by_key(|p| p.0);
            }
            group.series = series;
        }
        chart.groups.retain(|g| !g.series.is_empty());
        for axis in &mut chart.axes {
            let first = chart.groups.iter().find(|g| g.second == axis.second).and_then(|g| g.series.first());
            axis.linked = first.and_then(|s| match axis.kind {
                AxisKind::Value => s.values.format.clone(),
                _ => s.categories.as_ref()?.format.clone(),
            });
        }
        chart.data_table = root.child(part::DATA_TABLE).is_some();
        if let Some(legend) = &mut chart.legend {
            legend.hidden = (list.iter().enumerate())
                .filter(|(_, n)| n.all(part::LEGEND_EXCEPTION).any(|e| e.u16(0) == 0xFFFF && e.u16(2) & 1 != 0))
                .map(|(n, _)| n as u32)
                .collect();
        }
        (!chart.groups.is_empty()).then_some(chart)
    }

    /// A chart type and its settings, how it's turned, and the legend, which is kept with the first.
    fn group(&self, f: &Node, second: bool) -> (Group, Option<Turned>, Option<Legend>) {
        let mut g = Group { second, vary: f.u16(16) & 1 != 0, bubble_scale: 100, markers: true, ..Group::default() };
        let stacked = |flags: u16| match flags & 3 {
            1 => 1,
            3 => 2,
            _ => 0,
        };
        let mut extra = 0;
        for n in &f.children {
            match n.id {
                part::BAR => {
                    let flags = n.u16(4);
                    g.kind = if flags & 1 != 0 { Kind::Bar } else { Kind::Column };
                    g.stacked = stacked(flags >> 1);
                    // Here less than nothing is how far they overlap.
                    g.overlap = (n.u16(0) as i16).clamp(-100, 100).wrapping_neg();
                    g.gap = Some(n.u16(2));
                }
                part::LINE => (g.kind, g.stacked) = (Kind::Line, stacked(n.u16(0))),
                part::AREA => (g.kind, g.stacked) = (Kind::Area, stacked(n.u16(0))),
                part::PIE => {
                    (g.first_angle, g.hole) = (n.u16(0), n.u16(2).min(90) as u8);
                    g.kind = if g.hole > 0 { Kind::Doughnut } else { Kind::Pie };
                }
                part::SCATTER => {
                    let bubbles = n.u16(4) & 1 != 0;
                    g.kind = if bubbles { Kind::Bubble } else { Kind::Scatter };
                    if bubbles {
                        (g.bubble_scale, g.by_width) = (n.u16(0), n.u16(2) == 2);
                    }
                }
                part::RADAR => g.kind = Kind::Radar(false),
                part::RADAR_AREA => g.kind = Kind::Radar(true),
                part::SURFACE => g.kind = Kind::Surface(n.u16(0) & 1 != 0),
                part::OF_PIE => g.kind = Kind::OfPie(n.data.first() == Some(&2)),
                part::EXTRA_LINE => extra = n.u16(0) + 1,
                part::LINE_FORMAT if extra > 0 => {
                    let look = Look { fill: None, line: self.line(n, [0; 3]) };
                    match extra {
                        1 => g.drop_lines = Some(look),
                        2 => g.high_low = Some(look),
                        _ => {}
                    }
                    extra = 0;
                }
                part::DROP_BAR => {
                    let look = Look {
                        fill: self.fill(n, if g.boxes.is_none() { [255; 3] } else { [0; 3] }),
                        line: n.child(part::LINE_FORMAT).and_then(|l| self.line(l, [0; 3])),
                    };
                    match &mut g.boxes {
                        None => g.boxes = Some((n.u16(0), look, Look::default())),
                        Some(boxes) => boxes.2 = look,
                    }
                }
                _ => {}
            }
        }
        let turned = f.child(part::CHART_3D).map(|n| {
            g.solid = !matches!(g.kind, Kind::Radar(_) | Kind::Scatter | Kind::Bubble | Kind::Doughnut | Kind::OfPie(_));
            let flags = n.u16(12);
            g.deep = flags & 2 == 0;
            Turned {
                around: n.u16(0),
                up: n.u16(2) as i16,
                right_angles: flags & 0x11 == 0x10,
                perspective: n.u16(4),
                height: (flags & 0x14 == 0x10).then_some(n.u16(6)),
                depth: n.u16(8),
            }
        });
        let legend = f.child(part::LEGEND).map(|n| {
            let kind = n.data.get(16).copied().unwrap_or(3);
            let side = ["b", "tr", "t", "r", "l"].get(kind as usize).copied().unwrap_or("r");
            Legend {
                side,
                place: if kind == 7 {
                    n.child(part::POSITION).and_then(position).map(|p| Place { size: None, inner: false, ..p })
                } else {
                    None
                },
                look: n.child(part::FRAME).map(|f| self.frame(f)).unwrap_or_default(),
                letters: n.child(part::TEXT).map(|t| self.letters(t)).unwrap_or_default(),
                hidden: Vec::new(),
            }
        });
        (g, turned, legend)
    }

    fn axis(&self, a: &Node, second: bool, chart: &mut Chart) -> Axis {
        let mut axis = Axis { second, between: true, ..Axis::default() };
        axis.kind = [AxisKind::Category, AxisKind::Value, AxisKind::Series].get(a.u16(0) as usize).copied().unwrap_or_default();
        let mut line = 0xFFFF;
        for n in &a.children {
            match n.id {
                part::VALUE_RANGE => {
                    let flags = n.u16(40);
                    axis.log = flags & 0x20 != 0;
                    let value = |at: usize, bit: u16| {
                        let v = n.real(at * 8).filter(|_| flags & 1 << bit == 0)?;
                        // On such an axis these are powers of ten.
                        Some(if axis.log { 10f64.powf(v) } else { v })
                    };
                    (axis.min, axis.max, axis.major, axis.minor) = (value(0, 0), value(1, 1), value(2, 2), value(3, 3));
                    axis.crossed_at = value(4, 4);
                    (axis.reversed, axis.crossed_at_end) = (flags & 0x40 != 0, flags & 0x80 != 0);
                }
                part::CATEGORY_RANGE => {
                    let flags = n.u16(6);
                    axis.crossed_at = Some(n.u16(0)).filter(|c| *c > 1).map(|c| c as f64);
                    (axis.label_skip, axis.tick_skip) = (n.u16(2), n.u16(4));
                    (axis.between, axis.crossed_at_end, axis.reversed) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
                }
                part::DATE_RANGE => {
                    let flags = n.u16(16);
                    if flags & 0x10 != 0 && axis.kind == AxisKind::Category {
                        axis.kind = AxisKind::Date;
                        axis.crossed_at = None;
                        // In days, unless its units are longer.
                        if n.u16(12) == 0 {
                            let day = |at: usize, bit: u16| (flags & 1 << bit == 0).then(|| n.u16(at) as f64);
                            (axis.min, axis.max) = (day(0, 0), day(2, 1));
                        }
                    }
                }
                part::FORMAT => axis.format = self.code(n.u16(0)),
                part::TICK => {
                    const MARKS: [&str; 4] = ["none", "in", "out", "cross"];
                    let of = |list: [&'static str; 4], at: usize| list[n.data.get(at).copied().unwrap_or(0) as usize & 3];
                    (axis.ticks, axis.minor_ticks) = (of(MARKS, 0), of(MARKS, 1));
                    axis.labels = of(["none", "low", "high", "nextTo"], 2);
                    let flags = n.u16(24);
                    if flags & 0x20 == 0 {
                        turn(&mut axis.letters, if n.data.len() >= 30 { n.u16(28) } else { [0, 255, 90, 180][(flags >> 2 & 3) as usize] });
                    }
                    let color = (flags & 1 == 0).then(|| [0, 1, 2].map(|i| n.data.get(4 + i).copied().unwrap_or(0)));
                    if let Some(font) = a.child(part::FONT) {
                        axis.letters.font = self.font(font.u16(0), color);
                    }
                }
                part::AXIS_LINE => line = n.u16(0),
                part::LINE_FORMAT => {
                    let look = Look { fill: None, line: self.line(n, [0; 3]) };
                    match line {
                        0 => axis.look = look,
                        1 => axis.grid = Some(look),
                        2 => axis.minor_grid = Some(look),
                        3 => {
                            // The walls are with the first axis, and the floor with the second.
                            let wall = if axis.kind == AxisKind::Value { &mut chart.floor } else { &mut chart.walls };
                            *wall = Some(look);
                        }
                        _ => {}
                    }
                }
                part::AREA_FORMAT if line == 3 => {
                    let wall = if axis.kind == AxisKind::Value { &mut chart.floor } else { &mut chart.walls };
                    wall.get_or_insert_default().fill = self.fill(a, [255; 3]);
                }
                _ => {}
            }
        }
        axis
    }

    fn series(&self, node: &Node, n: u16, group: &Group) -> Series {
        let mut out = Series { order: n as u32, ..Series::default() };
        out.values = self.data(node, 1, n).unwrap_or_default();
        out.categories = self.data(node, 2, n);
        if group.kind == Kind::Bubble {
            out.sizes = self.data(node, 3, n);
        }
        let name = self.text_of(node);
        let link = node.all(part::LINK).find(|l| l.data.first() == Some(&0)).and_then(|l| self.formula(l));
        if name.is_some() || link.is_some() {
            out.name = Some(Data { formula: link, points: name.map(|t| (0, Point::Text(t))).into_iter().collect(), format: None });
        }
        let formats: Vec<&Node> = node.all(part::DATA_FORMAT).collect();
        let whole = formats.iter().find(|f| f.u16(0) == 0xFFFF).copied();
        // The number its colors go by when nobody chose any.
        let color = whole.map_or(n, |f| f.u16(4)) as usize;
        out.order = color as u32;
        let own = self.look(whole, group, color);
        (out.look, out.marker, out.explosion) = (own.look, own.marker, own.explosion);
        out.smooth = whole.and_then(|f| f.child(part::SERIES_FORMAT)).is_some_and(|f| f.u16(0) & 1 != 0);
        out.labels = whole.and_then(|f| f.child(part::ATTACHED_LABEL)).map(|l| attached(l.u16(0))).filter(Labels::shows);
        // Each point its own color.
        let chosen = whole.is_some_and(|f| f.child(part::AREA_FORMAT).is_some_and(|a| a.u16(10) & 1 == 0));
        if group.vary && !chosen && matches!(group.kind, Kind::Pie | Kind::Doughnut | Kind::OfPie(_) | Kind::Column | Kind::Bar) {
            let count = out.values.points.iter().map(|p| p.0 + 1).max().unwrap_or(0).min(200);
            for at in 0..count {
                let own = self.look(whole, group, at as usize);
                out.points.push((at, own));
            }
        }
        for f in formats.iter().filter(|f| f.u16(0) != 0xFFFF).take(4000) {
            let at = f.u16(0) as u32;
            let color = if group.vary { at as usize } else { color };
            let own = self.look(Some(f), group, color);
            out.points.retain(|p| p.0 != at);
            out.points.push((at, own));
        }
        out
    }

    /// How a series or a point looks, with the colors it has when nobody chose any.
    fn look(&self, format: Option<&Node>, group: &Group, n: usize) -> Own {
        let part = |id: u16| format.and_then(|f| f.child(id));
        let mut out = Own::default();
        let lined = matches!(group.kind, Kind::Line | Kind::Scatter | Kind::Radar(false)) && !group.solid;
        let color = self.palette(automatic(n, !lined));
        if lined {
            out.look.line = match part(part::LINE_FORMAT) {
                Some(l) => self.line(l, color),
                None => Some(line(12_700, color, "")),
            };
            let marker = part(part::MARKER_FORMAT);
            const ORDER: [u16; 9] = [2, 1, 3, 4, 5, 8, 9, 6, 7];
            let auto = marker.is_none_or(|m| m.u16(10) & 1 != 0);
            let kind = match marker {
                Some(m) if !auto || m.u16(8) == 0 => m.u16(8),
                _ => ORDER[n % 9],
            };
            const SHAPES: [&str; 10] = ["none", "square", "diamond", "triangle", "x", "star", "dash", "dash", "circle", "plus"];
            let rgb = |m: &Node, at: usize| [0, 1, 2].map(|i| m.data.get(at + i).copied().unwrap_or(0));
            let mut look = Look { fill: Some(solid(color)), line: Some(line(9525, color, "")) };
            // Crosses have nothing inside.
            if matches!(kind, 4 | 5 | 9) {
                look.fill = Some(NO_FILL.into());
            }
            if let Some(m) = marker.filter(|_| !auto) {
                look.fill = Some(if m.u16(10) & 0x10 != 0 { NO_FILL.into() } else { solid(rgb(m, 4)) });
                look.line = Some(if m.u16(10) & 0x20 != 0 { NO_LINE.into() } else { line(9525, rgb(m, 0), "") });
            }
            let size = marker.and_then(|m| u32_at(m.data, 16)).map_or(5, |s| (s / 20).clamp(2, 72) as u8);
            out.marker = Some(Marker { shape: SHAPES[kind.min(9) as usize], size, look });
        } else {
            out.look.fill = match format.filter(|f| f.child(part::AREA_FORMAT).is_some()) {
                Some(f) => self.fill(f, color),
                None => Some(solid(color)),
            };
            out.look.line = match part(part::LINE_FORMAT) {
                Some(l) => self.line(l, [0; 3]),
                None => Some(line(12_700, [0; 3], "")),
            };
        }
        out.explosion = part(part::PIE_FORMAT).map_or(0, |p| p.u16(0));
        out
    }

    fn formula(&self, link: &Node) -> Option<String> {
        if link.data.get(1) != Some(&2) {
            return None;
        }
        let mut data = Bytes(link.data.get(6..)?);
        let len = data.u16()? as usize;
        let formula = self.globals.formula(data.take(len)?, data.0, (0, 0), From::Cell)?;
        // Several areas are one in brackets already.
        (formula.contains('!') && !formula.contains("#REF!")).then_some(formula)
    }

    fn data(&self, node: &Node, kind: u16, n: u16) -> Option<Data> {
        let link = node.all(part::LINK).find(|l| l.data.first() == Some(&(kind as u8)));
        let formula = link.and_then(|l| self.formula(l));
        let points = self.cached.get(&(n, kind)).cloned().unwrap_or_default();
        if formula.is_none() && points.is_empty() {
            return None;
        }
        Some(Data { formula, points, format: link.and_then(|l| self.code(l.u16(4))) })
    }

    fn text_of(&self, node: &Node) -> Option<String> {
        let mut data = Bytes(node.child(part::SERIES_TEXT)?.data.get(2..)?);
        self.globals.letters.counted(&mut data, true)
    }

    fn font(&self, n: u16, color: Option<[u8; 3]>) -> Option<(Font, Option<[u8; 3]>)> {
        let font = self.globals.looks.font_at(n)?.clone();
        let own = match font.color {
            Some(Color::Rgb(c)) => Some(c),
            _ => None,
        };
        Some((font, color.or(own)))
    }

    fn letters(&self, t: &Node) -> Letters {
        let color = (t.u16(24) & 1 == 0).then(|| [4, 5, 6].map(|i| t.data.get(i).copied().unwrap_or(0)));
        let mut out = Letters { font: t.child(part::FONT).and_then(|f| self.font(f.u16(0), color)), ..Letters::default() };
        if t.data.len() >= 32 {
            turn(&mut out, t.u16(30));
        }
        out
    }

    fn title(&self, t: &Node) -> Option<Title> {
        let text = self.text_of(t)?;
        let letters = self.letters(t);
        let formula = t.child(part::LINK).and_then(|l| self.formula(l));
        // Where the font changes.
        let mut pieces = Vec::new();
        if let Some(runs) = t.child(part::TEXT_RUNS) {
            let units: Vec<u16> = text.encode_utf16().collect();
            let list = runs.data.get(2..).unwrap_or(&[]).as_chunks::<4>().0;
            for (n, r) in list.iter().enumerate() {
                let from = u16::from_le_bytes([r[0], r[1]]) as usize;
                let to = list.get(n + 1).map_or(units.len(), |r| u16::from_le_bytes([r[0], r[1]]) as usize);
                let Some(piece) = units.get(from..to.min(units.len())).filter(|p| !p.is_empty()) else { continue };
                let color = letters.font.as_ref().and_then(|f| f.1);
                let font = self.font(u16::from_le_bytes([r[2], r[3]]), color);
                pieces.push((String::from_utf16_lossy(piece), Letters { font, ..Letters::default() }));
            }
        }
        if pieces.is_empty() {
            pieces.push((text, Letters::default()));
        }
        Some(Title { text: pieces, formula, letters, look: t.child(part::FRAME).map(|f| self.frame(f)).unwrap_or_default(), place: None })
    }

    fn labels(&self, t: &Node) -> Labels {
        let flags = t.u16(24);
        let has = |bit: u16| flags & 1 << bit != 0;
        let mut out = Labels {
            key: has(1),
            value: has(2),
            category: has(11) || has(14),
            percent: has(11) || has(12),
            size: has(13),
            letters: self.letters(t),
            look: t.child(part::FRAME).map(|f| self.frame(f)).unwrap_or_default(),
            ..Labels::default()
        };
        if let Some(c) = t.child(part::LABEL_CONTENTS) {
            let flags = c.u16(12);
            let has = |bit: u16| flags & 1 << bit != 0;
            (out.series, out.category, out.value, out.percent, out.size) = (has(0), has(1), has(2), has(3), has(4));
            let mut data = Bytes(c.data.get(14..).unwrap_or(&[]));
            out.separator = self.globals.letters.counted(&mut data, false).filter(|s| !s.is_empty());
        }
        const PLACES: [&str; 10] = ["", "outEnd", "inEnd", "ctr", "inBase", "t", "b", "l", "r", "bestFit"];
        out.place = PLACES.get(t.u16(28) as usize & 15).copied().filter(|p| !p.is_empty());
        let link = t.child(part::LINK).filter(|l| l.u16(2) & 1 != 0);
        out.format = link.and_then(|l| self.code(l.u16(4)));
        // Text someone typed.
        if flags & 0x10 == 0 {
            out.text = self.title(t).filter(|t| !t.plain().is_empty());
        }
        out
    }

    fn errors(&self, e: &Node, node: &Node, n: u16, look: Look, series: &mut Series) {
        let sort = e.data.first().copied().unwrap_or(0);
        let kind = match e.data.get(1) {
            Some(1) => "percentage",
            Some(2) => "fixedVal",
            Some(3) => "stdDev",
            Some(4) => "cust",
            _ => "stdErr",
        };
        let plus = sort & 1 == 1;
        let across = sort < 3;
        let custom = if kind == "cust" { self.data(node, 1, n) } else { None };
        // Those above and below are two records here.
        if let Some(other) = series.errors.iter_mut().find(|o| o.across == across && o.kind == kind) {
            other.sides = "both";
            other.custom[!plus as usize] = custom;
            return;
        }
        let mut both = [None, None];
        both[!plus as usize] = custom;
        series.errors.push(Errors {
            across,
            sides: if plus { "plus" } else { "minus" },
            kind,
            value: e.real(4).unwrap_or(0.0),
            custom: both,
            no_caps: e.data.get(2) == Some(&0),
            look,
        });
    }

    fn frame(&self, f: &Node) -> Look {
        Look {
            fill: if f.child(part::AREA_FORMAT).is_some() { self.fill(f, [255; 3]) } else { None },
            line: f.child(part::LINE_FORMAT).and_then(|l| self.line(l, [0; 3])),
        }
    }

    /// The fill of what holds an `AreaFormat`. `auto` is its color when nobody chose one.
    fn fill(&self, holder: &Node, auto: [u8; 3]) -> Option<String> {
        let a = holder.child(part::AREA_FORMAT)?;
        if a.u16(10) & 1 != 0 {
            return Some(solid(auto));
        }
        if a.u16(8) == 0 {
            return Some(NO_FILL.into());
        }
        if let Some(own) = holder.child(part::FILL) {
            let mut props = Props::default();
            records(own.data).filter(|r| matches!(r.kind, 0xF00B | 0xF121 | 0xF122)).for_each(|r| props.read(&r));
            super::drawing::own_colors(&mut props, &self.globals.looks);
            let mut out = String::new();
            paint::write_fill(&mut out, &props, &DEFAULT_SCHEME, &mut Patterns);
            return Some(out);
        }
        Some(solid([0, 1, 2].map(|i| a.data.get(i).copied().unwrap_or(0))))
    }

    /// A line, whose color is `auto` when nobody chose one.
    fn line(&self, l: &Node, auto: [u8; 3]) -> Option<String> {
        let flags = l.u16(8);
        let style = l.u16(4);
        if flags & 1 != 0 {
            return Some(line(9525, auto, ""));
        }
        if style == 5 {
            return Some(NO_LINE.into());
        }
        let width = match l.u16(6) {
            0xFFFF => 3175,
            0 => 12_700,
            1 => 25_400,
            _ => 38_100,
        };
        let dash = ["", "lgDash", "sysDash", "lgDashDot", "lgDashDotDot"].get(style as usize).copied().unwrap_or("");
        Some(line(width, [0, 1, 2].map(|i| l.data.get(i).copied().unwrap_or(0)), dash))
    }
}

/// Text turned as cells' is: 0 to 90 up, 91 to 180 down, 255 on top of each other.
fn turn(letters: &mut Letters, n: u16) {
    match n {
        1..=90 => letters.turn = Some(-(n as i32)),
        91..=180 => letters.turn = Some(n as i32 - 90),
        255 => letters.stacked = true,
        _ => letters.turn = Some(0),
    }
}

/// The labels of a series in older files.
fn attached(flags: u16) -> Labels {
    let has = |bit: u16| flags & 1 << bit != 0;
    Labels { value: has(0), percent: has(1) || has(2), category: has(2) || has(4), size: has(5), series: has(6), ..Labels::default() }
}

/// A place in the chart, which is 4,000 units a side.
fn position(p: &Node) -> Option<Place> {
    let at = |n: usize| u32_at(p.data, n).map(|v| v as i32 as f64 / 4000.0);
    Some(Place { x: at(4)?, y: at(8)?, size: Some((at(12)?, at(16)?)), inner: false })
}

fn trend(t: &Node, look: Look, name: Option<String>) -> Trend {
    let n = t.data.get(1).copied().unwrap_or(0);
    let kind = match t.data.first() {
        // A straight line is a polynomial of the first order.
        Some(0) if n <= 1 => "linear",
        Some(0) => "poly",
        Some(1) => "exp",
        Some(2) => "log",
        Some(3) => "power",
        _ => "movingAvg",
    };
    Trend {
        name,
        kind,
        n,
        intercept: t.real(2),
        equation: t.data.get(10) == Some(&1),
        fit: t.data.get(11) == Some(&1),
        forward: t.real(12).unwrap_or(0.0),
        backward: t.real(20).unwrap_or(0.0),
        look,
    }
}

//! Data labels: what each says, in its number format, and where it goes.
use super::*;
use office_engine::para::Align;
use std::collections::HashMap;
use text::{block, Block};

const C15: &str = "http://schemas.microsoft.com/office/drawing/2012/chart";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Place {
    Center,
    InsideEnd,
    InsideBase,
    OutsideEnd,
    Above,
    Below,
    Left,
    Right,
    BestFit,
}

/// One series' labels.
pub(super) struct Labels<'a> {
    texts: &'a Texts<'a>,
    all: &'a Element,
    own: HashMap<usize, &'a Element>,
    /// The look of a label with none of its own.
    style: StyleId,
    name: &'a str,
    /// The number format of the series' cells, and of single points that differ.
    source: Option<String>,
    points: HashMap<usize, &'a str>,
    dates: DateSystem,
    chart: Boxed,
}

/// What a label can show of its point.
pub(super) struct Point<'a> {
    pub i: usize,
    pub value: f64,
    pub category: Option<&'a str>,
    pub share: Option<f64>,
}

/// What the fields of a label show. (Not a closure: that would keep number formats in the file Word
/// always loads, where charts aren't.)
pub(super) struct Fields<'a> {
    point: &'a Point<'a>,
    series: &'a str,
    /// The formats of the value and the share.
    code: &'a str,
    percent: &'a str,
    dates: DateSystem,
}

impl Fields<'_> {
    pub fn shown(&self, kind: &str) -> Option<String> {
        let format = |v: f64, code: &str| numfmt::format(&office_core::model::Value::Number(v), code, self.dates).text;
        match kind {
            "VALUE" | "YVALUE" => Some(format(self.point.value, self.code)),
            "CATEGORYNAME" | "XVALUE" => self.point.category.map(str::to_string),
            "PERCENTAGE" => self.point.share.map(|s| format(s, self.percent)),
            "SERIESNAME" => Some(self.series.to_string()),
            _ => None,
        }
    }
}

pub(super) struct Label {
    text: Block,
    /// Clockwise, in degrees.
    turn: f64,
    /// The box around the text as it stands.
    pub w: f64,
    pub h: f64,
    pub place: Option<Place>,
    /// How far it was moved from its place.
    moved: super::Point,
    frame: Vec<Item>,
    chart: (f64, f64),
}

/// A chart draws at most this many labels: past it they only cover each other.
const MOST: usize = 5_000;

impl<'a> Labels<'a> {
    pub fn new(
        ctx: &mut Ctx,
        texts: &'a Texts<'a>,
        series: &'a Element,
        group: &'a Element,
        model: &'a ChartSeries,
        dates: DateSystem,
        chart: Boxed,
    ) -> Option<Labels<'a>> {
        let all = series.child(ns::C, "dLbls").or_else(|| group.child(ns::C, "dLbls"))?;
        let own: HashMap<_, _> = all.children_named(ns::C, "dLbl").filter_map(|l| Some((val(l, "idx")?.parse().ok()?, l))).collect();
        if own.is_empty() && !shows_any(all) {
            return None;
        }
        let cache = series.child(ns::C, "val").or_else(|| series.child(ns::C, "yVal")).and_then(|v| v.descendant(ns::C, "numCache"));
        let source = cache.and_then(|c| c.child(ns::C, "formatCode")).map(Element::text);
        let points = cache
            .into_iter()
            .flat_map(|c| c.children_named(ns::C, "pt"))
            .filter_map(|p| Some((p.attr("idx")?.parse().ok()?, p.attr("formatCode")?)))
            .collect();
        let name = model.cache.name.as_deref().or(model.name.as_deref()).unwrap_or_default();
        Some(Labels { texts, all, own, style: texts.style(ctx, Some(all)), name, source, points, dates, chart })
    }

    pub fn at(&self, ctx: &mut Ctx, point: &Point) -> Option<Label> {
        let own = self.own.get(&point.i).copied();
        if own.is_some_and(|l| yes(l, "delete")) || (own.is_none() && (yes(self.all, "delete") || point.i >= MOST)) {
            return None;
        }
        let from = own.unwrap_or(self.all);
        // A label of its own leaves out what it takes from the series.
        let part = |name: &str| own.and_then(|l| l.child(ns::C, name)).or_else(|| self.all.child(ns::C, name));
        let shows = |name: &str| part(name).is_some_and(|e| e.attr("val").and_then(office_core::units::parse_bool).unwrap_or(true));

        let own_code = part("numFmt").filter(|f| f.attr("sourceLinked").and_then(office_core::units::parse_bool) != Some(true));
        let own_code = own_code.and_then(|f| f.attr("formatCode"));
        let code = own_code.or(self.points.get(&point.i).copied()).or(self.source.as_deref()).unwrap_or("General");
        let percent = own_code.filter(|c| c.contains('%') && !shows("showVal")).unwrap_or("0%");
        let fields = Fields { point, series: self.name, code, percent, dates: self.dates };
        let style = match own {
            Some(own) => self.texts.style_over(ctx, self.all, own),
            None => self.style,
        };
        let rich = own.and_then(|l| l.path(ns::C, &["tx", "rich"]));
        let mut runs = rich.map(|r| self.texts.runs(ctx, r, &[Some(self.all), own], &fields)).unwrap_or_default();
        if runs.iter().all(|(t, _)| t.trim().is_empty()) {
            let shown =
                [("showSerName", "SERIESNAME"), ("showCatName", "CATEGORYNAME"), ("showVal", "VALUE"), ("showPercent", "PERCENTAGE")];
            let parts: Vec<String> = shown.iter().filter(|(flag, _)| shows(flag)).filter_map(|(_, kind)| fields.shown(kind)).collect();
            let separator = part("separator").map(Element::text).unwrap_or_else(|| ", ".into());
            runs = vec![(parts.join(&separator), style)];
        }
        let px = ctx.styles.get(runs[0].1).full_px;
        let numbers_only = runs.iter().all(|(t, _)| !t.chars().any(char::is_alphabetic));
        // The width a label was dragged to, or a fifth of the chart, as PowerPoint wraps one.
        let saved = own.and_then(|l| l.descendant(C15, "layout")).and_then(|l| number(l.child(ns::C, "manualLayout")?, "w"));
        let limit = match saved {
            Some(w) => (w * self.chart.w).max(px * 2.),
            None if numbers_only => self.chart.w,
            None => (self.chart.w * 0.2).max(px * 6.),
        };
        let text = block(ctx, &runs, Align::Center, limit)?;
        let turn = names::turn_of(Some(from)).or_else(|| names::turn_of(Some(self.all))).unwrap_or(0.);
        let (sin, cos) = (turn.to_radians().sin().abs(), turn.to_radians().cos().abs());
        let mut frame = Vec::new();
        let framed = if from.child(ns::C, "spPr").is_some() { from } else { self.all };
        self.texts.frame(Some(framed), Boxed { w: text.w + px * 0.5, h: text.h + px * 0.15, ..Default::default() }, &mut frame);
        let layout = own.and_then(|l| l.path(ns::C, &["layout", "manualLayout"]));
        let share = |name: &str| layout.and_then(|l| number(l, name)).unwrap_or(0.).clamp(-1., 1.);
        let place = part("dLblPos").and_then(|p| {
            Some(match p.attr("val")? {
                "ctr" => Place::Center,
                "inEnd" => Place::InsideEnd,
                "inBase" => Place::InsideBase,
                "outEnd" => Place::OutsideEnd,
                "t" => Place::Above,
                "b" => Place::Below,
                "l" => Place::Left,
                "r" => Place::Right,
                "bestFit" => Place::BestFit,
                _ => return None,
            })
        });
        Some(Label {
            turn,
            w: text.w * cos + text.h * sin,
            h: text.w * sin + text.h * cos,
            text,
            place,
            moved: (share("x") * self.chart.w, share("y") * self.chart.h),
            frame,
            chart: (self.chart.w, self.chart.h),
        })
    }
}

fn shows_any(labels: &Element) -> bool {
    !yes(labels, "delete") && ["showVal", "showCatName", "showSerName", "showPercent"].iter().any(|f| yes(labels, f))
}

impl Label {
    /// Draws the label around a middle point.
    pub fn draw(self, ctx: &mut Ctx, (x, y): super::Point, out: &mut Vec<Item>) {
        // The whole label stays in the chart.
        let within = |at: f64, half: f64, end: f64| at.min(end - half - 2.).max(half + 2.);
        let (x, y) = (within(x + self.moved.0, self.w / 2., self.chart.0), within(y + self.moved.1, self.h / 2., self.chart.1));
        let pad = self.pad();
        let t = self.text;
        let (left, top) = (x - t.w / 2., y - t.h / 2.);
        let mut items = Vec::new();
        for mut item in self.frame {
            if let Item::Path { x, y, .. } = &mut item {
                (*x, *y) = (r(left - pad.0), r(top - pad.1));
            }
            items.push(item);
        }
        t.draw(ctx, left - (t.width - t.w) / 2., top, &mut items);
        if self.turn == 0. {
            out.extend(items);
            return;
        }
        for item in &mut items {
            if let Item::Text { x, y, .. } | Item::Path { x, y, .. } = item {
                (*x, *y) = (r(*x - left), r(*y - top));
            }
        }
        let rot = r((self.turn + 360.) % 360.);
        out.push(Item::Group { x: r(left), y: r(top), w: r(t.w), h: r(t.h), rot, fh: false, fv: false, clip: false, id: None, items });
    }

    /// Where the label's middle goes beside a bar that runs from `base` to `end`, along x or y.
    pub fn by_bar(&self, base: super::Point, end: super::Point, flat: bool, stacked: bool) -> super::Point {
        let place = self.place.unwrap_or(if stacked { Place::Center } else { Place::OutsideEnd });
        let (half, from, to) = if flat { (self.w / 2. + 4., base.0, end.0) } else { (self.h / 2. + 2., base.1, end.1) };
        // Columns grow up, toward smaller y.
        let way = if to == from {
            if flat {
                1.
            } else {
                -1.
            }
        } else {
            (to - from).signum()
        };
        let at = match place {
            Place::InsideEnd => to - way * half,
            Place::InsideBase => from + way * half,
            Place::OutsideEnd => to + way * half,
            _ => (from + to) / 2.,
        };
        if flat {
            (at, (base.1 + end.1) / 2.)
        } else {
            ((base.0 + end.0) / 2., at)
        }
    }

    /// Where the label's middle goes beside a point of a line or scatter chart.
    pub fn by_point(&self, (x, y): super::Point) -> super::Point {
        let (dx, dy) = (self.w / 2. + 5., self.h / 2. + 4.);
        match self.place.unwrap_or(Place::Right) {
            Place::Above => (x, y - dy),
            Place::Below => (x, y + dy),
            Place::Left => (x - dx, y),
            Place::Center => (x, y),
            _ => (x + dx, y),
        }
    }

    /// How far from the middle of a pie the label's middle goes, inside the slice between the angles
    /// `a` and `z`, or `None` if it goes outside. `flat` is how much a 3D pie is squashed.
    pub fn in_slice(&self, a: f64, z: f64, radius: f64, flat: f64) -> Option<f64> {
        let mid = (a + z) / 2.;
        let fits = |d: f64| {
            let (x, y) = (d * mid.cos(), d * mid.sin());
            [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)].iter().all(|(sx, sy)| {
                let (px, py) = (x + sx * self.w / 2., y + sy * self.h / 2. / flat);
                let turn = (py.atan2(px) - mid + PI).rem_euclid(TAU) - PI;
                px.hypot(py) <= radius * 0.98 && (z - a >= PI || turn.abs() <= (z - a) / 2.)
            })
        };
        match self.place.unwrap_or(Place::BestFit) {
            Place::Center => Some(radius * 0.6),
            Place::InsideEnd => (4..=19).rev().map(|i| radius * f64::from(i) / 20.).find(|d| fits(*d)).or(Some(radius * 0.75)),
            Place::BestFit => (8..=19).rev().map(|i| radius * f64::from(i) / 20.).find(|d| fits(*d)),
            _ => None,
        }
    }

    fn pad(&self) -> super::Point {
        let px = self.text.h / self.text.lines() as f64 / 1.2;
        (px * 0.25, px * 0.075)
    }
}

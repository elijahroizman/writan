//! The inspector addresses series in part order. The plot uses c:order instead.
use super::*;
use crate::view::{find_frame, find_frame_mut, SlidesView};
use office_core::drawing::Theme;
use office_core::formats::{
    pptx,
    xlsx::chart::{read_data, read_series},
};
use office_core::model::{FrameContent, SeriesCache};
use office_core::opc::Package;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartInfo {
    title: String,
    series: Vec<Series>,
    /// What kind of chart it is, when it's only one and one Writan makes.
    kind: Option<ChartKind>,
    grouping: ChartGrouping,
    legend: Option<LegendPosition>,
    /// Its axes' titles, when it has axes that can have them.
    axes: Option<[String; 2]>,
    /// Whether rows can be added and taken out, and series too.
    grows: bool,
    /// Whether it's of a kind Office 2016 brought, which it stays.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    newer: bool,
    grows_series: bool,
    /// What its categories are grouped in, the widest groups first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    groups: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Series {
    name: String,
    color: String,
    categories: Vec<String>,
    numeric: bool,
    values: Vec<Option<f64>>,
    sizes: Vec<String>,
    colors: Vec<String>,
}

impl SlidesView {
    /// Only the selected chart needs the inspector's series and point data.
    pub fn chart_info(&self, slide: usize, frame_id: u32) -> Option<ChartInfo> {
        let slide = self.slide(slide)?;
        let frame = find_frame(&slide.frames, frame_id)?;
        info(&self.doc, &Paint::new(&self.doc, slide), slide.relationship_part(), &frame.content)
    }

    pub fn edit_chart(&mut self, id: u32, mut edit: ChartEdit) -> bool {
        use office_core::model::ChartField::*;
        let Some(slide) = self.shown() else { return false };
        let Some(FrameContent::Raw { xml, chart_part, edits }) = find_frame(&slide.frames, id).map(|f| &f.content) else { return false };
        let Some(pkg) = self.doc.package.as_ref() else { return false };
        let Some(part) = pptx::chart_source(pkg, slide.relationship_part(), xml, chart_part.as_deref()) else { return false };
        if matches!(edit.field, Title | Legend | CategoryTitle | ValueTitle | Table) {
            edit.series = 0;
        }
        if !matches!(edit.field, PointColor | Category | Value | Size) {
            edit.point = 0;
        }
        let mut updated = edits.clone();
        if edit.field == Table {
            // It says all the data, so changes to that just before it don't count any more. What came before
            // those is about the series there were then.
            let mut table = pptx::chart_table::ChartTable::parse(&edit.value);
            while updated.last().is_some_and(|e| matches!(e.field, Table | Name | Category | Value | Size)) {
                let earlier = updated.pop().filter(|e| e.field == Table);
                if let Some((table, earlier)) = table.as_mut().zip(earlier.and_then(|e| pptx::chart_table::ChartTable::parse(&e.value))) {
                    table.after(&earlier);
                }
            }
            let Some(table) = table.and_then(|t| serde_json::to_string(&t).ok()) else { return false };
            edit.value = table;
        }
        let from = updated.iter().rposition(|e| e.field == Table).map_or(0, |i| i + 1);
        let same = |e: &ChartEdit| (e.field, e.series, e.point) == (edit.field, edit.series, edit.point);
        if let Some(i) = updated.iter().skip(from).position(same) {
            updated.remove(from + i);
        }
        updated.push(edit);
        if pptx::chart::edited(pkg, &part, &updated).is_none() {
            return false;
        }
        let builds = updated.last().is_some_and(|e| e.field == Table).then(|| crate::timing::built(slide).get(&id).copied()).flatten();
        let parts = |edits: &[ChartEdit], by| self.chart_parts(slide, xml, chart_part.as_deref(), edits, by).unwrap_or_default();
        let build = builds.map(|by| (parts(edits, by), parts(&updated, by)));
        self.change_slide(self.sel.active, None, |slide| {
            if let Some((was, now)) = &build {
                crate::timing::rebuild(slide, id, was, now);
            }
            if let Some(FrameContent::Raw { edits, .. }) = find_frame_mut(&mut slide.frames, id).map(|f| &mut f.content) {
                *edits = updated;
            }
        });
        true
    }
}

pub(super) fn sizes(s: &Element) -> Vec<String> {
    s.child(ns::C, "bubbleSize").map(|v| read_data(v).1).unwrap_or_default()
}

fn info(doc: &Document, paint: &Paint, part: Option<&str>, content: &FrameContent) -> Option<ChartInfo> {
    let FrameContent::Raw { xml, chart_part, edits } = content else { return None };
    let pkg = doc.package.as_ref()?;
    let target = pptx::chart_source(pkg, part, xml, chart_part.as_deref())?;
    let xml = pptx::chart::edited(pkg, &target, edits)?;
    let root = &xml.root;
    let theme = theme(pkg, &target, paint);
    let own = theme.as_ref().map(|t| paint.on_theme(t));
    let paint = own.as_ref().unwrap_or(paint);
    if !bounded_cache(root) {
        return None;
    }
    let mut series = Vec::new();
    let mut push = |s: ChartSeries, colors: &SeriesColors, i: usize, numeric: bool, sizes: Vec<String>| {
        let points = if colors.vary || !colors.points[i].is_empty() {
            (0..s.cache.values.len()).map(|j| colors.at(i, Some(j))).collect()
        } else {
            Vec::new()
        };
        series.push(Series {
            name: s.cache.name.or(s.name).unwrap_or_default(),
            color: colors.at(i, None),
            categories: s.cache.categories,
            numeric,
            values: s.cache.values,
            sizes,
            colors: points,
        });
    };
    let mut out = ChartInfo {
        title: String::new(),
        series: Vec::new(),
        kind: None,
        grouping: ChartGrouping::Standard,
        legend: None,
        axes: None,
        grows: false,
        newer: root.in_ns(ns::CX),
        grows_series: false,
        groups: Vec::new(),
    };
    let title = if root.in_ns(ns::CX) {
        let (chart, region) = extended(root)?;
        let colors = SeriesColors::new(region, &|c| paint.color(c), paint.theme(), true);
        // A Pareto chart's line goes by its columns, and has nothing to change.
        let own = region.children_named(ns::CX, "series").map(pptx::chart_table::extended::own);
        for (i, (s, _)) in chart.series.into_iter().zip(own).filter(|(_, own)| *own).enumerate() {
            push(s, &colors, i, false, Vec::new());
        }
        // A waterfall's bars go by where they lead.
        let falls = region.child(ns::CX, "series").filter(|s| s.attr("layoutId") == Some("waterfall"));
        if let Some((xml, s)) = falls.zip(series.first_mut()) {
            let steps = extended::steps(xml, &s.values);
            s.colors = steps.iter().enumerate().map(|(i, (.., place))| extended::step_color(&colors, i, *place)).collect();
        }
        out.grows = pptx::chart_table::grows(root);
        out.grows_series = pptx::chart_table::grows_series(root);
        out.groups = pptx::chart_table::extended::groups(root);
        chart.title
    } else {
        let plot = root.path(ns::C, &["chart", "plotArea"])?;
        let color = |c: &Color| paint.color_with_override(c, root.child(ns::C, "clrMapOvr"));
        for group in groups(plot) {
            let colors = SeriesColors::new(group, &color, paint.theme(), radial(group));
            let mut order: Vec<_> = group.children_named(ns::C, "ser").enumerate().collect();
            order.sort_by_key(|(i, s)| series_order(s, *i));
            let mut display = vec![0; order.len()];
            for (i, (index, _)) in order.into_iter().enumerate() {
                display[index] = i;
            }
            for (i, s) in group.children_named(ns::C, "ser").enumerate() {
                let numeric = s.child(ns::C, "xVal").is_some()
                    || s.child(ns::C, "cat").is_some_and(|cat| cat.elements().any(|e| e.local.starts_with("num")));
                push(read_series(s), &colors, display[i], numeric, sizes(s));
            }
        }
        if let Some(chart) = read_chart(root) {
            let one = pptx::chart_table::kind(root);
            (out.kind, out.grouping) = one.map_or((None, ChartGrouping::Standard), |(k, g)| (Some(k), g));
            out.legend = chart.legend;
            out.axes = chart.kind.has_axes().then(|| [chart.cat_title.unwrap_or_default(), chart.val_title.unwrap_or_default()]);
            out.axes = out.axes.filter(|_| chart.kind != ChartKind::Other);
            out.grows = pptx::chart_table::grows(root);
            out.grows_series = pptx::chart_table::grows_series(root);
            out.groups = pptx::chart_table::groups(plot);
        }
        let single_name = match series.as_slice() {
            [s] => Some(s.name.as_str()),
            _ => None,
        };
        office_core::formats::xlsx::chart::chart_title(root.child(ns::C, "chart")?, single_name)
    };
    (!series.is_empty()).then_some(ChartInfo { title: title.unwrap_or_default(), series, ..out })
}

/// The slide's theme as the chart's own `themeOverride` part changes it, if it has one.
pub(super) fn theme(pkg: &Package, target: &str, paint: &Paint) -> Option<Theme> {
    let (_, part) = pkg.related(target, "themeOverride").ok()?.into_iter().next()?;
    let xml = pkg.xml_shared(&part).ok()?;
    paint.theme().unwrap_or(&Theme::office()).overridden(&xml)
}

pub(super) fn groups(plot: &Element) -> impl Iterator<Item = &Element> {
    plot.elements().filter(|e| e.in_ns(ns::C) && e.local.ends_with("Chart"))
}
pub(super) fn radial(group: &Element) -> bool {
    matches!(group.local.as_str(), "pieChart" | "pie3DChart" | "doughnutChart" | "ofPieChart")
}
/// The points of a series that have a look of their own.
pub(super) fn styled(series: &Element) -> std::collections::HashMap<usize, &Element> {
    series.children_named(ns::C, "dPt").filter_map(|p| Some((val(p, "idx")?.parse().ok()?, p))).collect()
}
pub(super) fn series_order(s: &Element, i: usize) -> usize {
    val(s, "order").and_then(|v| v.parse().ok()).unwrap_or(i)
}

pub(super) fn levels<'a>(root: &'a Element, series: &Element, category: bool) -> Option<&'a Element> {
    let id = series.child(ns::CX, "dataId")?.attr("val")?;
    root.child(ns::CX, "chartData")?
        .children_named(ns::CX, "data")
        .find(|d| d.attr("id") == Some(id))?
        .elements()
        .find(|d| pptx::chart::dimension(d, category))
}

pub(super) fn points(level: &Element) -> Vec<String> {
    let mut result = vec![String::new(); level.attr("ptCount").and_then(|v| v.parse().ok()).unwrap_or(0).min(MAX_POINTS)];
    for p in level.children_named(ns::CX, "pt") {
        let Some(i) = p.attr("idx").and_then(|v| v.parse::<usize>().ok()).filter(|&i| i < MAX_POINTS) else { continue };
        if result.len() <= i {
            result.resize(i + 1, String::new());
        }
        result[i] = p.text();
    }
    result
}

/// Office 2016 stores data by id in chartData, separate from the series.
pub(super) fn extended(root: &Element) -> Option<(Chart, &Element)> {
    use ns::CX;
    let ch = root.child(CX, "chart")?;
    let region = ch.path(CX, &["plotArea", "plotAreaRegion"])?;
    let text = |el: &Element| el.path(CX, &["tx", "txData", "v"]).or_else(|| el.path(CX, &["tx", "rich"])).map(Element::text);
    let mut chart = Chart {
        title: ch.child(CX, "title").and_then(text),
        legend: ch.child(CX, "legend").map(|l| match l.attr("pos") {
            Some("l") => LegendPosition::Left,
            Some("t") => LegendPosition::Top,
            Some("r") => LegendPosition::Right,
            _ => LegendPosition::Bottom,
        }),
        ..Default::default()
    };
    let mut budget = MAX_POINTS * 6;
    for s in region.children_named(CX, "series") {
        let read = |category| levels(root, s, category).and_then(|d| d.child(CX, "lvl")).map(points).unwrap_or_default();
        let categories = read(true);
        let raw = read(false);
        budget = budget.checked_sub(categories.len() + raw.len())?;
        let values = raw.iter().map(|v| v.parse::<f64>().ok().filter(|v| v.is_finite())).collect();
        chart
            .series
            .push(ChartSeries { cache: SeriesCache { name: text(s), categories, values, ..Default::default() }, ..Default::default() });
    }
    Some((chart, region))
}

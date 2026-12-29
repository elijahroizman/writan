//! What the app asks of slicers and timelines, and the answers, both as JSON (see `pivot::ask`).

use office_core::formats::xlsx::frames::Holds;
use office_engine::measure::Measurer;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::edit::{SliceOp, Source};
use super::{dates_in, frames_of, items, on, within, Buttons, Looks, Made, Periods, MAX_BUTTONS};
use crate::dates::DateTime;
use crate::pivots::parsed;
use crate::view::SheetsView;

/// What to make slicers of: a table, or a pivot table on a sheet.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", untagged)]
pub enum Of {
    Table { table: String },
    Pivot { on: usize, pivot: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Ask {
    /// A sheet's slicers and timelines: a `SlicerView` each, as they're drawn.
    List {
        sheet: usize,
    },
    Change {
        sheet: usize,
        name: String,
        op: SliceOp,
        /// Writes over cells a pivot table needs.
        #[serde(default)]
        over: bool,
    },
    /// What can have one: each field's name, and whether it's dates, which can have a timeline.
    Fields {
        of: Of,
    },
    /// Adds one for each of the fields named, or a timeline. Their names.
    Add {
        sheet: usize,
        of: Of,
        fields: Vec<String>,
        #[serde(default)]
        timeline: bool,
    },
    /// Shows the rows of buttons, or the periods, from `to` on. It isn't a change to the workbook.
    Scroll {
        name: String,
        to: u32,
    },
    /// Before a change to a workbook with slicers, and after it: they keep their size.
    Hold,
    Settle,
    /// Takes out those whose table, pivot table or sheet has just gone.
    Tidy,
    /// The styles one can have.
    Styles {
        timeline: bool,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SlicerView {
    name: String,
    timeline: bool,
    caption: String,
    /// The table it filters, or the field's name in the pivot tables it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    table: Option<String>,
    field: String,
    /// The pivot tables with the same data, and whether it filters each.
    pivots: Vec<Connected>,
    /// Why it can't be used, if it can't.
    #[serde(skip_serializing_if = "Option::is_none")]
    locked: Option<&'static str>,
    filtered: bool,
    /// Whether its caption shows.
    header: bool,
    style: String,
    /// How far it's scrolled, in rows of buttons or periods, and how far it can be.
    first: i64,
    past: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    slicer: Option<Slices>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<Line>,
}

#[derive(Serialize)]
pub struct Connected {
    pub sheet: usize,
    pub name: String,
    pub on: bool,
}

/// What only a slicer has.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Slices {
    columns: u32,
    /// How tall a button is, in pixels.
    row_height: f64,
    descending: bool,
    /// Whether items without data go last, and whether they're left out.
    data_first: bool,
    hide_empty: bool,
    items: Vec<ItemView>,
    /// The boxes of those that show: the place of each among the items, and where it is in the slicer.
    buttons: Vec<(usize, f64, f64, f64, f64)>,
}

#[derive(Serialize)]
struct ItemView {
    key: String,
    label: String,
    on: bool,
    data: bool,
}

/// What only a timeline has.
/// A period's box, its name, its first day and its last, and whether it's picked.
type PeriodView = (f64, f64, f64, f64, String, String, String, bool);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    /// Years, quarters, months or days: 0 to 3.
    level: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    label: bool,
    level_label: bool,
    scrollbar: bool,
    /// The periods that show.
    periods: Vec<PeriodView>,
}

pub fn iso(d: DateTime) -> String {
    format!("{:04}-{:02}-{:02}", d.year, d.month, d.day)
}

pub fn answer(v: &mut SheetsView, host: &mut dyn Measurer, ask: Ask) -> Result<Value, String> {
    let to_json = |v: &dyn Fn() -> serde_json::Result<Value>| v().unwrap_or_default();
    Ok(match ask {
        Ask::List { sheet } => {
            let list = v.slicer_views(sheet);
            to_json(&|| serde_json::to_value(&list))
        }
        Ask::Change { sheet, name, op, over } => {
            v.begin_group();
            v.hold_slicers();
            let done = v.change_slicer(sheet, &name, &op, over).map(|on| {
                for sheet in on {
                    v.fit_pivots(host, sheet, None);
                }
            });
            v.settle_slicers();
            v.end_group();
            done.map(|()| Value::Null)?
        }
        Ask::Fields { of } => json!(v.sliceable(&of)?),
        Ask::Add { sheet, of, fields, timeline } => {
            v.begin_group();
            let done = v.add_slicers(sheet, &of, &fields, timeline);
            v.end_group();
            json!({ "names": done? })
        }
        Ask::Hold => {
            v.hold_slicers();
            Value::Null
        }
        Ask::Settle => {
            v.settle_slicers();
            Value::Null
        }
        Ask::Tidy => {
            v.tidy_slicers();
            Value::Null
        }
        Ask::Scroll { name, to } => {
            const MAX_SLICER_PLACES: usize = 256;
            if v.slicer_places.len() >= MAX_SLICER_PLACES && !v.slicer_places.contains_key(&name) {
                v.slicer_places.clear();
            }
            v.slicer_places.insert(name, to);
            v.revision += 1;
            Value::Null
        }
        Ask::Styles { timeline } => {
            let kind = if timeline { "timeline" } else { "slicer" };
            let styles: Vec<Value> = super::style_names(&v.doc, kind)
                .into_iter()
                .map(|name| {
                    let looks = Looks::read(&v.doc, kind, Some(&name));
                    let (on, off) = if timeline {
                        ("selectedTimeBlock", "unselectedTimeBlock")
                    } else {
                        ("selectedItemWithData", "unselectedItemWithData")
                    };
                    let pair = |part: &str| {
                        let l = looks.get(part);
                        json!([l.fill, l.font.color, l.line])
                    };
                    json!({ "name": name, "on": pair(on), "off": pair(off), "line": looks.get("headerRow").line })
                })
                .collect();
            json!(styles)
        }
    })
}

impl SheetsView {
    fn slicer_views(&mut self, sheet: usize) -> Vec<SlicerView> {
        self.grid(sheet);
        let frames = self.sheets().get(sheet).map(frames_of).unwrap_or_default();
        frames
            .iter()
            .filter_map(|f| self.slicer_view(sheet, &f.name, f.holds == Holds::Timeline, self.grids[&sheet].chart_rect(&f.at)))
            .collect()
    }

    fn slicer_view(&mut self, sheet: usize, name: &str, timeline: bool, (_, _, w, h): (f64, f64, f64, f64)) -> Option<SlicerView> {
        let made = Made::find(&self.doc, sheet, name, timeline)?;
        let source = self.slicer_source(&made);
        let pivots = self.connected(&made);
        let (view, cache) = (made.view(), &made.cache.root);
        let from = self.slicer_places.get(name).copied();
        let locked = match &source {
            Some(Source::Olap) => Some("It picks from a data model or an OLAP cube, which only Excel can work out."),
            None => Some("What it picks from isn’t in this workbook any more."),
            _ => None,
        };
        let table = if let Some(Source::Table { name, .. }) = &source { Some(name.clone()) } else { None };
        let mut out = SlicerView {
            name: name.to_string(),
            timeline,
            caption: view.attr("caption").unwrap_or(name).to_string(),
            table,
            field: cache.attr("sourceName").unwrap_or_default().to_string(),
            pivots,
            locked,
            filtered: false,
            header: on(view, if timeline { "showHeader" } else { "showCaption" }, true),
            style: view.attr("style").unwrap_or_default().to_string(),
            first: 0,
            past: 0,
            slicer: None,
            line: None,
        };
        if timeline {
            let picked = dates_in(cache, "selection");
            let level = parsed::<u32>(view, "level").unwrap_or(2);
            let mut periods = Vec::new();
            if let Some(p) = Periods::of(view, cache, from, (w, h)) {
                (out.first, out.past) = (p.first - p.from, (p.end - p.from - p.fits).max(0));
                let is = picked.map(|(a, b)| p.level.index(a)..=p.level.index(b));
                for i in p.first..(p.first + p.fits).min(p.end) {
                    let ((x, y, w, h), (a, b)) = (p.at(i), p.level.days(i));
                    periods.push((x, y, w, h, p.level.says(a, a), iso(a), iso(b), is.as_ref().is_some_and(|r| r.contains(&i))));
                }
            }
            out.filtered = picked.is_some();
            out.line = Some(Line {
                level,
                from: picked.map(|p| iso(p.0)),
                to: picked.map(|p| iso(p.1)),
                label: on(view, "showSelectionLabel", true),
                level_label: on(view, "showTimeLevel", true),
                scrollbar: on(view, "showHorizontalScrollbar", true),
                periods,
            });
            return Some(out);
        }
        let SheetsView { doc, slicer_labels, .. } = self;
        let list = items(doc, doc.package.as_ref()?, slicer_labels, cache, view).unwrap_or_default();
        let says = within(cache, "tableSlicerCache").or_else(|| within(cache, "tabular"));
        let mut buttons = Vec::new();
        if let Some(b) = Buttons::of(view, list.len(), from, (w, h)) {
            (out.first, out.past) = (b.first as i64, b.past as i64);
            for i in (0..list.len()).skip(b.first * b.columns).take(b.shown.saturating_mul(b.columns).min(MAX_BUTTONS)) {
                let (x, y, w, h) = b.at(i);
                buttons.push((i, x, y, w, h));
            }
        }
        out.filtered = list.iter().any(|i| !i.picked);
        out.slicer = Some(Slices {
            columns: parsed::<u32>(view, "columnCount").unwrap_or(1),
            row_height: f64::from(parsed::<u32>(view, "rowHeight").unwrap_or(241_300)) / super::EMU_PX,
            descending: says.is_some_and(|s| s.attr("sortOrder") == Some("descending")),
            data_first: says.is_none_or(|s| s.attr("crossFilter").is_none_or(|c| c == "showItemsWithDataAtTop")),
            hide_empty: within(cache, "slicerCacheHideItemsWithNoData").is_some(),
            items: list
                .into_iter()
                .map(|i| ItemView { key: i.key.into_owned(), label: i.label.into_owned(), on: i.picked, data: i.data })
                .collect(),
            buttons,
        });
        Some(out)
    }
}

//! New pivot tables, and the records behind one cell of one.

use std::sync::Arc;

use office_core::model::{CellRef, Range, Sheet, SheetCell, SheetRow};
use office_core::xml::{ns, Element, XmlDoc};

use super::arrange::{self, Words, EMPTY};
use super::cache::{Cache, Column, Item};
use super::def::Def;
use super::open::relate;
use super::source::Source;
use crate::view::rules::put_part;
use crate::view::{CStep, SheetSel, SheetsView};

/// The version of Excel new tables say they're from: 2019 and later.
const VERSION: &str = "8";

fn x(local: &str) -> Element {
    Element::new(ns::X, local)
}

fn with(mut e: Element, attrs: &[(&str, &str)]) -> Element {
    for (k, v) in attrs {
        e.set_attr("", k, *v);
    }
    e
}

impl SheetsView {
    /// The list that what someone typed or selected stands for: its sheet, its range, and its name if a
    /// table or a name is what's meant.
    pub(super) fn pivot_list_of(&self, sheet: usize, source: &str) -> Result<(usize, Range, String), String> {
        let (on, mut range) = self.pivot_place(sheet, source).ok_or("That isn’t a range, a table or a name in this workbook")?;
        let mut text = source.trim().trim_start_matches('=').to_string();
        if range.start == range.end {
            // One cell stands for the list around it, or the table it's in.
            range = self.current_region(on, range.start);
            text = String::new();
        }
        if let Some(t) = self.table_at(on, range.start).filter(|t| Range::parse(&t.range).is_some_and(|r| r == range || text.is_empty())) {
            text = t.name;
            range = self.pivot_place(on, &text).ok_or("That table is gone")?.1;
        } else if text.is_empty() || crate::formula::parse(&text).is_ok_and(|e| matches!(e, crate::formula::Expr::Ref(_))) {
            text.clear();
        }
        Ok((on, range, text))
    }

    /// Makes a pivot table of `source`, a range, a table or a name, at a cell or on a new sheet before
    /// `sheet`. The sheet it's on, and its name.
    pub(in crate::view) fn create_pivot(
        &mut self,
        sheet: usize,
        source: &str,
        to: Option<(usize, CellRef)>,
        over: bool,
    ) -> Result<(usize, String), String> {
        self.editable_rules()?;
        let (on, range, text) = self.pivot_list_of(sheet, source)?;
        for part in self.pivot_parts(on) {
            let there = self.doc.package.as_ref().and_then(|p| p.xml_shared(&part).ok());
            let there = there.and_then(|x| x.root.child(ns::X, "location").and_then(crate::tables::range));
            if there.is_some_and(|r| crate::view::commands::overlaps(&r, &range)) {
                return Err("That’s a PivotTable already. Pick the list it’s made from.".into());
            }
        }
        let mut columns = self.pivot_columns(&Source::Cells { sheet: on, range })?;
        self.agree_formats(&mut columns);
        self.begin_group();
        let done = self.make_pivot(sheet, on, range, &text, columns, to, over);
        self.end_group();
        done
    }

    #[allow(clippy::too_many_arguments)]
    fn make_pivot(
        &mut self,
        sheet: usize,
        on: usize,
        range: Range,
        text: &str,
        columns: super::source::Columns,
        to: Option<(usize, CellRef)>,
        over: bool,
    ) -> Result<(usize, String), String> {
        let mut source = x("worksheetSource");
        if text.is_empty() {
            source.set_attr("", "ref", range.to_string());
            source.set_attr("", "sheet", &self.sheets()[on].name);
        } else {
            source.set_attr("", "name", text);
        }
        let (mut at_sheet, at) = to.unwrap_or((sheet, CellRef::new(2, 0)));
        // Nothing is made when it wouldn't fit.
        if to.is_some() {
            self.room_for_new(at_sheet, at, over)?;
        } else {
            at_sheet = self.insert_sheet(sheet, self.new_sheet_name(), Vec::new());
        }
        let sel = self.sel;
        let mut steps = Vec::new();
        let sheet_part = self.sheet_part(at_sheet, &mut steps)?;
        let names = self.pivot_names();
        let name = (1..).map(|n| format!("PivotTable{n}")).find(|n| !names.iter().any(|t| t.eq_ignore_ascii_case(n))).unwrap();

        // The cache, unless another table has one of the same source.
        let wanted = with(x("cacheSource"), &[("type", "worksheet")]).with_child(source);
        let shared = self.pivot_cache_ids().into_iter().find(|(_, part)| {
            let xml = self.doc.package.as_ref().and_then(|p| p.xml_shared(part).ok());
            xml.is_some_and(|x| x.root.child(ns::X, "cacheSource").is_some_and(|s| s.same_content(&wanted)))
        });
        let now = self.now;
        let (cache_id, cache_part) = match shared {
            Some(found) => found,
            None => {
                let id = self.pivot_cache_ids().iter().filter_map(|(id, _)| id.parse::<u32>().ok()).max().map_or(1, |n| n + 1);
                let mut root = x("pivotCacheDefinition");
                root.declare(None, ns::X);
                root.declare(Some("r"), ns::R);
                root.set_attr(ns::R, "id", "rId1");
                let refreshed = now.map(office_core::model::format_number).unwrap_or_default();
                let attrs = [
                    ("refreshedBy", "Writan"),
                    ("refreshedDate", refreshed.as_str()),
                    ("createdVersion", VERSION),
                    ("refreshedVersion", VERSION),
                    ("minRefreshableVersion", "3"),
                ];
                for (k, v) in attrs.into_iter().filter(|(_, v)| !v.is_empty()) {
                    root.set_attr("", k, v);
                }
                root.push(wanted);
                let excel = crate::excel(&self.doc);
                let mut cache = Cache {
                    root,
                    fields: Vec::new(),
                    records: 0,
                    has_records: true,
                    system: excel.map(|x| x.date_system).unwrap_or_default(),
                    codes: Default::default(),
                };
                cache.refresh(columns);
                // Excel lists the values of text and dates from the start, and of numbers once they're on an axis.
                for f in 0..cache.fields.len() {
                    let numbers = matches!(&cache.fields[f].column, Column::Own(v) if v.iter().all(|v| matches!(v, Item::Number(_))));
                    if !numbers {
                        cache.share(f);
                    }
                }
                cache.write_definition();
                let pkg = self.doc.package.as_mut().ok_or("This workbook can’t hold PivotTables")?;
                let part = pkg.unused_name("xl/pivotCache/pivotCacheDefinition{}.xml");
                let records = pkg.unused_name("xl/pivotCache/pivotCacheRecords{}.xml");
                for (name, bytes) in [(&part, XmlDoc::new(cache.root.clone()).to_bytes()), (&records, cache.write_records())] {
                    put_part(pkg, name, &bytes);
                    steps.push(CStep::Part { name: name.clone(), before: Vec::new(), after: bytes });
                }
                let (rid, step) = relate(pkg, &part, "pivotCacheRecords", &records)?;
                debug_assert_eq!(rid, "rId1");
                steps.push(step);
                let main = pkg.main_part().map_err(|e| e.to_string())?;
                let (rid, step) = relate(pkg, &main, "pivotCacheDefinition", &part)?;
                steps.push(step);
                let id = id.to_string();
                let entry = x("pivotCache").with_attr("", "cacheId", &id).with_attr(ns::R, "id", rid);
                if self.doc.origin.get().is_none() {
                    let pkg = self.doc.package.as_ref().unwrap();
                    let book = pkg.xml(&main).map_err(|e| e.to_string())?.root;
                    self.doc.origin = office_core::model::Origin::new(book);
                }
                steps.extend(self.change_workbook(|w| {
                    let mut list = w.child(ns::X, "pivotCaches").cloned().unwrap_or_else(|| x("pivotCaches"));
                    list.push(entry);
                    w.place(list, crate::WORKBOOK_ORDER);
                }));
                (id, part)
            }
        };

        // The table, with nothing in it yet.
        let pkg = self.doc.package.as_mut().ok_or("This workbook can’t hold PivotTables")?;
        let fields = pkg.xml_shared(&cache_part).ok();
        let count = fields.and_then(|x| x.root.child(ns::X, "cacheFields").map(|l| l.elements().count())).unwrap_or(0);
        let mut root = x("pivotTableDefinition");
        root.declare(None, ns::X);
        let root = with(
            root,
            &[
                ("name", &name),
                ("cacheId", &cache_id),
                ("applyNumberFormats", "0"),
                ("applyBorderFormats", "0"),
                ("applyFontFormats", "0"),
                ("applyPatternFormats", "0"),
                ("applyAlignmentFormats", "0"),
                ("applyWidthHeightFormats", "1"),
                ("dataCaption", "Values"),
                ("updatedVersion", VERSION),
                ("minRefreshableVersion", "3"),
                ("useAutoFormatting", "1"),
                ("itemPrintTitles", "1"),
                ("createdVersion", VERSION),
                ("indent", "0"),
                ("outline", "1"),
                ("outlineData", "1"),
                ("multipleFieldFilters", "0"),
            ],
        );
        let range = Range { start: at, end: CellRef::new(at.row + EMPTY.0 - 1, at.col + EMPTY.1 - 1) };
        let location =
            with(x("location"), &[("ref", &range.to_string()), ("firstHeaderRow", "1"), ("firstDataRow", "1"), ("firstDataCol", "0")]);
        let mut list = with(x("pivotFields"), &[("count", &count.to_string())]);
        for _ in 0..count {
            list.push(with(x("pivotField"), &[("showAll", "0")]));
        }
        let style = self.default_pivot_style();
        let look = with(
            x("pivotTableStyleInfo"),
            &[
                ("name", &style),
                ("showRowHeaders", "1"),
                ("showColHeaders", "1"),
                ("showRowStripes", "0"),
                ("showColStripes", "0"),
                ("showLastColumn", "1"),
            ],
        );
        let mut root = root.with_child(location).with_child(list).with_child(look);
        let mut more = Element::new(super::def::X14, "pivotTableDefinition").with_attr("", "hideValuesRow", "1");
        more.prefix = Some("x14".into());
        super::edit::set_extension(&mut root, super::def::TABLE_EXT, Some(more));
        let bytes = XmlDoc::new(root).to_bytes();
        let pkg = self.doc.package.as_mut().unwrap();
        let part = pkg.unused_name("xl/pivotTables/pivotTable{}.xml");
        put_part(pkg, &part, &bytes);
        steps.push(CStep::Part { name: part.clone(), before: Vec::new(), after: bytes });
        steps.push(relate(pkg, &part, "pivotCacheDefinition", &cache_part)?.1);
        steps.push(relate(pkg, &sheet_part, "pivotTable", &part)?.1);
        self.sel = SheetSel { sheet: at_sheet, anchor: (at.row, at.col), focus: (at.row, at.col) };
        self.changed(None);
        self.record(steps, sel);
        Ok((at_sheet, name))
    }

    /// The style the workbook gives new pivot tables.
    fn default_pivot_style(&self) -> String {
        let styles = crate::excel(&self.doc).and_then(|x| x.styles.root().child(ns::X, "tableStyles"));
        styles.and_then(|s| s.attr("defaultPivotStyle")).unwrap_or("PivotStyleLight16").to_string()
    }

    fn room_for_new(&self, sheet: usize, at: CellRef, over: bool) -> Result<(), String> {
        let s = self.sheets().get(sheet).ok_or("That sheet is gone")?;
        if at.row + EMPTY.0 > crate::MAX_ROWS || at.col + EMPTY.1 > crate::MAX_COLS {
            return Err(arrange::TOO_BIG.into());
        }
        let area = Range { start: at, end: CellRef::new(at.row + EMPTY.0 - 1, at.col + EMPTY.1 - 1) };
        let overlaps = |r: Range| crate::view::commands::overlaps(&r, &area);
        for part in self.pivot_parts(sheet) {
            let there = self.doc.package.as_ref().and_then(|p| p.xml_shared(&part).ok());
            if there.is_some_and(|x| x.root.child(ns::X, "location").and_then(crate::tables::range).is_some_and(overlaps)) {
                return Err("It would overlap another PivotTable".into());
            }
        }
        if let Some(t) = self.tables(sheet).into_iter().find(|t| Range::parse(&t.range).is_some_and(overlaps)) {
            return Err(format!("It would overlap the table {}", t.name));
        }
        let filled = crate::view::commands::existing_cells(Some(s), area).into_iter().any(|c| !s.value(c).is_empty());
        if filled && !over {
            return Err(super::open::OVER.into());
        }
        Ok(())
    }

    fn new_sheet_name(&self) -> String {
        let taken = |name: &str| self.sheets().iter().any(|s| s.name.eq_ignore_ascii_case(name));
        (self.sheets().len() + 1..).map(|k| format!("Sheet{k}")).find(|n| !taken(n)).unwrap()
    }

    /// Puts a new sheet before `at`, and goes to it.
    fn insert_sheet(&mut self, at: usize, name: String, rows: Vec<SheetRow>) -> usize {
        let before = self.sel;
        let at = at.min(self.sheets().len());
        let sheet = Sheet { rows, ..Sheet::new(name) };
        self.sheets_mut().insert(at, sheet.clone());
        self.sel = SheetSel { sheet: at, ..Default::default() };
        self.changed(None);
        self.record(vec![CStep::InsertSheet { index: at, sheet: Arc::new(sheet) }], before);
        at
    }

    /// Lists the records behind a cell of a pivot table on a new sheet, as a table.
    pub(in crate::view) fn pivot_details(&mut self, sheet: usize, at: CellRef) -> Result<usize, String> {
        self.editable_rules()?;
        let name = self.pivot_name_at(sheet, at).ok_or("Pick a value of a PivotTable")?;
        let mut open = self.open_pivot(sheet, &name)?;
        if !open.cache.has_records {
            return Err("Refresh this PivotTable first".into());
        }
        let sliced = self.sliced_fields(&open.tables[open.at], &open.cache);
        let start = open.def().range.start;
        let (cache, t) = (&open.cache, &open.tables[open.at]);
        let l = arrange::arrange(cache, &t.def, &sliced, &Words::default())?;
        let nothing = "Pick a value of a PivotTable";
        let records = l.records(at.row.checked_sub(start.row).ok_or(nothing)?, at.col.checked_sub(start.col).ok_or(nothing)?);
        let records = records.ok_or(nothing)?;
        if records.is_empty() {
            return Err("There’s nothing behind that cell".into());
        }
        let styles = &mut crate::excel_mut(&mut self.doc).styles;
        let own: Vec<usize> = (0..cache.fields.len()).filter(|f| cache.fields[*f].database).collect();
        let formats: Vec<Option<u32>> = own
            .iter()
            .map(|f| {
                let date = |c: &Item| matches!(c, Item::Date(_));
                let id = match cache.fields[*f].format {
                    0 if records.iter().any(|r| date(cache.value(*f, *r))) => 14,
                    id => id,
                };
                let mut format = styles.format(0);
                format.number_format = styles.number_format(id).to_string();
                (id != 0).then(|| styles.add(&format)).filter(|i| *i != 0)
            })
            .collect();
        let mut rows = Vec::with_capacity(records.len() + 1);
        let header = own.iter().enumerate().map(|(i, f)| SheetCell {
            col: i as u32,
            value: office_core::model::Value::Text(cache.fields[*f].name.as_str().into()),
            ..Default::default()
        });
        rows.push(SheetRow { index: 0, cells: header.collect(), ..Default::default() });
        for (i, r) in records.iter().enumerate().take(crate::MAX_ROWS as usize - 1) {
            let cells = own.iter().zip(&formats).enumerate().filter_map(|(c, (f, style))| {
                let value = cache.value(*f, *r).value();
                (!value.is_empty()).then(|| SheetCell { col: c as u32, value, style: *style, ..Default::default() })
            });
            rows.push(SheetRow { index: i as u32 + 1, cells: cells.collect(), ..Default::default() });
        }
        let range = Range { start: CellRef::new(0, 0), end: CellRef::new(rows.len() as u32 - 1, own.len() as u32 - 1) };
        self.begin_group();
        let new = self.insert_sheet(sheet, self.new_sheet_name(), rows);
        let made = self.create_table(new, range);
        self.end_group();
        made.map(|_| new)
    }

    /// The pivot table over a cell, its page fields' cells too.
    pub(super) fn pivot_name_at(&self, sheet: usize, at: CellRef) -> Option<String> {
        let pkg = self.doc.package.as_ref()?;
        self.pivot_parts(sheet).into_iter().find_map(|part| {
            let xml = pkg.xml_shared(&part).ok()?;
            let over = crate::pivots::areas(&xml.root).into_iter().any(|r| r.contains(at));
            over.then(|| Def::read(xml.root.clone()).map(|d| d.name)).flatten()
        })
    }
}

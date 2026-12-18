// Keep the same OOXML part and tags as src/links/excelLinks.ts. Only resolve
// explicitly opened workbooks. A document must never cause a path to be read.
use super::{File, Model, Workspace};
use anyhow::{Context, Result, bail, ensure};
use office_core::{model::Range, opc::Package};
use office_engine::{measure::Measurer, text::LinkedCell};
use office_sheets::view::SheetsView;
use serde_json::{Value, json};
use std::sync::Arc;

const PART: &str = "writan/excel-links.json";
const PREFIX: &str = "writan:excel-link:";
#[derive(Default)]
pub struct Links {
    records: Vec<Value>,
    watching: std::collections::HashMap<usize, (Option<blake3::Hash>, u64)>,
}

enum Snapshot {
    Table(Vec<Vec<LinkedCell>>),
    Image(Vec<u8>, f64, f64),
    Unlink,
}

// Use the same native chart display list as the grid. Rasterize only the chart
// at twice its display size so consumers without Writan still see a PNG.
fn chart_image(s: &mut SheetsView, link: &Value, host: &mut dyn Measurer) -> Result<Snapshot> {
    let sheet = s
        .sheets()
        .iter()
        .position(|s| s.name == link["sheet"])
        .context("Sheet missing")?;
    let charts = &s.sheets()[sheet].charts;
    let index = link["chartIndex"].as_u64().unwrap_or(0) as usize;
    let which = if let Some(title) = link["chartTitle"].as_str().filter(|v| !v.is_empty()) {
        let matches = |c: &office_core::model::Chart| c.title.as_deref() == Some(title);
        if charts.get(index).is_some_and(matches) {
            index
        } else {
            charts.iter().position(matches).context("Chart missing")?
        }
    } else {
        index
    };
    let anchor = charts.get(which).context("Chart missing")?.anchor;
    let (_, _, w, h) = s.grid(sheet).chart_rect(&anchor);
    let w = w.round().clamp(240., 1200.);
    let h = h.round().clamp(160., 800.);
    let (item, styles) = office_slides::view::paint_sheet_chart(
        host,
        s.doc(),
        s.sheets(),
        &s.sheets()[sheet].charts[which],
        w,
        h,
    )
    .context("Cannot render this chart type")?;
    let page = office_pdf::PdfPageInput {
        width_pt: w * 0.75,
        height_pt: h * 0.75,
        scale_x: 0.75,
        scale_y: 0.75,
        offset_x_pt: 0.,
        offset_y_pt: 0.,
        clip_rect_px: None,
        items: serde_json::from_value(serde_json::to_value([item])?)?,
        svgs: vec![],
    };
    let pdf = hayro::hayro_syntax::Pdf::new(crate::pdf::render(vec![page], &styles, s.doc())?)
        .map_err(|e| anyhow::anyhow!("Chart rendering failed: {e:?}"))?;
    let page = pdf.pages().first().context("Empty chart")?;
    let scale = 2. / 0.75;
    let pixmap = hayro::render(
        page,
        &hayro::RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    Ok(Snapshot::Image(pixmap.into_png()?, w, h))
}

fn tag(link: &Value) -> String {
    format!("{PREFIX}{}", link["id"].as_str().unwrap_or_default())
}
fn label(link: &Value) -> String {
    format!(
        "{} · {}!{}",
        link["workbookName"].as_str().unwrap_or("?"),
        link["sheet"].as_str().unwrap_or("?"),
        link["range"]
            .as_str()
            .or_else(|| link["chartTitle"].as_str())
            .unwrap_or("Chart")
    )
}
impl Links {
    /// A hash of the links as they would be written, to see whether they changed.
    pub fn digest(&self) -> blake3::Hash {
        let mut h = blake3::Hasher::new();
        for r in &self.records {
            h.update(r.to_string().as_bytes());
        }
        h.finalize()
    }
    pub fn read(bytes: Arc<[u8]>) -> Result<Self> {
        let pkg = Package::read_arc(bytes)?;
        if !pkg.has(PART) {
            return Ok(Self::default());
        }
        let mut data: Value = serde_json::from_slice(pkg.part(PART)?)?;
        ensure!(data["version"] == 1, "Unknown Excel link format");
        Ok(Self {
            records: serde_json::from_value(data["links"].take())?,
            watching: Default::default(),
        })
    }
    // Retain metadata in memory across undo/redo, but never publish paths
    // for deleted tables in a saved copy.
    pub fn write(&self, bytes: Vec<u8>, tags: impl FnOnce() -> Vec<String>) -> Result<Vec<u8>> {
        if self.records.is_empty() {
            return Ok(bytes);
        }
        let tags = tags();
        let links: Vec<_> = self
            .records
            .iter()
            .filter(|l| tags.contains(&tag(l)))
            .collect();
        let mut pkg = Package::read_arc(bytes.into())?;
        if links.is_empty() {
            pkg.remove(PART)
        } else {
            pkg.put(
                PART,
                serde_json::to_vec(&json!({"version":1,"links":links}))?,
                "application/json",
            );
        }
        Ok(pkg.to_bytes()?)
    }
}

impl File {
    fn workbook(&self) -> Option<&office_sheets::view::SheetsView> {
        if let File::Other(n) = self
            && let Model::Sheet(s) = &n.model
        {
            Some(s)
        } else {
            None
        }
    }
    fn links(&self) -> Option<&Links> {
        match self {
            File::Word(t) => Some(&t.links),
            File::Other(n) if matches!(n.model, Model::Slides(_)) => Some(&n.links),
            _ => None,
        }
    }
    fn links_mut(&mut self) -> &mut Links {
        match self {
            File::Word(t) => &mut t.links,
            File::Other(n) => &mut n.links,
        }
    }
    fn excel(&self) -> Result<(&Links, Vec<String>)> {
        match self {
            File::Word(t) => Ok((&t.links, t.doc.linked_tags())),
            File::Other(n) => match &n.model {
                Model::Slides(v) => Ok((
                    &n.links,
                    v.linked_tags().into_iter().map(|(_, _, s)| s).collect(),
                )),
                _ => bail!("Select a Word document or presentation"),
            },
        }
    }
    fn new_link(&self, chart: Option<usize>) -> Result<Value> {
        let s = self.workbook().context("Open a workbook")?;
        let sel = s.selection();
        let sheet = &s.sheets()[sel.sheet].name;
        let path = self
            .path()
            .and_then(|p| p.to_str())
            .context("Save the workbook before linking it")?;
        let now = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
        let kind = if chart.is_some() { "chart" } else { "range" };
        let mut link = json!({"id":format!("{kind}-{now}"),"kind":kind,"workbookName":self.name(),
            "workbookPath":path,"sheet":sheet,"autoUpdate":false,"lastUpdatedAt":(now/1000000) as i64});
        if let Some(index) = chart {
            let c = s.sheets()[sel.sheet]
                .charts
                .get(index)
                .context("Chart missing")?;
            link["chartIndex"] = json!(index);
            link["chartTitle"] = json!(c.title);
        } else {
            link["range"] = json!(sel.range().to_string());
        }
        Ok(link)
    }
    fn snapshot(&mut self, link: &Value, host: &mut dyn Measurer) -> Result<Snapshot> {
        if link["kind"] == "chart" {
            if let File::Other(n) = self
                && let Model::Sheet(s) = &mut n.model
            {
                return chart_image(s, link, host);
            }
            bail!("Open the workbook first")
        }
        self.rows(link).map(Snapshot::Table)
    }
    fn rows(&self, link: &Value) -> Result<Vec<Vec<LinkedCell>>> {
        let s = self.workbook().context("Select an open workbook")?;
        let i = s
            .sheets()
            .iter()
            .position(|s| s.name == link["sheet"])
            .context("Sheet missing")?;
        let range = Range::parse(link["range"].as_str().context("Select a range")?)
            .context("Invalid range")?;
        ensure!(
            range.end.row < 1048576
                && range.end.col < 16384
                && range.rows() <= 200
                && range.cols() <= 63,
            "Select at most 200 rows and 63 columns"
        );
        let snap = s.range_snapshot(i, range).context("Range missing")?;
        Ok(snap
            .rows
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|c| LinkedCell {
                        text: c.text,
                        bold: c.bold,
                        italic: c.italic,
                        color: c.color,
                        fill: c.fill,
                        align: c.align,
                    })
                    .collect()
            })
            .collect())
    }
    fn set_link(&mut self, link: Value, rows: Snapshot, insert: bool) -> Result<()> {
        let id = tag(&link);
        let name = label(&link);
        let (links, changed) = match self {
            File::Word(t) => (
                &mut t.links,
                match rows {
                    Snapshot::Unlink => t.doc.clear_link_tag(&id),
                    Snapshot::Image(bytes, w, h) if insert => {
                        t.doc
                            .insert_linked_image(&id, bytes, "image/png", w, h, &name);
                        t.doc.linked_tags().contains(&id)
                    }
                    Snapshot::Image(bytes, _, _) => {
                        t.doc.update_linked_image(&id, bytes, "image/png")
                    }
                    Snapshot::Table(r) if insert => {
                        t.doc.insert_linked_table(&id, &r);
                        t.doc.linked_tags().contains(&id)
                    }
                    Snapshot::Table(r) => t.doc.update_linked_table(&id, &r),
                },
            ),
            File::Other(n) => {
                let Model::Slides(v) = &mut n.model else {
                    bail!("Select a presentation")
                };
                (
                    &mut n.links,
                    match rows {
                        Snapshot::Unlink => v.clear_link_tag(&id),
                        Snapshot::Image(bytes, w, h) if insert => {
                            v.insert_linked_image(&id, bytes, "image/png", w, h, &name);
                            v.linked_tags().iter().any(|(_, _, s)| s == &id)
                        }
                        Snapshot::Image(bytes, _, _) => {
                            v.update_linked_image(&id, bytes, "image/png")
                        }
                        Snapshot::Table(r) if insert => {
                            v.insert_linked_table(&id, &r, &name);
                            v.linked_tags().iter().any(|(_, _, s)| s == &id)
                        }
                        Snapshot::Table(r) => v.update_linked_table(&id, &r),
                    },
                )
            }
        };
        ensure!(changed, "Could not change the Excel link here");
        if insert {
            links.records.push(link)
        }
        Ok(())
    }
}
/// A linked range or chart as the inspector's Linked Excel section lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkRow {
    pub index: usize,
    pub tag: String,
    pub label: String,
    pub workbook: String,
    pub chart: bool,
    /// Live while its workbook is open, else on disk, else offline, as on main.
    pub status: &'static str,
    pub auto: bool,
    /// The workbook is open or on disk, so it can be opened.
    pub source: bool,
}

impl Workspace {
    /// The active document's links that are still in it.
    pub fn excel_links(&self) -> Vec<LinkRow> {
        let Some(file) = self.tabs.get(self.active) else {
            return vec![];
        };
        let Ok((links, tags)) = file.excel() else {
            return vec![];
        };
        links
            .records
            .iter()
            .enumerate()
            .filter(|(_, l)| tags.contains(&tag(l)))
            .map(|(i, l)| {
                let path = l["workbookPath"].as_str().unwrap_or_default();
                let open = !path.is_empty()
                    && self.tabs.iter().any(|t| {
                        t.workbook().is_some() && t.path().and_then(|p| p.to_str()) == Some(path)
                    });
                // A path the document names is never read for this, as on main.
                let disk = !path.is_empty();
                let label = match l["kind"].as_str() {
                    Some("range") => format!(
                        "{}!{}",
                        l["sheet"].as_str().unwrap_or("?"),
                        l["range"].as_str().unwrap_or("A1")
                    ),
                    _ => l["chartTitle"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            format!("Chart {}", l["chartIndex"].as_u64().unwrap_or(0) + 1)
                        }),
                };
                LinkRow {
                    index: i,
                    tag: tag(l),
                    label,
                    workbook: l["workbookName"].as_str().unwrap_or("Workbook").to_owned(),
                    chart: l["kind"].as_str() == Some("chart"),
                    status: if open {
                        "Live"
                    } else if disk {
                        "On disk"
                    } else {
                        "Offline"
                    },
                    auto: links.watching.contains_key(&i),
                    source: open || disk,
                }
            })
            .collect()
    }
    /// Shows the link's workbook: its tab, or opens it from disk, as main's Source.
    pub fn open_excel_source(
        &mut self,
        index: usize,
        w: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(path) = self
            .tabs
            .get(self.active)
            .and_then(|f| f.excel().ok())
            .and_then(|(links, _)| {
                links.records.get(index)?["workbookPath"]
                    .as_str()
                    .map(std::path::PathBuf::from)
            })
        else {
            return;
        };
        self.open(vec![path], w, cx)
    }
    pub fn excel_menu(&self) -> Vec<(String, String)> {
        let mut entries = vec![];
        if let Some(file) = self.tabs.get(self.active)
            && let Ok((links, tags)) = file.excel()
        {
            for (i, l) in links
                .records
                .iter()
                .enumerate()
                .filter(|(_, l)| tags.contains(&tag(l)))
            {
                if matches!(l["kind"].as_str(), Some("range" | "chart")) {
                    entries.push((
                        format!("Excel refresh {i}"),
                        format!("Refresh {}", label(l)),
                    ));
                    let toggle = if links.watching.contains_key(&i) {
                        "Stop auto-refresh"
                    } else {
                        "Auto-refresh this session"
                    };
                    entries.push((
                        format!("Excel toggle {i}"),
                        format!("{toggle} · {}", label(l)),
                    ));
                }
                entries.push((format!("Excel unlink {i}"), format!("Unlink {}", label(l))));
            }
        }
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(s) = t.workbook()
                && t.path().is_some()
            {
                entries.push((
                    format!("Excel insert {i}"),
                    format!("{} · {}", t.name(), s.selection().range()),
                ));
                for (j, chart) in s.sheets()[s.selection().sheet].charts.iter().enumerate() {
                    let title = chart
                        .title
                        .clone()
                        .unwrap_or_else(|| format!("Chart {}", j + 1));
                    entries.push((
                        format!("Excel chart {i} {j}"),
                        format!("{} · {title}", t.name()),
                    ));
                }
            }
        }
        entries
    }
    // A link in an imported file cannot opt itself in to pulling private data.
    // Only the user can enable a link, and only during this document session.
    pub fn refresh_excel_links(&mut self, host: &mut dyn Measurer) {
        let Some(file) = self.tabs.get(self.active) else {
            return;
        };
        let watching = file
            .links()
            .map(|links| links.watching.keys().copied().collect::<Vec<_>>())
            .unwrap_or_default();
        for i in watching {
            if let Err(e) = self.excel_action(&format!("auto {i}"), host) {
                self.status = format!("Excel refresh paused · {e}");
            }
        }
    }
    pub fn excel_action(&mut self, cmd: &str, host: &mut dyn Measurer) -> Result<()> {
        let mut args = cmd.split_whitespace();
        let action = args.next().context("Choose a link")?;
        let index: usize = args.next().context("Missing Excel link")?.parse()?;
        let target = self
            .tabs
            .get_mut(self.active)
            .context("Select a document")?;
        if matches!(action, "insert" | "chart") {
            let chart = if action == "chart" {
                Some(args.next().context("Select a chart")?.parse()?)
            } else {
                None
            };
            let book = self.tabs.get_mut(index).context("Workbook closed")?;
            let link = book.new_link(chart)?;
            let data = book.snapshot(&link, host)?;
            return self.tabs[self.active].set_link(link, data, true);
        }
        let (links, tags) = target.excel()?;
        let mut link = links.records.get(index).context("Link missing")?.clone();
        if !tags.contains(&tag(&link)) {
            target.links_mut().watching.remove(&index);
            return Ok(());
        }
        if action == "unlink" {
            target.set_link(link, Snapshot::Unlink, false)?;
            target.links_mut().watching.remove(&index);
            return Ok(());
        }
        if action == "toggle" && target.links_mut().watching.remove(&index).is_some() {
            return Ok(());
        }
        let last = target.links_mut().watching.get(&index).copied();
        let path = link["workbookPath"]
            .as_str()
            .context("Missing workbook path")?;
        let book = self
            .tabs
            .iter_mut()
            .find(|t| t.workbook().is_some() && t.path().and_then(|p| p.to_str()) == Some(path))
            .context("Open the linked workbook first")?;
        let File::Other(native) = book else {
            bail!("Open the workbook first")
        };
        let Model::Sheet(sheet) = &native.model else {
            bail!("Select a workbook")
        };
        let revision = (native.disk.hash(), sheet.revision());
        if action == "auto" && Some(revision) == last {
            return Ok(());
        }
        let data = book.snapshot(&link, host)?;
        let target = &mut self.tabs[self.active];
        target.set_link(link.clone(), data, false)?;
        let links = target.links_mut();
        if action == "toggle" || last.is_some() {
            links.watching.insert(index, revision);
        }
        link["lastUpdatedAt"] = json!(time::OffsetDateTime::now_utc().unix_timestamp() * 1000);
        links.records[index] = link;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_engine::measure::FixedMeasurer;
    use office_slides::view::SlidesView;
    #[test]
    fn embedded_excel_chart_round_trips_and_unlinks() -> Result<()> {
        let mut book = SheetsView::blank(office_core::Kind::Sheets);
        let range = Range::parse("A1:B3").unwrap();
        book.paste(0, range, "City\tUnits\nSydney\t12\nPerth\t8", None);
        let index = book
            .add_chart(0, range, office_core::model::ChartKind::Column)
            .context("Chart not created")?;
        let link = json!({"kind":"chart","id":"chart-1","sheet":book.sheets()[0].name,"chartIndex":index,"workbookName":"data.xlsx","workbookPath":"/data.xlsx","autoUpdate":true});
        let mut host = FixedMeasurer::default();
        let Snapshot::Image(png, w, h) = chart_image(&mut book, &link, &mut host)? else {
            unreachable!()
        };
        let pixels = image::load_from_memory(&png)?.into_rgb8();
        assert_eq!(pixels.dimensions(), (w as u32 * 2, h as u32 * 2));
        assert!(pixels.pixels().filter(|p| p.0[0] != p.0[2]).count() > 500);
        let mut deck = SlidesView::blank();
        deck.insert_linked_image(&tag(&link), png.clone(), "image/png", w, h, "Units");
        let mut deck = SlidesView::open_arc(deck.save()?.into())?;
        assert!(deck.update_linked_image(&tag(&link), png.clone(), "image/png"));
        assert!(deck.clear_link_tag(&tag(&link)));
        let mut doc = File::Word(Box::new(crate::Tab::blank()));
        doc.set_link(link.clone(), Snapshot::Image(png, w, h), true)?;
        let bytes = doc.word_mut().unwrap().bytes()?;
        let reopened = crate::Tab::from_bytes(std::path::Path::new("doc.docx"), bytes.into())?;
        assert_eq!(reopened.links.records, std::slice::from_ref(&link));
        assert!(reopened.links.watching.is_empty());
        let mut doc = File::Word(Box::new(reopened));
        doc.set_link(
            link.clone(),
            chart_image(&mut book, &link, &mut host)?,
            false,
        )?;
        doc.set_link(link.clone(), Snapshot::Unlink, false)?;
        let pkg = Package::read_arc(doc.word_mut().unwrap().bytes()?.into())?;
        assert!(!pkg.has(PART));
        assert!(doc.word_mut().unwrap().doc.undo());
        assert_eq!(doc.excel()?.1, vec![tag(&link)]);
        Ok(())
    }
}

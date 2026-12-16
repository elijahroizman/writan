// Keep the same OOXML part and tags as src/links/excelLinks.ts. Only resolve
// explicitly opened workbooks. A document must never cause a path to be read.
use super::{File, Model, Workspace};
use anyhow::{Context, Result, bail, ensure};
use office_core::{model::Range, opc::Package};
use office_engine::text::LinkedCell;
use serde_json::{Value, json};
use std::sync::Arc;

const PART: &str = "writan/excel-links.json";
const PREFIX: &str = "writan:excel-link:";
#[derive(Default)]
pub struct Links(Vec<Value>);

fn tag(link: &Value) -> String {
    format!("{PREFIX}{}", link["id"].as_str().unwrap_or_default())
}
fn label(link: &Value) -> String {
    format!(
        "{} · {}!{}",
        link["workbookName"].as_str().unwrap_or("?"),
        link["sheet"].as_str().unwrap_or("?"),
        link["range"].as_str().unwrap_or("Chart")
    )
}
impl Links {
    pub fn read(bytes: Arc<[u8]>) -> Result<Self> {
        let pkg = Package::read_arc(bytes)?;
        if !pkg.has(PART) {
            return Ok(Self::default());
        }
        let mut data: Value = serde_json::from_slice(pkg.part(PART)?)?;
        ensure!(data["version"] == 1, "Unknown Excel link format");
        Ok(Self(serde_json::from_value(data["links"].take())?))
    }
    // Retain metadata in memory across undo/redo, but never publish paths
    // for deleted tables in a saved copy.
    pub fn write(&self, bytes: Vec<u8>, tags: impl FnOnce() -> Vec<String>) -> Result<Vec<u8>> {
        if self.0.is_empty() {
            return Ok(bytes);
        }
        let tags = tags();
        let links: Vec<_> = self.0.iter().filter(|l| tags.contains(&tag(l))).collect();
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
    fn new_link(&self) -> Result<Value> {
        let s = self.workbook().context("Open a workbook")?;
        let sel = s.selection();
        let sheet = &s.sheets()[sel.sheet].name;
        let path = self
            .path()
            .and_then(|p| p.to_str())
            .context("Save the workbook before linking it")?;
        let now = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
        Ok(
            json!({"id":format!("range-{now}"),"kind":"range","workbookName":self.name(),
        "workbookPath":path,"sheet":sheet,"range":sel.range().to_string(),"autoUpdate":false,"lastUpdatedAt":(now/1000000) as i64}),
        )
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
    fn set_link(
        &mut self,
        link: Value,
        rows: Option<Vec<Vec<LinkedCell>>>,
        insert: bool,
    ) -> Result<()> {
        let id = tag(&link);
        let name = label(&link);
        let (links, changed) = match self {
            File::Word(t) => (
                &mut t.links,
                match rows {
                    None => t.doc.clear_link_tag(&id),
                    Some(r) if insert => {
                        t.doc.insert_linked_table(&id, &r);
                        t.doc.linked_tags().contains(&id)
                    }
                    Some(r) => t.doc.update_linked_table(&id, &r),
                },
            ),
            File::Other(n) => {
                let Model::Slides(v) = &mut n.model else {
                    bail!("Select a presentation")
                };
                (
                    &mut n.links,
                    match rows {
                        None => v.clear_link_tag(&id),
                        Some(r) if insert => {
                            v.insert_linked_table(&id, &r, &name);
                            v.linked_tags().iter().any(|(_, _, s)| s == &id)
                        }
                        Some(r) => v.update_linked_table(&id, &r),
                    },
                )
            }
        };
        ensure!(changed, "Could not change the linked table here");
        if insert {
            links.0.push(link)
        }
        Ok(())
    }
}
impl Workspace {
    pub fn excel_menu(&self) -> Vec<(String, String)> {
        let mut entries = vec![];
        if let Ok((links, tags)) = self.tabs[self.active].excel() {
            for (i, l) in links
                .0
                .iter()
                .enumerate()
                .filter(|(_, l)| tags.contains(&tag(l)))
            {
                if l["kind"] == "range" {
                    entries.push((
                        format!("Excel refresh {i}"),
                        format!("Refresh {}", label(l)),
                    ))
                }
                entries.push((format!("Excel unlink {i}"), format!("Unlink {}", label(l))));
            }
        }
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(s) = t.workbook() {
                entries.push((
                    format!("Excel insert {i}"),
                    format!("{} · {}", t.name(), s.selection().range()),
                ))
            }
        }
        entries
    }
    pub fn excel_action(&mut self, cmd: &str) -> Result<()> {
        let (action, index) = cmd.split_once(' ').context("Choose a link")?;
        let index: usize = index.parse()?;
        let insert = action == "insert";
        let link = if insert {
            self.tabs
                .get(index)
                .context("Workbook closed")?
                .new_link()?
        } else {
            self.tabs[self.active]
                .excel()?
                .0
                .0
                .get(index)
                .context("Link missing")?
                .clone()
        };
        let rows = if action == "unlink" {
            None
        } else {
            let book = if insert {
                &self.tabs[index]
            } else {
                let path = link["workbookPath"]
                    .as_str()
                    .context("Missing workbook path")?;
                self.tabs
                    .iter()
                    .find(|t| {
                        t.workbook().is_some() && t.path().and_then(|p| p.to_str()) == Some(path)
                    })
                    .context("Open the linked workbook first")?
            };
            Some(book.rows(&link)?)
        };
        self.tabs[self.active].set_link(link, rows, insert)
    }
}

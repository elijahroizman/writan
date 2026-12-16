use anyhow::{Result, bail, ensure};
use gpui::AppContext;
use gpui::{App, Entity, Image, ImageFormat, Window};
use gpui_component::input::TextareaState;
use hayro::{
    PixmapSettings, RenderCache, hayro_syntax::Pdf, render, vello_cpu::color::palette::css::WHITE,
};
use office_core::model::{Kind, blocks_text};
use office_engine::style::PaintStyle;
use office_sheets::view::SheetsView;
use office_slides::view::SlidesView;
use office_word::view::WordView;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

pub enum Document {
    Word(Box<WordView>),
    Slides(Box<SlidesView>),
    Sheet(Box<SheetsView>),
    Text(Entity<TextareaState>, String),
    Pdf(Pdf, usize, Arc<Image>),
    Picture(PathBuf),
}

pub struct Tab {
    pub name: String,
    pub doc: Document,
    pub styles: Vec<PaintStyle>,
    pub scroll: f64,
    pub left: f64,
    pub zoom: f64,
}

impl Tab {
    pub fn new(name: String, doc: Document) -> Self {
        Self {
            name,
            doc,
            styles: vec![],
            scroll: 0.,
            left: 0.,
            zoom: 1.,
        }
    }
    pub fn open(path: &Path, window: &mut Window, cx: &mut App) -> Result<Self> {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let read = || std::fs::read(path);
        let doc = match path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_str()
        {
            "docx" => Document::Word(Box::new(WordView::open(&read()?)?)),
            "pptx" => Document::Slides(Box::new(SlidesView::open(&read()?)?)),
            "xlsx" | "csv" => Document::Sheet(Box::new(SheetsView::open(&read()?, &name)?)),
            "md" | "markdown" | "txt" => Document::text(std::fs::read_to_string(path)?, window, cx),
            "pdf" => {
                let pdf = Pdf::new(read()?).map_err(|e| anyhow::anyhow!("{e:?}"))?;
                let image = pdf_page(&pdf, 0)?;
                Document::Pdf(pdf, 0, image)
            }
            "png" | "jpg" | "jpeg" | "webp" | "gif" => Document::Picture(path.to_owned()),
            _ => bail!("Unsupported file type"),
        };
        Ok(Self::new(name, doc))
    }
    pub fn blank(ext: &str, window: &mut Window, cx: &mut App) -> Self {
        let doc = match ext {
            "docx" => Document::Word(Box::new(WordView::blank())),
            "xlsx" => Document::Sheet(Box::new(SheetsView::blank(Kind::Sheets))),
            "pptx" => Document::Slides(Box::new(SlidesView::blank())),
            _ => Document::text(String::new(), window, cx),
        };
        Self::new(format!("Untitled.{ext}"), doc)
    }
}

fn pdf_page(pdf: &Pdf, index: usize) -> Result<Arc<Image>> {
    let page = pdf
        .pages()
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("Missing PDF page"))?;
    let (w, h) = page.render_dimensions();
    ensure!(
        w.is_finite() && h.is_finite() && w > 0. && h > 0.,
        "Invalid PDF page size"
    );
    let scale = (2000. / w.max(h)).min(2.);
    let pixmap = render(
        page,
        &RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    Ok(Arc::new(Image::from_bytes(
        ImageFormat::Png,
        pixmap.into_png()?,
    )))
}

impl Document {
    fn text(value: String, window: &mut Window, cx: &mut App) -> Self {
        Self::Text(
            cx.new(|cx| TextareaState::new(window, cx).default_value(value.clone())),
            value,
        )
    }
    pub fn dirty(&self, cx: &App) -> bool {
        match self {
            Self::Word(v) => v.is_dirty(),
            Self::Slides(v) => v.is_dirty(),
            Self::Sheet(v) => v.is_dirty(),
            Self::Text(v, initial) => v.read(cx).value().as_ref() != initial,
            _ => false,
        }
    }
    pub fn save_copy(&mut self, path: &Path, cx: &App) -> Result<()> {
        let bytes = match self {
            Self::Word(v) => v.save()?,
            Self::Slides(v) => v.save()?,
            Self::Sheet(v) => v.save()?,
            Self::Text(v, _) => v.read(cx).value().as_bytes().to_vec(),
            _ => bail!("Read only"),
        };
        write_new(path, &bytes)?;
        match self {
            Self::Word(v) => v.mark_saved(),
            Self::Slides(v) => v.mark_saved(),
            Self::Sheet(v) => v.mark_saved(),
            Self::Text(_, initial) => *initial = String::from_utf8(bytes)?,
            _ => unreachable!(),
        }
        Ok(())
    }
    pub fn export(&self, path: &Path) -> Result<()> {
        let bytes = match self {
            Self::Word(v) => blocks_text(v.body()).into_bytes(),
            Self::Slides(v) => office_core::convert::slides_text(v.slides()).into_bytes(),
            Self::Sheet(v) => v
                .export_csv()?
                .ok_or_else(|| anyhow::anyhow!("No active sheet"))?,
            _ => bail!("No export for this file"),
        };
        write_new(path, &bytes)
    }
    pub fn step(&mut self, delta: isize) -> Result<()> {
        let next = |i: usize, n: usize| i.saturating_add_signed(delta).min(n.saturating_sub(1));
        match self {
            Self::Pdf(pdf, i, image) => {
                let j = next(*i, pdf.pages().len());
                *image = pdf_page(pdf, j)?;
                *i = j;
            }
            Self::Slides(v) => v.set_active(next(v.selection().active, v.slides().len())),
            Self::Sheet(v) => v.select(next(v.selection().sheet, v.sheets().len()), (0, 0), (0, 0)),
            _ => {}
        }
        Ok(())
    }
}

// Keep this prototype away from originals, even if the system dialog allows replacing them.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    file.write_all(bytes)?;
    file.persist_noclobber(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::model::CellRef;
    use office_engine::measure::FixedMeasurer;

    #[test]
    fn word_undo_and_export_live_edit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut word = WordView::blank();
        word.insert_text("Résumé 世界");
        assert!(word.undo());
        assert!(word.redo());
        let saved = word.save()?;
        let reopened = WordView::open(&saved)?;
        let path = dir.path().join("draft.txt");
        Document::Word(Box::new(word)).export(&path)?;
        assert_eq!(std::fs::read_to_string(path)?, blocks_text(reopened.body()));
        assert!(blocks_text(reopened.body()).contains("Résumé 世界"));
        Ok(())
    }
    #[test]
    fn slide_edit_round_trip() -> Result<()> {
        let mut slides = SlidesView::blank();
        let id = slides.insert_text_box();
        assert!(slides.begin_edit(&mut FixedMeasurer::default(), id, None));
        slides.insert_text("New label");
        let saved = slides.save()?;
        let reopened = SlidesView::open(&saved)?;
        assert!(office_core::convert::slides_text(reopened.slides()).contains("New label"));
        Ok(())
    }
    #[test]
    fn cell_and_formula_round_trip() -> Result<()> {
        let mut sheet = SheetsView::blank(Kind::Sheets);
        sheet.set_input(0, CellRef::new(0, 0), "21");
        sheet.set_input(0, CellRef::new(0, 1), "=A1*2");
        let saved = sheet.save()?;
        let reopened = SheetsView::open(&saved, "numbers.xlsx")?;
        let info = reopened.cell_info(0, CellRef::new(0, 1));
        assert_eq!(info.input, "=A1*2");
        assert_eq!(info.display, "42");
        Ok(())
    }
    #[test]
    fn never_replace_an_original() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("original.docx");
        write_new(&file, b"original")?;
        assert!(write_new(&file, b"replacement").is_err());
        assert_eq!(std::fs::read(file)?, b"original");
        Ok(())
    }
}

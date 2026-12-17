// Pictures going into a Word document, from a file or the clipboard. As on
// main, one far wider than twice the text (a phone photo) is scaled down to
// that: it still shows sharp, and the saved file is a fraction of the size.
use anyhow::{Result, bail};
use image::{ImageFormat, imageops::FilterType};
use std::io::Cursor;

pub struct Picture {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
}

/// The picture to insert for `bytes`, at most `max_width` pixels across.
/// Word reads PNG, JPEG and GIF. Other formats become PNG.
pub fn prepare(bytes: Vec<u8>, max_width: u32) -> Result<Picture> {
    let format = image::guess_format(&bytes)?;
    let keep = match format {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::WebP | ImageFormat::Bmp | ImageFormat::Tiff | ImageFormat::Ico => None,
        _ => bail!("Choose a PNG, JPEG, GIF, WebP, BMP or TIFF picture"),
    };
    let (width, height) =
        image::ImageReader::with_format(Cursor::new(&bytes), format).into_dimensions()?;
    // Animated GIFs keep every frame.
    if let Some(mime) = keep
        && (width <= max_width || format == ImageFormat::Gif)
    {
        return Ok(Picture {
            bytes,
            mime,
            width,
            height,
        });
    }
    let mut img = image::load_from_memory_with_format(&bytes, format)?;
    if img.width() > max_width {
        let h = (img.height() as f64 * max_width as f64 / img.width() as f64).round() as u32;
        img = img.resize_exact(max_width, h.max(1), FilterType::Triangle);
    }
    let (out_format, mime) = if format == ImageFormat::Jpeg {
        (ImageFormat::Jpeg, "image/jpeg")
    } else {
        (ImageFormat::Png, "image/png")
    };
    let mut out = Vec::new();
    if out_format == ImageFormat::Jpeg {
        img.to_rgb8()
            .write_to(&mut Cursor::new(&mut out), out_format)?;
    } else {
        img.write_to(&mut Cursor::new(&mut out), out_format)?;
    }
    Ok(Picture {
        bytes: out,
        mime,
        width: img.width(),
        height: img.height(),
    })
}

impl crate::document::Tab {
    /// Twice the text width in pixels, the most a picture keeps.
    pub fn picture_limit(&self) -> u32 {
        let s = self.doc.page_setup_state();
        let text = (s.page_width_twips - s.margins_twips.left - s.margins_twips.right) / 15;
        2 * if text > 0 { text as u32 } else { 624 }
    }

    pub fn insert_picture(&mut self, bytes: Vec<u8>) -> Result<()> {
        let p = prepare(bytes, self.picture_limit())?;
        self.doc
            .insert_image(p.bytes, p.mime, p.width.into(), p.height.into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(w: u32, h: u32, format: ImageFormat) -> Vec<u8> {
        let mut out = Vec::new();
        image::DynamicImage::new_rgb8(w, h)
            .write_to(&mut Cursor::new(&mut out), format)
            .unwrap();
        out
    }

    #[test]
    fn wide_pictures_shrink_and_other_formats_become_png() {
        let small = prepare(encode(40, 20, ImageFormat::Png), 100).unwrap();
        assert_eq!(
            (small.mime, small.width, small.height),
            ("image/png", 40, 20)
        );
        let wide = prepare(encode(400, 200, ImageFormat::Jpeg), 100).unwrap();
        assert_eq!(
            (wide.mime, wide.width, wide.height),
            ("image/jpeg", 100, 50)
        );
        assert_eq!(image::guess_format(&wide.bytes).unwrap(), ImageFormat::Jpeg);
        let bmp = prepare(encode(30, 30, ImageFormat::Bmp), 100).unwrap();
        assert_eq!(bmp.mime, "image/png");
        assert!(prepare(b"not a picture".to_vec(), 100).is_err());
    }

    #[test]
    fn a_pasted_picture_goes_in_at_the_caret() {
        let mut t = crate::document::Tab::blank();
        t.doc
            .layout(&mut office_engine::measure::FixedMeasurer::default());
        let limit = t.picture_limit();
        assert!(limit > 1000, "{limit}");
        t.insert_picture(encode(3000, 1500, ImageFormat::Png))
            .unwrap();
        t.doc.select_all();
        let img = t.doc.state().image.expect("the picture");
        assert!(img.width_emu > img.height_emu);
        assert!(t.doc.can_undo());
    }
}

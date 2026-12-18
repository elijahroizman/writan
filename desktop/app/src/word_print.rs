// Printing through the system's own print dialog, as main's window.print():
// every page drawn at its true size, as Export PDF draws it. Linux asks the
// desktop's print portal, Windows shows its print dialog and draws the pages
// on the printer, and macOS shows its print panel for the PDF. Without a print
// portal, the PDF opens in the system's viewer, which prints it.
use crate::{Context, File, Host, Window, Workspace};
// The PDF a print dialog or viewer reads. Windows draws the pages itself and
// writes no file.
#[cfg(any(not(windows), test))]
mod spool {
    use anyhow::Result;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    pub const PREFIX: &str = "writan-print-";
    /// A viewer or print job may still read an older copy, so each print gets its
    /// own file and copies older than this are removed.
    pub const KEEP: Duration = Duration::from_secs(3600);

    fn sweep(dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > KEEP);
            if old && e.file_name().to_string_lossy().starts_with(PREFIX) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// Writes the PDF to print under `dir`, keeping the document's name.
    pub fn print_file(dir: &Path, title: &str, pdf: &[u8]) -> Result<PathBuf> {
        sweep(dir);
        let file = tempfile::Builder::new()
            .prefix(&format!("{PREFIX}{title}-"))
            .suffix(".pdf")
            .tempfile_in(dir)?;
        std::fs::write(file.path(), pdf)?;
        let (_, path) = file.keep()?;
        Ok(path)
    }
}
#[cfg(any(not(windows), test))]
use spool::print_file;

impl Workspace {
    pub fn print(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let title = match &*tab {
            File::Word(t) => t.title(),
            File::Other(_) => std::path::Path::new(&tab.name())
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        };
        // Printing needs every page, even while a large document is still opening.
        if let File::Word(t) = &mut *tab {
            t.finish_progressive(&mut Host(w.text_system().clone()));
        }
        let mut host = Host(w.text_system().clone());
        // A PDF opened with its password prints without asking for it again,
        // and Markdown and text print as their PDF export draws them.
        let own = match &*tab {
            File::Other(n) => match &n.model {
                crate::Model::Picture(p) if p.pdf() => Some(p.print_bytes()),
                crate::Model::Source { state, .. } => {
                    let text = state.read(cx).value().to_string();
                    Some(crate::pdf::source_pdf(
                        tab.name(),
                        text.as_bytes(),
                        &mut host,
                    ))
                }
                _ => None,
            },
            File::Word(_) => None,
        };
        let pdf = match own.unwrap_or_else(|| tab.export_pdf(&mut host)) {
            Ok(pdf) => pdf,
            Err(e) => {
                self.status = format!("Couldn't print: {e}");
                return cx.notify();
            }
        };
        self.print_pdf(title, pdf, w, cx);
        cx.notify()
    }

    #[cfg(target_os = "linux")]
    fn print_pdf(&mut self, title: String, pdf: Vec<u8>, w: &mut Window, cx: &mut Context<Self>) {
        let path = match print_file(&std::env::temp_dir(), &title, &pdf) {
            Ok(path) => path,
            Err(e) => {
                self.status = format!("Couldn't print: {e}");
                return;
            }
        };
        let job = cx
            .background_executor()
            .spawn(portal::print(title, path.clone()));
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |a, cx| {
                match result {
                    Ok(()) => {}
                    // No print portal: the viewer prints it, as before.
                    Err(portal::Failure::Unavailable) => cx.open_with_system(&path),
                    Err(portal::Failure::Cancelled) => {}
                    Err(portal::Failure::Other(e)) => a.status = format!("Couldn't print: {e}"),
                }
                cx.notify()
            });
        })
        .detach()
    }

    #[cfg(windows)]
    fn print_pdf(&mut self, title: String, pdf: Vec<u8>, w: &mut Window, cx: &mut Context<Self>) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let owner = HasWindowHandle::window_handle(w)
            .ok()
            .and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(win) => Some(win.hwnd.get()),
                _ => None,
            })
            .unwrap_or(0);
        self.busy = true;
        let job = cx
            .background_executor()
            .spawn(async move { windows::print(owner, &title, &pdf) });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |a, cx| {
                a.busy = false;
                if let Err(e) = result {
                    a.status = format!("Couldn't print: {e}")
                }
                cx.notify()
            });
        })
        .detach()
    }

    #[cfg(target_os = "macos")]
    fn print_pdf(&mut self, title: String, pdf: Vec<u8>, _w: &mut Window, _cx: &mut Context<Self>) {
        let result = print_file(&std::env::temp_dir(), &title, &pdf).and_then(|p| mac::print(&p));
        if let Err(e) = result {
            self.status = format!("Couldn't print: {e}")
        }
    }

    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    fn print_pdf(&mut self, title: String, pdf: Vec<u8>, _w: &mut Window, cx: &mut Context<Self>) {
        match print_file(&std::env::temp_dir(), &title, &pdf) {
            Ok(path) => cx.open_with_system(&path),
            Err(e) => self.status = format!("Couldn't print: {e}"),
        }
    }
}

/// The desktop's print portal (org.freedesktop.portal.Print): its dialog
/// chooses the printer and settings, and the portal prints the PDF.
#[cfg(target_os = "linux")]
mod portal {
    use futures_lite::StreamExt;
    use std::collections::HashMap;
    use std::os::fd::AsFd;
    use std::path::PathBuf;
    use zbus::zvariant::{Fd, OwnedValue, Value};

    pub enum Failure {
        Unavailable,
        Cancelled,
        Other(String),
    }

    const DESKTOP: &str = "org.freedesktop.portal.Desktop";
    const PATH: &str = "/org/freedesktop/portal/desktop";
    const PRINT: &str = "org.freedesktop.portal.Print";

    type Options<'a> = HashMap<&'static str, Value<'a>>;

    fn other(e: impl std::fmt::Display) -> Failure {
        Failure::Other(e.to_string())
    }

    /// A handle token of our own, so the request's path is known before the
    /// call and its answer can't be missed.
    fn token() -> String {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("writan{}_{n}", std::process::id())
    }

    /// Calls a Print portal method and waits for its request's Response.
    async fn ask<B>(
        bus: &zbus::Connection,
        method: &str,
        token: &str,
        body: &B,
    ) -> Result<HashMap<String, OwnedValue>, Failure>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let sender = bus.unique_name().ok_or(Failure::Unavailable)?;
        let sender = sender.trim_start_matches(':').replace('.', "_");
        let path = format!("{PATH}/request/{sender}/{token}");
        let request = zbus::Proxy::new(bus, DESKTOP, path, "org.freedesktop.portal.Request")
            .await
            .map_err(other)?;
        let mut answers = request.receive_signal("Response").await.map_err(other)?;
        bus.call_method(Some(DESKTOP), PATH, Some(PRINT), method, body)
            .await
            .map_err(|e| match method {
                // No portal, or one without printing.
                "PreparePrint" => Failure::Unavailable,
                _ => other(e),
            })?;
        let answer = answers.next().await.ok_or(Failure::Cancelled)?;
        let (code, results): (u32, HashMap<String, OwnedValue>) =
            answer.body().deserialize().map_err(other)?;
        match code {
            0 => Ok(results),
            1 => Err(Failure::Cancelled),
            _ => Err(Failure::Other("The print dialog closed".into())),
        }
    }

    /// The portal's print dialog, then the PDF at `path` printed with its settings.
    pub async fn print(title: String, path: PathBuf) -> Result<(), Failure> {
        let bus = zbus::Connection::session()
            .await
            .map_err(|_| Failure::Unavailable)?;
        let handle = token();
        let options: Options = HashMap::from([
            ("handle_token", Value::from(handle.as_str())),
            ("modal", Value::from(true)),
        ]);
        let prepared = ask(
            &bus,
            "PreparePrint",
            &handle,
            &("", title.as_str(), Options::new(), Options::new(), options),
        )
        .await?;
        let job = prepared
            .get("token")
            .and_then(|v| v.downcast_ref::<u32>().ok())
            .ok_or_else(|| Failure::Other("The print dialog sent no settings".into()))?;
        let file = std::fs::File::open(&path).map_err(other)?;
        let handle = token();
        let options: Options = HashMap::from([
            ("handle_token", Value::from(handle.as_str())),
            ("modal", Value::from(true)),
            ("token", Value::from(job)),
        ]);
        ask(
            &bus,
            "Print",
            &handle,
            &("", title.as_str(), Fd::from(file.as_fd()), options),
        )
        .await
        .map(|_| ())
    }
}

/// Windows' print dialog, then each page drawn on the printer at up to 300 dpi.
#[cfg(windows)]
mod windows {
    use anyhow::{Result, bail};
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteDC, GetDeviceCaps, HDC,
        HORZRES, LOGPIXELSX, LOGPIXELSY, SRCCOPY, StretchDIBits, VERTRES,
    };
    use windows_sys::Win32::Storage::Xps::{
        AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage,
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        PD_NOSELECTION, PD_PAGENUMS, PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW,
        PrintDlgW,
    };

    pub fn print(owner: isize, title: &str, pdf: &[u8]) -> Result<()> {
        let doc =
            hayro::hayro_syntax::Pdf::new(pdf.to_vec()).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let pages = doc.pages();
        let count = pages.len().clamp(1, u16::MAX as usize) as u16;
        // SAFETY: PRINTDLGW is plain data; zero is its documented initial state.
        let mut pd: PRINTDLGW = unsafe { std::mem::zeroed() };
        pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
        pd.hwndOwner = owner as _;
        pd.Flags = PD_RETURNDC | PD_USEDEVMODECOPIESANDCOLLATE | PD_NOSELECTION;
        pd.nMinPage = 1;
        pd.nMaxPage = count;
        pd.nFromPage = 1;
        pd.nToPage = count;
        pd.nCopies = 1;
        // SAFETY: pd is initialised above and lives for the call.
        let chosen = unsafe { PrintDlgW(&mut pd) } != 0;
        let free = |pd: &PRINTDLGW| unsafe {
            if !pd.hDevMode.is_null() {
                GlobalFree(pd.hDevMode);
            }
            if !pd.hDevNames.is_null() {
                GlobalFree(pd.hDevNames);
            }
        };
        if !chosen {
            free(&pd);
            return Ok(());
        }
        let dc: HDC = pd.hDC;
        let (from, to) = if pd.Flags & PD_PAGENUMS != 0 {
            (pd.nFromPage as usize, pd.nToPage as usize)
        } else {
            (1, count as usize)
        };
        let result = draw(dc, title, &doc, from, to);
        // SAFETY: the dialog returned this printer DC for us to release.
        unsafe { DeleteDC(dc) };
        free(&pd);
        result
    }

    fn draw(
        dc: HDC,
        title: &str,
        doc: &hayro::hayro_syntax::Pdf,
        from: usize,
        to: usize,
    ) -> Result<()> {
        let name: Vec<u16> = title.encode_utf16().chain([0]).collect();
        // SAFETY: plain data, zeroed then filled.
        let mut info: DOCINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<DOCINFOW>() as i32;
        info.lpszDocName = name.as_ptr();
        // SAFETY: dc is a printer DC and info lives for the call.
        if unsafe { StartDocW(dc, &info) } <= 0 {
            bail!("The printer didn't start the job")
        }
        let (dpi_x, dpi_y, width, height) = unsafe {
            (
                GetDeviceCaps(dc, LOGPIXELSX as _),
                GetDeviceCaps(dc, LOGPIXELSY as _),
                GetDeviceCaps(dc, HORZRES as _),
                GetDeviceCaps(dc, VERTRES as _),
            )
        };
        let dpi = dpi_x.min(dpi_y).clamp(72, 300) as f32;
        let pages = doc.pages();
        for page in pages.iter().take(to).skip(from.saturating_sub(1)) {
            let scale = dpi / 72.;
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
            let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
            let mut bgra = pixmap.data_as_u8_slice().to_vec();
            for px in bgra.as_chunks_mut::<4>().0 {
                px.swap(0, 2)
            }
            // True size: the page's points at the printer's resolution, fitted to its printable area.
            let (sw, sh) = page.render_dimensions();
            let mut dw = (sw as f64 / 72. * dpi_x as f64) as i32;
            let mut dh = (sh as f64 / 72. * dpi_y as f64) as i32;
            let fit = (width as f64 / dw as f64)
                .min(height as f64 / dh as f64)
                .min(1.);
            dw = (dw as f64 * fit) as i32;
            dh = (dh as f64 * fit) as i32;
            // SAFETY: plain data, zeroed then filled; a negative height is top-down.
            let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: pw,
                biHeight: -ph,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..unsafe { std::mem::zeroed() }
            };
            // SAFETY: the pixel buffer matches the header and outlives the call.
            let ok = unsafe {
                StartPage(dc) > 0
                    && StretchDIBits(
                        dc,
                        0,
                        0,
                        dw,
                        dh,
                        0,
                        0,
                        pw,
                        ph,
                        bgra.as_ptr().cast(),
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    ) != 0
                    && EndPage(dc) > 0
            };
            if !ok {
                unsafe { AbortDoc(dc) };
                bail!("The printer stopped the job")
            }
        }
        unsafe { EndDoc(dc) };
        Ok(())
    }
}

/// The macOS print panel for the PDF, through PDFKit.
#[cfg(target_os = "macos")]
mod mac {
    use anyhow::{Result, bail};
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{msg_send, sel};
    use std::ffi::CString;
    use std::path::Path;

    #[link(name = "PDFKit", kind = "framework")]
    unsafe extern "C" {}

    pub fn print(path: &Path) -> Result<()> {
        let class = |name: &str| {
            AnyClass::get(&CString::new(name).unwrap())
                .ok_or_else(|| anyhow::anyhow!("{name} is missing"))
        };
        let c = CString::new(path.to_string_lossy().as_bytes())?;
        // SAFETY: Foundation, AppKit and PDFKit classes with their documented
        // signatures, on the main thread; nil results are checked.
        unsafe {
            let string: *mut AnyObject =
                msg_send![class("NSString")?, stringWithUTF8String: c.as_ptr()];
            let url: *mut AnyObject = msg_send![class("NSURL")?, fileURLWithPath: string];
            let alloc: *mut AnyObject = msg_send![class("PDFDocument")?, alloc];
            let doc: *mut AnyObject = msg_send![alloc, initWithURL: url];
            if doc.is_null() {
                bail!("The PDF couldn't be read")
            }
            let info: *mut AnyObject = msg_send![class("NSPrintInfo")?, sharedPrintInfo];
            // kPDFPrintPageScaleNone: every page at its true size.
            let op: *mut AnyObject = msg_send![
                doc,
                printOperationForPrintInfo: info,
                scalingMode: 0isize,
                autoRotate: Bool::YES
            ];
            if op.is_null() {
                let _: () = msg_send![doc, release];
                bail!("The print panel couldn't open")
            }
            let _ = sel!(runOperation);
            let _: Bool = msg_send![op, runOperation];
            let _: () = msg_send![doc, release];
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::spool::{KEEP, PREFIX};
    use super::*;
    use anyhow::Result;
    use std::time::Duration;

    #[test]
    fn each_print_gets_its_own_file_and_old_ones_go() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let stale = dir.path().join(format!("{PREFIX}old.pdf"));
        std::fs::write(&stale, b"old")?;
        let past = std::time::SystemTime::now() - KEEP - Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&stale)?
            .set_modified(past)?;
        let mut t = crate::document::Tab::blank();
        t.doc.insert_text("Print me");
        let pdf = t.pdf(&mut office_engine::measure::FixedMeasurer::default())?;
        let a = print_file(dir.path(), "Report", &pdf)?;
        let b = print_file(dir.path(), "Report", &pdf)?;
        assert_ne!(a, b);
        assert!(std::fs::read(&a)?.starts_with(b"%PDF"));
        assert!(!stale.exists());
        assert!(a.file_name().unwrap().to_string_lossy().contains("Report"));
        Ok(())
    }
}

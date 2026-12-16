//! Writan's actions in the file manager's right-click menu: Open in Writan on files and folders,
//! and Open as Word document on a PDF. Each one runs the `writan` command (`command.rs`), so
//! `writan --as docx report.pdf` does the same in a script.
//!
//! - macOS: two Services in Info.plist (`NSServices`). Finder lists them under Quick Actions, or
//!   Services, for the file types they name, and starts Writan to run one. AppKit sends the
//!   files to the object `install` registers, which queues them like any other open.
//! - Windows: verbs under HKCU\Software\Classes that the installer writes and the uninstaller
//!   removes (windows/hooks.nsh). They run `writan.exe --as docx -- "%1"`.
//! - Linux: a Dolphin service menu, Nemo actions and a GNOME Files extension (linux/menus), put
//!   in place by the .deb and .rpm. They run `writan --as docx -- <files>`.

#[cfg(target_os = "macos")]
pub use mac::install;

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::OnceLock;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{define_class, msg_send, ClassType, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSPasteboard, NSPasteboardTypeFileURL};
    use objc2_foundation::{NSString, NSURL};

    use crate::cli::{opens_as, OpenRequest};

    static APP: OnceLock<crate::Services> = OnceLock::new();

    define_class!(
        // The names after `NSMessage` in Info.plist, with `:userData:error:`.
        #[unsafe(super(NSObject))]
        #[name = "WritanServices"]
        struct Services;

        impl Services {
            #[unsafe(method(openInWritan:userData:error:))]
            fn open_in_writan(
                &self,
                pasteboard: &NSPasteboard,
                _data: Option<&NSString>,
                _error: *mut *mut NSString,
            ) {
                deliver(pasteboard, None);
            }

            #[unsafe(method(openAsWord:userData:error:))]
            fn open_as_word(
                &self,
                pasteboard: &NSPasteboard,
                _data: Option<&NSString>,
                _error: *mut *mut NSString,
            ) {
                deliver(pasteboard, Some("docx"));
            }
        }
    );

    fn deliver(pasteboard: &NSPasteboard, as_format: Option<&str>) {
        let Some(app) = APP.get() else {
            return;
        };
        let Some(items) = pasteboard.pasteboardItems() else {
            return;
        };
        let opens: Vec<OpenRequest> = items
            .iter()
            .filter_map(|item| item.stringForType(unsafe { NSPasteboardTypeFileURL }))
            .filter_map(|url| NSURL::URLWithString(&url))
            // Finder can send a file reference URL (file:///.file/id=…): this resolves it.
            .filter_map(|url| url.filePathURL()?.path())
            .map(|path| std::path::PathBuf::from(path.to_string()))
            .map(|path| OpenRequest {
                as_format: as_format.filter(|f| opens_as(&path, f)).map(str::to_string),
                path: path.to_string_lossy().into_owned(),
            })
            .collect();
        let _ = app.emit("open-requested", opens);
    }

    /// Registers the object that answers the Services. Runs while the app finishes launching, so
    /// a Service that started Writan finds it.
    pub fn install(app: &crate::Services) {
        let _ = APP.set(app.clone());
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let services: Retained<Services> = unsafe { msg_send![Services::class(), new] };
        let provider: &AnyObject = &services;
        unsafe { NSApplication::sharedApplication(mtm).setServicesProvider(Some(provider)) };
        // It answers for as long as the app runs.
        std::mem::forget(services);
    }
}

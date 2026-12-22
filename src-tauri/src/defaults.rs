//! Making Writan the app that opens a file type.
//!
//! macOS lets an app set itself as the default handler (Launch Services), so this does it
//! directly. Windows doesn't: since Windows 8 only the user can choose, in Settings. There
//! Writan registers itself as a capable app for its file types and opens its page in
//! Default Apps, where each type is one click.

use serde::Serialize;
use tauri::{AppHandle, Runtime};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DefaultStatus {
    ext: String,
    /// None when this system can't tell (Linux).
    is_default: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetDefaults {
    /// Windows: Settings opened, and the user finishes there.
    opened_settings: bool,
}

/// Windows file classes (ProgIDs) for each extension. Tauri's `generate_context!` strips
/// `bundle.file_associations` to `None` at runtime (`tauri-utils` `ToTokens for BundleConfig`),
/// so runtime lookups and registration cannot rely on `app.config().bundle.file_associations`.
/// Keep in sync with `src-tauri/tauri.conf.json` (verified by unit test below).
#[cfg(any(windows, test))]
const WINDOWS_FILE_ASSOCIATIONS: &[(&str, &str)] = &[
    ("docx", "Word Document"),
    ("docm", "Word Macro-Enabled Document"),
    ("dotx", "Word Template"),
    ("dotm", "Word Macro-Enabled Template"),
    ("pptx", "PowerPoint Presentation"),
    ("ppt", "PowerPoint Presentation"),
    ("pptm", "PowerPoint Macro-Enabled Presentation"),
    ("ppsx", "PowerPoint Slide Show"),
    ("ppsm", "PowerPoint Macro-Enabled Slide Show"),
    ("potx", "PowerPoint Template"),
    ("potm", "PowerPoint Macro-Enabled Template"),
    ("xlsx", "Excel Workbook"),
    ("xlsm", "Excel Macro-Enabled Workbook"),
    ("xltx", "Excel Template"),
    ("xltm", "Excel Macro-Enabled Template"),
    ("csv", "CSV File"),
    ("pdf", "PDF Document"),
    ("md", "Markdown Document"),
    ("markdown", "Markdown Document"),
    ("txt", "Plain Text Document"),
    ("tex", "LaTeX Document"),
    ("png", "PNG Image"),
    ("jpg", "JPEG Image"),
    ("jpeg", "JPEG Image"),
    ("heic", "HEIC Image"),
    ("heif", "HEIF Image"),
    ("webp", "WebP Image"),
    ("avif", "AVIF Image"),
    ("gif", "GIF Image"),
    ("bmp", "BMP Image"),
    ("tif", "TIFF Image"),
    ("tiff", "TIFF Image"),
    ("ico", "Icon"),
    ("svg", "SVG Image"),
    ("emf", "EMF Drawing"),
    ("wmf", "WMF Drawing"),
];

/// The installer's Windows file class (ProgID) for `ext`.
#[cfg(any(windows, test))]
fn file_class(ext: &str) -> Option<&'static str> {
    WINDOWS_FILE_ASSOCIATIONS
        .iter()
        .find_map(|&(e, class)| e.eq_ignore_ascii_case(ext).then_some(class))
}

#[tauri::command]
pub async fn default_apps<R: Runtime>(app: AppHandle<R>, exts: Vec<String>) -> Vec<DefaultStatus> {
    tauri::async_runtime::spawn_blocking(move || {
        exts.into_iter()
            .map(|ext| {
                let is_default = is_default(&app, &ext);
                DefaultStatus { ext, is_default }
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub async fn set_default_apps<R: Runtime>(
    app: AppHandle<R>,
    exts: Vec<String>,
) -> Result<SetDefaults, String> {
    tauri::async_runtime::spawn_blocking(move || set_defaults(&app, &exts))
        .await
        .map_err(|e| e.to_string())?
}

// ── macOS

#[cfg(target_os = "macos")]
fn is_default<R: Runtime>(app: &AppHandle<R>, ext: &str) -> Option<bool> {
    let current = mac::default_handler(ext)?;
    Some(current.eq_ignore_ascii_case(&app.config().identifier))
}

#[cfg(target_os = "macos")]
fn set_defaults<R: Runtime>(app: &AppHandle<R>, exts: &[String]) -> Result<SetDefaults, String> {
    let bundle_id = &app.config().identifier;
    let failed: Vec<&str> = exts
        .iter()
        .filter(|ext| !mac::set_default_handler(ext, bundle_id))
        .map(String::as_str)
        .collect();
    if !failed.is_empty() {
        return Err(format!(
            "macOS didn't make Writan the default for .{}.",
            failed.join(", .")
        ));
    }
    Ok(SetDefaults {
        opened_settings: false,
    })
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, c_void, CStr, CString};

    type CFStringRef = *const c_void;
    const UTF8: u32 = 0x0800_0100;
    const ROLES_ALL: u32 = 0xFFFF_FFFF;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(
            allocator: *const c_void,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFStringGetCString(
            string: CFStringRef,
            buffer: *mut c_char,
            size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(value: *const c_void);
    }

    #[link(name = "CoreServices", kind = "framework")]
    extern "C" {
        fn UTTypeCreatePreferredIdentifierForTag(
            tag_class: CFStringRef,
            tag: CFStringRef,
            conforming_to: CFStringRef,
        ) -> CFStringRef;
        fn LSCopyDefaultRoleHandlerForContentType(
            content_type: CFStringRef,
            role: u32,
        ) -> CFStringRef;
        fn LSSetDefaultRoleHandlerForContentType(
            content_type: CFStringRef,
            role: u32,
            handler: CFStringRef,
        ) -> i32;
    }

    /// An owned CFString, released on drop.
    struct CfString(CFStringRef);

    impl CfString {
        fn new(value: &str) -> Option<Self> {
            let c = CString::new(value).ok()?;
            // SAFETY: `c` is a valid NUL-terminated string for the duration of the call.
            let s = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) };
            (!s.is_null()).then_some(CfString(s))
        }

        fn to_string(&self) -> Option<String> {
            let mut buffer = [0 as c_char; 512];
            // SAFETY: the buffer is writable for its full length.
            let ok = unsafe {
                CFStringGetCString(self.0, buffer.as_mut_ptr(), buffer.len() as isize, UTF8)
            };
            // SAFETY: CFStringGetCString NUL-terminates on success.
            (ok != 0).then(|| {
                unsafe { CStr::from_ptr(buffer.as_ptr()) }
                    .to_string_lossy()
                    .into_owned()
            })
        }
    }

    impl Drop for CfString {
        fn drop(&mut self) {
            // SAFETY: we own this reference (Create/Copy rule).
            unsafe { CFRelease(self.0) }
        }
    }

    /// The type identifier macOS uses for files with this extension (declared or dynamic).
    fn content_type(ext: &str) -> Option<CfString> {
        let class = CfString::new("public.filename-extension")?;
        let tag = CfString::new(ext)?;
        // SAFETY: both strings are valid; the result follows the Create rule.
        let uti =
            unsafe { UTTypeCreatePreferredIdentifierForTag(class.0, tag.0, std::ptr::null()) };
        (!uti.is_null()).then_some(CfString(uti))
    }

    pub fn default_handler(ext: &str) -> Option<String> {
        let uti = content_type(ext)?;
        // SAFETY: `uti` is valid; the result follows the Copy rule.
        let handler = unsafe { LSCopyDefaultRoleHandlerForContentType(uti.0, ROLES_ALL) };
        if handler.is_null() {
            return Some(String::new());
        }
        CfString(handler).to_string()
    }

    pub fn set_default_handler(ext: &str, bundle_id: &str) -> bool {
        let (Some(uti), Some(id)) = (content_type(ext), CfString::new(bundle_id)) else {
            return false;
        };
        // SAFETY: both strings are valid for the call.
        unsafe { LSSetDefaultRoleHandlerForContentType(uti.0, ROLES_ALL, id.0) == 0 }
    }
}

// ── Windows

#[cfg(windows)]
const CAPABILITIES: &str = r"Software\Writan\Capabilities";

#[cfg(windows)]
fn is_default<R: Runtime>(_app: &AppHandle<R>, ext: &str) -> Option<bool> {
    use windows_registry::{CLASSES_ROOT, CURRENT_USER};
    let ours = file_class(ext)?;
    let dotted = format!(".{ext}");
    // The user's choice in Explorer/Settings wins (Windows 11 24H2+ writes UserChoiceLatest\ProgId,
    // older builds write UserChoice); without one, fall back to the class registered for the extension.
    let chosen = CURRENT_USER
        .open(format!(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{dotted}\UserChoiceLatest\ProgId"
        ))
        .and_then(|key| key.get_string("ProgId"))
        .ok()
        .or_else(|| {
            CURRENT_USER
                .open(format!(
                    r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\{dotted}\UserChoice"
                ))
                .and_then(|key| key.get_string("ProgId"))
                .ok()
        })
        .or_else(|| {
            CLASSES_ROOT
                .open(&dotted)
                .and_then(|key| key.get_string(""))
                .ok()
        });
    Some(chosen.is_some_and(|class| class.eq_ignore_ascii_case(ours)))
}

#[cfg(windows)]
fn set_defaults<R: Runtime>(app: &AppHandle<R>, _exts: &[String]) -> Result<SetDefaults, String> {
    use tauri_plugin_opener::OpenerExt;
    use windows_registry::CURRENT_USER;
    fn fail(e: impl std::fmt::Display) -> String {
        format!("Couldn't register Writan with Windows: {e}")
    }
    let caps = CURRENT_USER.create(CAPABILITIES).map_err(fail)?;
    caps.set_string("ApplicationName", "Writan").map_err(fail)?;
    caps.set_string(
        "ApplicationDescription",
        "Word, PowerPoint, PDF, Markdown and text files in one tabbed window",
    )
    .map_err(fail)?;
    // Every type Writan opens, so its Default Apps page lists them all. The user picks the
    // ones they asked for there.
    let assoc = CURRENT_USER
        .create(format!(r"{CAPABILITIES}\FileAssociations"))
        .map_err(fail)?;
    for &(ext, class) in WINDOWS_FILE_ASSOCIATIONS {
        assoc.set_string(format!(".{ext}"), class).map_err(fail)?;
    }
    CURRENT_USER
        .create(r"Software\RegisteredApplications")
        .and_then(|key| key.set_string("Writan", CAPABILITIES))
        .map_err(fail)?;
    // Keep the installer's existing file classes (ProgIDs), so Windows' UserChoice
    // hashes remain valid. Only the displayed application registration changes.
    if let Ok(registered) = CURRENT_USER.create(r"Software\RegisteredApplications") {
        if registered.get_string("Workspace").ok().as_deref()
            == Some(r"Software\Workspace\Capabilities")
        {
            let _ = registered.remove_value("Workspace");
            let _ = CURRENT_USER.remove_tree(r"Software\Workspace\Capabilities");
        }
    }
    let opener = app.opener();
    opener
        .open_url(
            "ms-settings:defaultapps?registeredAppUser=Writan",
            None::<&str>,
        )
        .or_else(|_| opener.open_url("ms-settings:defaultapps", None::<&str>))
        .map_err(|e| format!("Couldn't open Default Apps: {e}"))?;
    Ok(SetDefaults {
        opened_settings: true,
    })
}

// ── Linux

/// MIME type for each extension, kept in sync with `src-tauri/tauri.conf.json` by the unit
/// test below. Linux desktop entries are registered against MIME types rather than extensions.
#[cfg(any(target_os = "linux", test))]
const LINUX_FILE_ASSOCIATIONS: &[(&str, &str)] = &[
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    ("docm", "application/vnd.ms-word.document.macroEnabled.12"),
    (
        "dotx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
    ),
    ("dotm", "application/vnd.ms-word.template.macroEnabled.12"),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("ppt", "application/vnd.ms-powerpoint"),
    (
        "pptm",
        "application/vnd.ms-powerpoint.presentation.macroEnabled.12",
    ),
    (
        "ppsx",
        "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
    ),
    (
        "ppsm",
        "application/vnd.ms-powerpoint.slideshow.macroEnabled.12",
    ),
    (
        "potx",
        "application/vnd.openxmlformats-officedocument.presentationml.template",
    ),
    (
        "potm",
        "application/vnd.ms-powerpoint.template.macroEnabled.12",
    ),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    ("xlsm", "application/vnd.ms-excel.sheet.macroEnabled.12"),
    (
        "xltx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
    ),
    ("xltm", "application/vnd.ms-excel.template.macroEnabled.12"),
    ("csv", "text/csv"),
    ("pdf", "application/pdf"),
    ("md", "text/markdown"),
    ("markdown", "text/markdown"),
    ("txt", "text/plain"),
    ("tex", "text/x-tex"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("heic", "image/heic"),
    ("heif", "image/heif"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("gif", "image/gif"),
    ("bmp", "image/bmp"),
    ("tif", "image/tiff"),
    ("tiff", "image/tiff"),
    ("ico", "image/vnd.microsoft.icon"),
    ("svg", "image/svg+xml"),
    ("emf", "image/emf"),
    ("wmf", "image/wmf"),
];

#[cfg(target_os = "linux")]
fn linux_desktop_file<R: Runtime>(app: &AppHandle<R>) -> String {
    format!(
        "{}.desktop",
        app.config().product_name.as_deref().unwrap_or("Writan")
    )
}

#[cfg(any(target_os = "linux", test))]
fn linux_mime_type(ext: &str) -> Option<&'static str> {
    LINUX_FILE_ASSOCIATIONS
        .iter()
        .find_map(|&(e, mime)| e.eq_ignore_ascii_case(ext).then_some(mime))
}

#[cfg(target_os = "linux")]
fn is_default<R: Runtime>(app: &AppHandle<R>, ext: &str) -> Option<bool> {
    let mime = linux_mime_type(ext)?;
    let output = std::process::Command::new("xdg-mime")
        .args(["query", "default", mime])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim() == linux_desktop_file(app))
}

#[cfg(target_os = "linux")]
fn set_defaults<R: Runtime>(app: &AppHandle<R>, exts: &[String]) -> Result<SetDefaults, String> {
    let mimes: std::collections::BTreeSet<&str> =
        exts.iter().filter_map(|ext| linux_mime_type(ext)).collect();
    if mimes.is_empty() {
        return Err("Writan doesn't know those file types.".into());
    }
    let desktop_file = linux_desktop_file(app);
    let failed: Vec<&str> = mimes
        .into_iter()
        .filter(|mime| {
            std::process::Command::new("xdg-mime")
                .args(["default", desktop_file.as_str(), mime])
                .status()
                .map(|status| !status.success())
                .unwrap_or(true)
        })
        .collect();
    if !failed.is_empty() {
        return Err(format!(
            "Couldn't make Writan the default for {}.",
            failed.join(", ")
        ));
    }
    Ok(SetDefaults {
        opened_settings: false,
    })
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn is_default<R: Runtime>(_app: &AppHandle<R>, _ext: &str) -> Option<bool> {
    None
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn set_defaults<R: Runtime>(_app: &AppHandle<R>, _exts: &[String]) -> Result<SetDefaults, String> {
    Err("Setting default apps isn't supported on this system.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_file_associations_match_tauri_config() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let associations = conf["bundle"]["fileAssociations"].as_array().unwrap();
        let mut expected = Vec::new();
        for assoc in associations {
            let name = assoc["name"].as_str();
            for ext in assoc["ext"].as_array().unwrap() {
                let ext = ext.as_str().unwrap();
                let class = name.unwrap_or(ext);
                expected.push((ext.to_string(), class.to_string()));
                assert_eq!(file_class(ext), Some(class));
                assert_eq!(file_class(&ext.to_uppercase()), Some(class));
            }
        }
        assert_eq!(WINDOWS_FILE_ASSOCIATIONS.len(), expected.len());
    }

    #[test]
    fn linux_file_associations_match_tauri_config() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let associations = conf["bundle"]["fileAssociations"].as_array().unwrap();
        let mut expected = Vec::new();
        for assoc in associations {
            let Some(mime) = assoc["mimeType"].as_str() else {
                continue;
            };
            for ext in assoc["ext"].as_array().unwrap() {
                let ext = ext.as_str().unwrap();
                expected.push((ext.to_string(), mime.to_string()));
                assert_eq!(linux_mime_type(ext), Some(mime));
                assert_eq!(linux_mime_type(&ext.to_uppercase()), Some(mime));
            }
        }
        assert_eq!(LINUX_FILE_ASSOCIATIONS.len(), expected.len());
    }
}

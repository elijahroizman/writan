//! The system's own menus, popped up where the page asks: what a right-click offers, and the menus
//! under the title bar's buttons (`src/lib/systemMenu.ts`). The page says what's in one and runs what
//! was picked. Menus with pictures, and those that stay open to change several things, are the page's.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use muda::{CheckMenuItem, ContextMenu, Menu, MenuItem, PredefinedMenuItem};
use serde::{Deserialize, Serialize};
use tauri::{Runtime, WebviewWindow};
use tokio::sync::oneshot;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    label: String,
    /// Shown beside it, as in "CmdOrCtrl+C". The page answers the keys themselves.
    keys: Option<String>,
    #[serde(default)]
    disabled: bool,
    /// For one that's on or off.
    checked: Option<bool>,
    /// A line above it.
    #[serde(default)]
    separator: bool,
    /// Starts a group under this title.
    heading: Option<String>,
}

/// Says that there was a menu, for an interface that also runs where there's none.
#[derive(Serialize)]
pub struct Shown {
    shown: bool,
}

const ID: &str = "popup";
/// The menu that's open: its number, and who waits for what's picked in it.
static OPEN: Mutex<Option<(u32, oneshot::Sender<usize>)>> = Mutex::new(None);
static LAST: AtomicU32 = AtomicU32::new(0);

/// Takes a click in a menu from here. False for one in the menu bar.
pub fn clicked(id: &str) -> bool {
    let mut parts = id.split(':');
    if parts.next() != Some(ID) {
        return false;
    }
    let number = parts.next().and_then(|n| n.parse::<u32>().ok());
    let item = parts.next().and_then(|n| n.parse::<usize>().ok());
    let Ok(mut open) = OPEN.lock() else {
        return true;
    };
    if let (Some(number), Some(item)) = (number, item) {
        if open.as_ref().is_some_and(|(n, _)| *n == number) {
            if let Some((_, tx)) = open.take() {
                let _ = tx.send(item);
            }
        }
    }
    true
}

/// Shows a menu with its top left corner at `x`, `y` in the page, and waits until it's gone. What was
/// picked goes to the page's `__menuPicked`: a web view lets a page copy only in answer to a click, and
/// takes a script that the app runs for one.
#[tauri::command]
pub async fn popup_menu<R: Runtime>(
    window: WebviewWindow<R>,
    items: Vec<Item>,
    x: f64,
    y: f64,
) -> Result<Shown, String> {
    let number = LAST.fetch_add(1, Ordering::Relaxed);
    let (pick, picked) = oneshot::channel();
    *OPEN.lock().map_err(|e| e.to_string())? = Some((number, pick));
    let (gone, closed) = oneshot::channel();
    let owner = window.clone();
    window
        .run_on_main_thread(move || match build(&items, number) {
            Ok(menu) => show(&owner, menu, &rows(&items), x, y, gone),
            Err(e) => drop(gone.send(Err(e.to_string()))),
        })
        .map_err(|e| e.to_string())?;
    let chose = closed.await.map_err(|e| e.to_string())??;
    // What was clicked comes through the event loop, a moment after the menu goes.
    let wait = Duration::from_secs(if chose { 2 } else { 0 });
    if let Ok(Ok(item)) = tokio::time::timeout(wait, picked).await {
        window
            .eval(format!("window.__menuPicked?.({item})"))
            .map_err(|e| e.to_string())?;
    }
    Ok(Shown { shown: true })
}

/// Pastes where the cursor is, as the keys do. A page can't by itself: a web view keeps the clipboard
/// from it, or asks first.
#[tauri::command]
pub fn paste_here<R: Runtime>(webview: tauri::Webview<R>) -> Result<bool, String> {
    webview
        .with_webview(|view| {
            #[cfg(target_os = "macos")]
            {
                let _ = view;
                if let Some(mtm) = objc2::MainThreadMarker::new() {
                    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
                    unsafe { app.sendAction_to_from(objc2::sel!(paste:), None, None) };
                }
            }
            #[cfg(target_os = "linux")]
            {
                use webkit2gtk::WebViewExt;
                view.inner().execute_editing_command("Paste");
            }
            #[cfg(windows)]
            unsafe {
                use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
                use windows_core::w;
                if let Ok(view) = view.controller().CoreWebView2() {
                    let done =
                        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
                    let _ = view.CallDevToolsProtocolMethod(
                        w!("Input.dispatchKeyEvent"),
                        w!(r#"{"type":"rawKeyDown","commands":["paste"]}"#),
                        &done,
                    );
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(true)
}

fn build(items: &[Item], number: u32) -> muda::Result<Menu> {
    let menu = Menu::new();
    // An "&" on its own would underline the letter after it.
    let plain = |label: &str| label.replace('&', "&&");
    for (i, item) in items.iter().enumerate() {
        if has_line(i, item) {
            menu.append(&PredefinedMenuItem::separator())?;
        }
        if let Some(heading) = &item.heading {
            menu.append(&MenuItem::new(plain(heading), false, None))?;
        }
        let id = format!("{ID}:{number}:{i}");
        // Keys the menu can't show leave the item without them.
        let keys = item.keys.as_deref().and_then(|k| k.parse().ok());
        match item.checked {
            Some(on) => menu.append(&CheckMenuItem::with_id(
                id,
                plain(&item.label),
                !item.disabled,
                on,
                keys,
            ))?,
            None => menu.append(&MenuItem::with_id(
                id,
                plain(&item.label),
                !item.disabled,
                keys,
            ))?,
        }
    }
    Ok(menu)
}

/// Whether an item has a line above it.
fn has_line(at: usize, item: &Item) -> bool {
    at > 0 && (item.separator || item.heading.is_some())
}

/// The keys on each row of the menu, lines and headings included.
fn rows(items: &[Item]) -> Vec<Option<&str>> {
    let mut rows = Vec::new();
    for (i, item) in items.iter().enumerate() {
        rows.resize(
            rows.len() + has_line(i, item) as usize + item.heading.is_some() as usize,
            None,
        );
        rows.push(item.keys.as_deref());
    }
    rows
}

/// "CmdOrCtrl+Shift+K" as GTK writes it: "<Control><Shift>k".
#[cfg(target_os = "linux")]
fn gtk_keys(keys: &str) -> String {
    let (held, key) = match keys.strip_suffix("++") {
        Some(held) => (held, "+"),
        None => keys.rsplit_once('+').unwrap_or(("", keys)),
    };
    let held: String = held
        .split('+')
        .filter(|k| !k.is_empty())
        .map(|k| match k {
            "CmdOrCtrl" | "Ctrl" => "<Control>",
            "Alt" => "<Alt>",
            _ => "<Shift>",
        })
        .collect();
    let key = match key.chars().next() {
        Some(c) if key.chars().count() == 1 && !c.is_alphanumeric() => {
            gtk::gdk::keys::Key::from_unicode(c)
                .name()
                .map_or(String::new(), Into::into)
        }
        _ if key.len() == 1 => key.to_lowercase(),
        _ => key.to_owned(),
    };
    format!("{held}{key}")
}

/// Tells the page that the button it saw go down came up. The menu took that, and WebKit ignores the
/// next click while it thinks one is down. It's outside the window, so it clicks nothing.
#[cfg(target_os = "macos")]
fn let_go<R: Runtime>(window: &WebviewWindow<R>, held: usize) {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSWindow};
    let kind = match held {
        0 => return,
        b if b & 2 != 0 => NSEventType::RightMouseUp,
        b if b & 1 != 0 => NSEventType::LeftMouseUp,
        _ => return,
    };
    let Ok(window) = window.ns_window() else {
        return;
    };
    let window = unsafe { &*window.cast::<NSWindow>() };
    let up = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        objc2_foundation::NSPoint::new(-1.0, -1.0),
        NSEventModifierFlags::empty(),
        objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        0,
        1,
        0.0,
    );
    if let Some(up) = up {
        window.sendEvent(&up);
    }
}

/// Draws menus dark or light as Writan is. Windows only asks what the system is, and has no public call
/// for anything else: these two are the ones its own apps use. Before Windows 10 1903 they're missing
/// or do something else, and menus there are light.
#[cfg(windows)]
fn match_theme(dark: bool) {
    use std::sync::LazyLock;
    use windows::Wdk::System::SystemServices::RtlGetVersion;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
    use windows_core::{w, PCSTR};
    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemes = unsafe extern "system" fn();
    static THEMES: LazyLock<Option<(SetPreferredAppMode, FlushMenuThemes)>> =
        LazyLock::new(|| unsafe {
            let mut version = OSVERSIONINFOW {
                dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
                ..Default::default()
            };
            if RtlGetVersion(&mut version).is_err() || version.dwBuildNumber < 18362 {
                return None;
            }
            let uxtheme = LoadLibraryW(w!("uxtheme.dll")).ok()?;
            let set = GetProcAddress(uxtheme, PCSTR(135 as *const u8))?;
            let flush = GetProcAddress(uxtheme, PCSTR(136 as *const u8))?;
            Some((
                std::mem::transmute::<unsafe extern "system" fn() -> isize, SetPreferredAppMode>(
                    set,
                ),
                std::mem::transmute::<unsafe extern "system" fn() -> isize, FlushMenuThemes>(flush),
            ))
        });
    const DARK: i32 = 2;
    const LIGHT: i32 = 3;
    if let Some((set, flush)) = *THEMES {
        unsafe {
            set(if dark { DARK } else { LIGHT });
            flush();
        }
    }
}

/// Shows it, and says when it's gone: false when it's certain that nothing was picked.
#[cfg(not(target_os = "linux"))]
fn show<R: Runtime>(
    window: &WebviewWindow<R>,
    menu: Menu,
    _keys: &[Option<&str>],
    x: f64,
    y: f64,
    gone: oneshot::Sender<Result<bool, String>>,
) {
    #[cfg(target_os = "macos")]
    let chose = window.ns_view().map(|view| {
        // A Mac puts the first row there, and the menu's edge above it, so the pointer would be on it.
        let at = muda::dpi::Position::Logical((x, y + 5.0).into());
        let held = objc2_app_kit::NSEvent::pressedMouseButtons();
        let chose = unsafe { menu.show_context_menu_for_nsview(view, Some(at)) };
        let_go(window, held);
        chose
    });
    #[cfg(windows)]
    let chose = window.hwnd().map(|hwnd| {
        let at = muda::dpi::Position::Logical((x, y).into());
        match_theme(window.theme().is_ok_and(|t| t == tauri::Theme::Dark));
        unsafe { menu.show_context_menu_for_hwnd(hwnd.0 as isize, Some(at)) }
    });
    let _ = gone.send(chose.map_err(|e| e.to_string()));
}

/// Shows it, and says when it's gone, and whether something was picked. muda's own way waits for that
/// in a loop that never ends when GTK can't show the menu, such as while another app holds the pointer.
#[cfg(target_os = "linux")]
fn show<R: Runtime>(
    window: &WebviewWindow<R>,
    menu: Menu,
    keys: &[Option<&str>],
    x: f64,
    y: f64,
    gone: oneshot::Sender<Result<bool, String>>,
) {
    use gtk::glib::translate::ToGlibPtr;
    use gtk::{gdk, glib, prelude::*};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    thread_local! {
        /// The last one, kept until the next: a pick comes through it once it's gone.
        static LAST_MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    }

    let gone = Rc::new(Cell::new(Some(gone)));
    let answer = move |gone: &Cell<Option<oneshot::Sender<_>>>, with| {
        if let Some(gone) = gone.take() {
            let _ = gone.send(with);
        }
    };
    let Some((parent, place)) = window
        .gtk_window()
        .ok()
        .and_then(|w| w.window().map(|place| (w, place)))
    else {
        return answer(&gone, Err("The window is gone".into()));
    };
    let popup = menu.gtk_context_menu();
    let picked = Rc::new(Cell::new(false));
    for (row, keys) in popup.children().iter().zip(keys) {
        let Some(row) = row.downcast_ref::<gtk::MenuItem>() else {
            continue;
        };
        let was = picked.clone();
        row.connect_activate(move |_| was.set(true));
        // GTK leaves the keys out of a menu that isn't in the window's menu bar.
        let label = row
            .child()
            .and_then(|c| c.downcast::<gtk::AccelLabel>().ok());
        if let (Some(label), Some(keys)) = (label, keys) {
            let (key, held) = gtk::accelerator_parse(&gtk_keys(keys));
            label.set_accel(key, held);
        }
    }
    let done = gone.clone();
    popup.connect_selection_done(move |_| answer(&done, Ok(picked.get())));
    // It also goes with its window, and then that's all it says. Otherwise the pick comes after this.
    let hidden = gone.clone();
    popup.connect_hide(move |_| {
        let hidden = hidden.clone();
        glib::timeout_add_local_once(Duration::from_millis(500), move || {
            answer(&hidden, Ok(false))
        });
    });
    // Without a time, GTK takes the release of the button that opened the menu for a click outside it.
    let mut press = gdk::Event::new(gdk::EventType::ButtonPress);
    press.set_device(
        place
            .display()
            .default_seat()
            .and_then(|seat| seat.pointer())
            .as_ref(),
    );
    let raw: *mut gdk::ffi::GdkEvent = press.to_glib_none().0;
    unsafe { (*raw).button.time = (glib::monotonic_time() / 1000) as u32 };
    popup.set_property("attach-widget", &parent);
    popup.popup_at_rect(
        &place,
        &gdk::Rectangle::new(x as i32, y as i32, 0, 0),
        gdk::Gravity::NorthWest,
        gdk::Gravity::NorthWest,
        Some(&press),
    );
    if !popup.is_visible() {
        answer(&gone, Err("GTK couldn't show the menu".into()));
    }
    LAST_MENU.with(|last| last.replace(Some(menu)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_goes_to_the_menu_it_was_in() {
        assert!(!clicked("save"), "the menu bar's own");
        let (tx, mut rx) = oneshot::channel();
        *OPEN.lock().unwrap() = Some((7, tx));
        assert!(clicked("popup:6:1"), "one from a menu that's gone is taken");
        assert!(rx.try_recv().is_err(), "but it isn't this one's");
        assert!(clicked("popup:7:3"));
        assert_eq!(rx.try_recv(), Ok(3));
    }

    #[test]
    fn keys_stay_on_their_own_rows() {
        let items: Vec<Item> = serde_json::from_str(
            r#"[{"label":"Cut","keys":"CmdOrCtrl+X"},{"label":"Paste","separator":true,"keys":"CmdOrCtrl+V"},{"label":"Text","heading":"Shown"}]"#,
        )
        .unwrap();
        assert_eq!(
            rows(&items),
            [
                Some("CmdOrCtrl+X"),
                None,
                Some("CmdOrCtrl+V"),
                None,
                None,
                None
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gtk_gets_keys_its_way() {
        assert_eq!(gtk_keys("CmdOrCtrl+Shift+K"), "<Control><Shift>k");
        assert_eq!(gtk_keys("CmdOrCtrl+Alt+\\"), "<Control><Alt>backslash");
        assert_eq!(gtk_keys("F11"), "F11");
    }
}

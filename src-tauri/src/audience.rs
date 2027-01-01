//! The slideshow's second window: presenter view shows the slides full screen on another screen
//! while Writan's own window keeps the notes, the timer and the next slide.
//!
//! The page opens it with `window.open`, so both windows are one page: the main window's code draws
//! straight into this one (src/editors/pptx/audience.ts), and nothing is loaded or sent twice. The
//! window has no permissions of its own.

use tauri::webview::{NewWindowFeatures, NewWindowResponse};
use tauri::{
    AppHandle, Manager, Monitor, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

const LABEL: &str = "audience";
/// What the page opens. Any other new window is refused, as it is without a handler. It can't say
/// more: WebKitGTK loads an address with a `#` again, and what the page drew is gone.
const ADDRESS: &str = "about:blank";

/// Answers `window.open` in the main window. With one screen there's nowhere to put the window, so
/// it's refused, and the page keeps the slides in its own.
pub fn open<R: Runtime>(
    app: &AppHandle<R>,
    url: &str,
    features: NewWindowFeatures,
) -> NewWindowResponse<R> {
    if url != ADDRESS {
        return NewWindowResponse::Deny;
    }
    close(app);
    let Some(main) = app.get_webview_window("main") else {
        return NewWindowResponse::Deny;
    };
    let Some((index, screen)) = other_screen(&main) else {
        return NewWindowResponse::Deny;
    };
    match build(app, &main, features, index, &screen) {
        Ok(window) => NewWindowResponse::Create { window },
        Err(e) => {
            eprintln!("writan: couldn't open the slideshow's window: {e}");
            NewWindowResponse::Deny
        }
    }
}

/// Closes it, if it's open. The page that drew it has gone or reloaded.
pub fn close<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}

/// Closes it with Writan's own window, which would leave it over the other screen and the app running.
pub fn follow<R: Runtime>(main: &WebviewWindow<R>) {
    let app = main.app_handle().clone();
    main.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            close(&app);
        }
    });
}

/// The first screen Writan's window isn't on, and its place in the system's list.
fn other_screen<R: Runtime>(main: &WebviewWindow<R>) -> Option<(usize, Monitor)> {
    let here = main.current_monitor().ok().flatten()?;
    let screens = main.available_monitors().ok()?;
    screens
        .into_iter()
        .enumerate()
        .find(|(_, s)| s.position() != here.position())
}

fn build<R: Runtime>(
    app: &AppHandle<R>,
    main: &WebviewWindow<R>,
    features: NewWindowFeatures,
    index: usize,
    screen: &Monitor,
) -> tauri::Result<WebviewWindow<R>> {
    let address = ADDRESS.parse().map_err(|_| tauri::Error::WindowNotFound)?;
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::External(address));
    #[cfg(windows)]
    let builder = crate::window_state::system_scrollbars(builder);
    let window = builder
        .window_features(features)
        .title(format!("{} Slideshow", crate::identity::APP))
        .decorations(false)
        .skip_taskbar(true)
        .background_color(tauri::window::Color(0, 0, 0, 255))
        .visible(false)
        .focused(false)
        .build()?;
    // In real pixels: screens can have different scales, and the builder reads the main one's.
    window.set_position(*screen.position())?;
    window.set_size(*screen.size())?;
    window.show()?;
    fill_screen(&window, index)?;
    // The keys and the presenter's buttons are in the main window.
    main.set_focus()?;
    Ok(window)
}

/// Full screen on the screen it was put on. Wayland places windows itself, so it's told which one.
#[cfg(target_os = "linux")]
fn fill_screen<R: Runtime>(window: &WebviewWindow<R>, index: usize) -> tauri::Result<()> {
    use gtk::prelude::*;
    let gtk_window = window.gtk_window()?;
    match gtk::gdk::Screen::default() {
        Some(screen) => gtk_window.fullscreen_on_monitor(&screen, index as i32),
        None => gtk_window.fullscreen(),
    }
    Ok(())
}

/// On a Mac without a space of its own: that would black out the other screens when "Displays have
/// separate Spaces" is off.
#[cfg(not(target_os = "linux"))]
fn fill_screen<R: Runtime>(window: &WebviewWindow<R>, _index: usize) -> tauri::Result<()> {
    window.set_simple_fullscreen(true)
}

//! Windows 11's Snap Layouts, the window arrangements that show over the maximize button. Windows
//! offers them only over what it takes for a maximize button, and Writan's is part of the page. So
//! while the pointer is on the page's button, an invisible window of Writan's own lies over it and
//! answers for it. What a click does is up to the page, since a slideshow or a dialog opened from the
//! keyboard can cover the button while the pointer rests there.

/// Puts the window over the maximize button, `x`, `y`, `width` and `height` in real pixels of the
/// main window. It goes when the pointer does. The page hears `maximize-button` with `hover`,
/// `press`, `click` or `leave`, since the pointer isn't on its own button meanwhile.
#[cfg(windows)]
#[tauri::command]
pub fn cover_maximize_button<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), String> {
    use tauri::Emitter;
    let parent = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    cover::SAY.get_or_init(|| {
        let window = window.clone();
        Box::new(move |state| drop(window.emit("maximize-button", state)))
    });
    // A window belongs to the thread that made it, and this one's parent is the main thread's.
    window
        .run_on_main_thread(move || {
            if let Err(e) = cover::show(parent, x, y, width, height) {
                eprintln!("writan: couldn't cover the maximize button: {e}");
            }
        })
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
#[tauri::command]
pub fn cover_maximize_button() {}

#[cfg(windows)]
mod cover {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;

    use windows::core::{w, Result, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// How often it looks whether the pointer is still there, in milliseconds.
    const LOOK: u32 = 50;
    const CLASS: PCWSTR = w!("WRITAN_MAXIMIZE_BUTTON");

    type Say = Box<dyn Fn(&str) + Send + Sync>;
    /// Tells the page what the pointer does.
    pub static SAY: OnceLock<Say> = OnceLock::new();
    static PRESSED: AtomicBool = AtomicBool::new(false);

    fn say(state: &str) {
        if let Some(say) = SAY.get() {
            say(state);
        }
    }

    pub fn show(parent: isize, x: i32, y: i32, width: i32, height: i32) -> Result<()> {
        let parent = HWND(parent as _);
        unsafe {
            let window = match FindWindowExW(Some(parent), None, CLASS, PCWSTR::null()) {
                Ok(window) => window,
                Err(_) => {
                    // Registering it a second time fails, and changes nothing.
                    RegisterClassExW(&WNDCLASSEXW {
                        cbSize: size_of::<WNDCLASSEXW>() as u32,
                        lpfnWndProc: Some(answer),
                        lpszClassName: CLASS,
                        ..Default::default()
                    });
                    let style = WS_CHILD | WS_CLIPSIBLINGS;
                    CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        CLASS,
                        PCWSTR::null(),
                        style,
                        x,
                        y,
                        width,
                        height,
                        Some(parent),
                        None,
                        None,
                        None,
                    )?
                }
            };
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(window, Some(HWND_TOP), x, y, width, height, flags)?;
            // Windows' own word that the pointer left comes at once, before it has noticed the window
            // under it, and not at all if it had left by then.
            SetTimer(Some(window), 1, LOOK, None);
        }
        say("hover");
        Ok(())
    }

    unsafe fn under_pointer(window: HWND) -> bool {
        let mut at = POINT::default();
        GetCursorPos(&mut at).is_ok() && WindowFromPoint(at) == window
    }

    unsafe extern "system" fn answer(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_NCHITTEST => return LRESULT(HTMAXBUTTON as isize),
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
                PRESSED.store(true, Ordering::Relaxed);
                say("press");
                return LRESULT(0);
            }
            WM_NCLBUTTONUP => {
                if PRESSED.swap(false, Ordering::Relaxed) {
                    say("click");
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                if under_pointer(window) {
                    return LRESULT(0);
                }
                let _ = KillTimer(Some(window), 1);
                PRESSED.store(false, Ordering::Relaxed);
                let _ = ShowWindow(window, SW_HIDE);
                say("leave");
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(window, message, wparam, lparam)
    }
}

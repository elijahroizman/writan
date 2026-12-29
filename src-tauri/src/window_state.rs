//! Where the main window opens, and remembering it for next time.
//!
//! Sizes are kept in logical pixels and positions relative to their screen. A size in physical
//! pixels means nothing without its screen's scale: 1320x860 on a Mac's own screen is 2640x1720
//! physical pixels, which fills an ordinary monitor.
//!
//! The first half is plain geometry, tested with made-up screens. It works in desktop units, the
//! ones the system lays its screens out in: points on macOS and Linux, physical pixels on Windows.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Monitor, PhysicalPosition, PhysicalSize,
    Position, Runtime, Size, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

/// The size of a window nobody has resized yet, in logical pixels. A document fits between both
/// side panels, and the desktop still shows around it on a 14-inch MacBook Pro (1512x982).
const DEFAULT_SIZE: (f64, f64) = (1100.0, 780.0);
/// `DEFAULT_SIZE` through 1.1, which filled that screen from the menu bar to the Dock.
const OLD_DEFAULT_SIZE: (f64, f64) = (1320.0, 860.0);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    /// Equal to within the pixel or so that rounding costs.
    fn is(&self, other: &Rect) -> bool {
        [
            self.x - other.x,
            self.y - other.y,
            self.width - other.width,
            self.height - other.height,
        ]
        .iter()
        .all(|d| d.abs() < 2.0)
    }

    /// The nearest rectangle to this one that lies inside `area`.
    fn fit(&self, area: &Rect) -> Rect {
        let width = self.width.min(area.width);
        let height = self.height.min(area.height);
        // Grouped so that rounding can't put a limit below `area.x`, which makes `clamp` panic.
        Rect {
            x: self.x.clamp(area.x, area.x + (area.width - width)),
            y: self.y.clamp(area.y, area.y + (area.height - height)),
            width,
            height,
        }
    }

    fn larger_than(&self, area: &Rect) -> bool {
        self.width >= area.width + 2.0 || self.height >= area.height + 2.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Screen {
    full: Rect,
    /// Without the menu bar, Dock or taskbar.
    usable: Rect,
    /// Desktop units in a logical pixel: 1, or the screen's scale on Windows.
    unit: f64,
}

impl Screen {
    fn is(&self, other: &Screen) -> bool {
        self.full.is(&other.full) && self.unit == other.unit
    }
}

/// The window as saved: its place when it isn't maximized, and whether it was.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Saved {
    width: f64,
    height: f64,
    /// From the corner of the screen's usable area.
    left: f64,
    top: f64,
    /// The whole screen, to know it again.
    screen: Rect,
    maximized: bool,
    fullscreen: bool,
}

impl Saved {
    fn new(frame: &Rect, screen: &Screen) -> Saved {
        Saved {
            width: frame.width / screen.unit,
            height: frame.height / screen.unit,
            left: (frame.x - screen.usable.x) / screen.unit,
            top: (frame.y - screen.usable.y) / screen.unit,
            screen: screen.full,
            maximized: false,
            fullscreen: false,
        }
    }

    /// The same place at today's default size, if this is the old one that nobody resized.
    /// `screen`: the one it was saved on, if it's still there.
    fn without_old_default(self, screen: Option<&Screen>) -> Saved {
        let (width, height) = OLD_DEFAULT_SIZE;
        let is = |w: f64, h: f64| (self.width - w).abs() < 2.0 && (self.height - h).abs() < 2.0;
        // A smaller screen cut it to fit.
        let is_cut = |s: &Screen| {
            is(
                width.min(s.usable.width / s.unit),
                height.min(s.usable.height / s.unit),
            )
        };
        if !is(width, height) && !screen.is_some_and(is_cut) {
            return self;
        }
        let (new_width, new_height) = DEFAULT_SIZE;
        Saved {
            width: new_width,
            height: new_height,
            left: self.left + (self.width - new_width) / 2.0,
            top: self.top + (self.height - new_height) / 2.0,
            ..self
        }
    }
}

/// Where to open: where it was if that screen is still there, else in the middle of `primary`.
fn opening(saved: Option<&Saved>, screens: &[Screen], primary: Screen) -> (Rect, Screen) {
    // Plugging in a monitor can move the origin, so the same screen may have a new position.
    let known = saved.and_then(|s| {
        screens
            .iter()
            .find(|screen| screen.full.is(&s.screen))
            .or_else(|| {
                screens.iter().find(|screen| {
                    let moved = Rect {
                        x: s.screen.x,
                        y: s.screen.y,
                        ..screen.full
                    };
                    moved.is(&s.screen)
                })
            })
            .copied()
    });
    let saved = saved.map(|s| s.without_old_default(known.as_ref()));
    let screen = known.unwrap_or(primary);
    let (width, height) = saved.map_or(DEFAULT_SIZE, |s| (s.width, s.height));
    let (area, unit) = (screen.usable, screen.unit);
    let (width, height) = (width * unit, height * unit);
    let (x, y) = match saved.filter(|_| known.is_some()) {
        Some(s) => (area.x + s.left * unit, area.y + s.top * unit),
        None => (
            area.x + (area.width - width) / 2.0,
            area.y + (area.height - height) / 2.0,
        ),
    };
    let frame = Rect {
        x,
        y,
        width,
        height,
    };
    (frame.fit(&area), screen)
}

#[derive(Debug, PartialEq)]
enum Change {
    /// Leave the window where the person put it.
    Keep,
    Maximize,
    Fit(Rect),
}

/// What to do with a window at `frame` on `on`, last seen on `before`.
fn change(
    before: &Screen,
    was_maximized: bool,
    maximized: bool,
    frame: &Rect,
    on: &Screen,
    screens: &[Screen],
) -> Change {
    if !screens.iter().any(|s| s.is(before)) {
        // Its screen was unplugged, or has a new resolution.
        return if was_maximized {
            Change::Maximize
        } else {
            Change::Fit(frame.fit(&on.usable))
        };
    }
    // Leaving a maximized window can bring back a size from a bigger screen.
    if was_maximized && !maximized && frame.larger_than(&on.usable) {
        return Change::Fit(frame.fit(&on.usable));
    }
    Change::Keep
}

/// The file tauri-plugin-window-state kept until 1.2, in physical pixels.
#[cfg_attr(target_os = "macos", allow(dead_code))]
#[derive(Deserialize)]
struct Legacy {
    width: f64,
    height: f64,
    x: f64,
    y: f64,
    prev_x: f64,
    prev_y: f64,
    maximized: bool,
    fullscreen: bool,
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
impl Legacy {
    /// `scale` is the primary screen's.
    fn upgrade(&self, screens: &[Screen], primary: Screen, scale: f64) -> Option<Saved> {
        if self.width < 1.0 || self.height < 1.0 {
            return None;
        }
        // A maximized window's x and y are the screen's corner.
        let (x, y) = if self.maximized {
            (self.prev_x, self.prev_y)
        } else {
            (self.x, self.y)
        };
        let to_desktop = primary.unit / scale;
        let frame = Rect {
            x: x * to_desktop,
            y: y * to_desktop,
            width: self.width * to_desktop,
            height: self.height * to_desktop,
        };
        let holds = |s: &&Screen| {
            let f = s.full;
            (f.x..f.x + f.width).contains(&frame.x) && (f.y..f.y + f.height).contains(&frame.y)
        };
        let screen = screens.iter().find(holds).copied().unwrap_or(primary);
        Some(Saved {
            maximized: self.maximized,
            fullscreen: self.fullscreen,
            ..Saved::new(&frame, &screen)
        })
    }
}

/// How long the window must hold still before it is looked at. Zooming, unplugging a screen and
/// dragging all send a stream of events with sizes nobody chose.
const SETTLE: Duration = Duration::from_millis(250);

struct Tracker {
    file: Option<PathBuf>,
    /// The compositor places and sizes the window: only its size is restored.
    tiled: bool,
    now: Mutex<Now>,
    /// Counts window events, to see when they stop.
    events: AtomicU64,
}

struct Now {
    saved: Saved,
    screen: Screen,
    /// Where Writan last put the window to fit. macOS calls any window that fills the screen
    /// maximized, this one too.
    fitted: Option<Rect>,
}

impl Tracker {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self, saved: &Saved) {
        let Some(file) = &self.file else { return };
        if let (Some(dir), Ok(json)) = (file.parent(), serde_json::to_vec(saved)) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(file, json);
        }
    }
}

fn screen_from(monitor: &Monitor) -> Screen {
    let scale = monitor.scale_factor();
    let (unit, to_desktop) = if cfg!(windows) {
        (scale, 1.0)
    } else {
        (1.0, 1.0 / scale)
    };
    let rect = |p: PhysicalPosition<i32>, s: PhysicalSize<u32>| Rect {
        x: f64::from(p.x) * to_desktop,
        y: f64::from(p.y) * to_desktop,
        width: f64::from(s.width) * to_desktop,
        height: f64::from(s.height) * to_desktop,
    };
    let area = monitor.work_area();
    Screen {
        full: rect(*monitor.position(), *monitor.size()),
        usable: rect(area.position, area.size),
        unit,
    }
}

/// The window's outer frame, in desktop units.
fn frame_of<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<Rect> {
    let to_desktop = if cfg!(windows) {
        1.0
    } else {
        1.0 / window.scale_factor()?
    };
    let (position, size) = (window.outer_position()?, window.outer_size()?);
    Ok(Rect {
        x: f64::from(position.x) * to_desktop,
        y: f64::from(position.y) * to_desktop,
        width: f64::from(size.width) * to_desktop,
        height: f64::from(size.height) * to_desktop,
    })
}

fn set_frame<R: Runtime>(window: &WebviewWindow<R>, frame: &Rect) -> tauri::Result<()> {
    let position: Position = if cfg!(windows) {
        PhysicalPosition::new(frame.x, frame.y).into()
    } else {
        LogicalPosition::new(frame.x, frame.y).into()
    };
    // Twice: on Windows, arriving on a screen with another scale resizes the window and its edges,
    // and it may only count as there once it has its new size.
    for _ in 0..2 {
        window.set_position(position)?;
        window.set_size(inner_size(window, frame)?)?;
    }
    // Resizing may have moved the corner.
    window.set_position(position)
}

/// What to pass to `set_size` for the window's outside to be as big as `frame`.
fn inner_size<R: Runtime>(window: &WebviewWindow<R>, frame: &Rect) -> tauri::Result<Size> {
    // `set_size` is for the inside of the window. On macOS that leaves out the title bar, though
    // it is drawn over the page and `inner_size` counts it.
    let (extra_width, extra_height) = if cfg!(target_os = "macos") {
        let bar = window.inner_position()?.y - window.outer_position()?.y;
        (0.0, f64::from(bar) / window.scale_factor()?)
    } else if cfg!(windows) {
        let (outer, inner) = (window.outer_size()?, window.inner_size()?);
        (
            f64::from(outer.width) - f64::from(inner.width),
            f64::from(outer.height) - f64::from(inner.height),
        )
    } else {
        (0.0, 0.0)
    };
    let (width, height) = (frame.width - extra_width, frame.height - extra_height);
    Ok(if cfg!(windows) {
        PhysicalSize::new(width, height).into()
    } else {
        LogicalSize::new(width, height).into()
    })
}

/// Creates the main window, hidden. `show` gives it its place.
pub fn create<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .ok_or(tauri::Error::WindowNotFound)?;
    let handle = app.clone();
    let mut builder = WebviewWindowBuilder::from_config(app, config)?.title(crate::identity::APP);
    if crate::identity::DEV_COPY {
        // For a changed interface, which isn't built knowing it (`isDevCopy` in lib/platform.ts).
        builder = builder.initialization_script("window.__writanDevCopy = true;");
    }
    builder
        .visible(false)
        .on_new_window(move |url, features| crate::audience::open(&handle, url.as_str(), features))
        .build()
}

/// Puts the window in its place and shows it. `remember`: restore the last place, and keep it up
/// to date. `tiled`: Hyprland decides where the window goes.
pub fn show<R: Runtime>(
    window: &WebviewWindow<R>,
    remember: bool,
    tiled: bool,
) -> tauri::Result<()> {
    if let Err(e) = place(window, remember, tiled) {
        eprintln!("writan: couldn't place the window: {e}");
    }
    window.show()?;
    window.set_focus()?;
    let saved = window
        .try_state::<Arc<Tracker>>()
        .map(|t| t.now().saved)
        .filter(|s| s.fullscreen);
    match saved {
        // macOS maximizes a little later, and forgets to if the window is fullscreen by then.
        Some(s) if s.maximized && cfg!(target_os = "macos") => {
            let window = window.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(SETTLE).await;
                let _ = window.set_fullscreen(true);
            });
            Ok(())
        }
        Some(_) => window.set_fullscreen(true),
        None => Ok(()),
    }
}

fn place<R: Runtime>(window: &WebviewWindow<R>, remember: bool, tiled: bool) -> tauri::Result<()> {
    let monitors = window.available_monitors()?;
    let Some(primary) = window.primary_monitor()?.or(monitors.first().cloned()) else {
        return Ok(());
    };
    let screens: Vec<Screen> = monitors.iter().map(screen_from).collect();
    let main_screen = screen_from(&primary);
    let dir = window.path().app_config_dir().ok().filter(|_| remember);
    let file = dir.as_ref().map(|d| d.join("window.json"));
    let saved = file
        .as_ref()
        .and_then(|f| serde_json::from_slice::<Saved>(&std::fs::read(f).ok()?).ok());
    // A Mac's old file can't be trusted: nothing in it says which scale its size was for, and a
    // window that had outgrown its screen was saved as maximized.
    #[cfg(not(target_os = "macos"))]
    let saved = saved.or_else(|| {
        let old = std::fs::read(dir?.join(".window-state.json")).ok()?;
        serde_json::from_slice::<std::collections::HashMap<String, Legacy>>(&old)
            .ok()?
            .get("main")?
            .upgrade(&screens, main_screen, primary.scale_factor())
    });

    let (frame, screen) = opening(saved.as_ref(), &screens, main_screen);
    let maximized = !tiled && saved.is_some_and(|s| s.maximized);
    if tiled {
        window.set_size(LogicalSize::new(frame.width, frame.height))?;
    } else {
        set_frame(window, &frame)?;
    }
    if maximized {
        window.maximize()?;
    }
    if !remember {
        return Ok(());
    }

    let tracker = Arc::new(Tracker {
        file,
        tiled,
        now: Mutex::new(Now {
            saved: Saved {
                maximized,
                fullscreen: saved.is_some_and(|s| s.fullscreen),
                ..Saved::new(&frame, &screen)
            },
            screen,
            fitted: (!maximized).then_some(frame),
        }),
        events: AtomicU64::new(0),
    });
    window.manage(tracker.clone());
    let watched = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Moved(_)
        | WindowEvent::Resized(_)
        | WindowEvent::ScaleFactorChanged { .. } => settle_soon(&watched, &tracker),
        WindowEvent::CloseRequested { .. } => settle(&watched, &tracker),
        _ => {}
    });
    Ok(())
}

fn settle_soon<R: Runtime>(window: &WebviewWindow<R>, tracker: &Arc<Tracker>) {
    // The first event of a stream waits for the rest of it.
    if tracker.events.fetch_add(1, Ordering::Relaxed) > 0 {
        return;
    }
    let (window, tracker) = (window.clone(), tracker.clone());
    tauri::async_runtime::spawn(async move {
        let mut seen = 1;
        loop {
            tokio::time::sleep(SETTLE).await;
            match tracker
                .events
                .compare_exchange(seen, 0, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(newer) => seen = newer,
            }
        }
        let app = window.app_handle().clone();
        let _ = app.run_on_main_thread(move || settle(&window, &tracker));
    });
}

/// Fits the window if its screen went away, and saves where it is.
fn settle<R: Runtime>(window: &WebviewWindow<R>, tracker: &Tracker) {
    let mut now = tracker.now();
    let before = now.saved;
    if let Err(e) = look(window, tracker.tiled, &mut now) {
        eprintln!("writan: couldn't read the window's place: {e}");
    }
    if now.saved != before {
        tracker.write(&now.saved);
    }
}

fn look<R: Runtime>(window: &WebviewWindow<R>, tiled: bool, now: &mut Now) -> tauri::Result<()> {
    now.saved.fullscreen = window.is_fullscreen()?;
    if window.is_minimized()? {
        return Ok(());
    }
    let Some(monitor) = window.current_monitor()? else {
        return Ok(());
    };
    let on = screen_from(&monitor);
    // Its size isn't worth keeping. `now.screen` stays too, so a window that comes back to other
    // screens than it left is fitted then.
    if now.saved.fullscreen {
        now.saved.screen = on.full;
        return Ok(());
    }
    let screens: Vec<Screen> = window
        .available_monitors()?
        .iter()
        .map(screen_from)
        .collect();
    let mut frame = frame_of(window)?;
    now.fitted = now.fitted.filter(|f| f.is(&frame));
    let filled_by_us = cfg!(target_os = "macos") && now.fitted.is_some();
    let mut maximized = window.is_maximized()? && !filled_by_us;
    if !tiled {
        match change(
            &now.screen,
            now.saved.maximized,
            maximized,
            &frame,
            &on,
            &screens,
        ) {
            Change::Keep => {}
            Change::Maximize => {
                if !maximized {
                    window.maximize()?;
                }
                maximized = true;
            }
            Change::Fit(fitted) => {
                if !fitted.is(&frame) {
                    set_frame(window, &fitted)?;
                }
                now.fitted = Some(fitted);
                frame = fitted;
                maximized = false;
            }
        }
    }
    now.screen = on;
    if maximized {
        now.saved.maximized = true;
        // It may have been moved to another screen while maximized: open on that one.
        now.saved.screen = on.full;
    } else {
        now.saved = Saved::new(&frame, &on);
    }
    Ok(())
}

/// Before the app quits: the last change may not have settled.
pub fn save_on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let (Some(window), Some(tracker)) = (
        app.get_webview_window("main"),
        app.try_state::<Arc<Tracker>>(),
    ) {
        settle(&window, &tracker);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// A screen whose menu bar takes 30 at the top and whose Dock takes 70 at the bottom.
    fn screen(x: f64, y: f64, width: f64, height: f64) -> Screen {
        Screen {
            full: rect(x, y, width, height),
            usable: rect(x, y + 30.0, width, height - 100.0),
            unit: 1.0,
        }
    }

    fn inside(frame: &Rect, area: &Rect) -> bool {
        frame.x >= area.x
            && frame.y >= area.y
            && frame.x + frame.width <= area.x + area.width
            && frame.y + frame.height <= area.y + area.height
    }

    fn macbook() -> Screen {
        screen(0.0, 0.0, 1470.0, 956.0)
    }

    fn monitor() -> Screen {
        screen(1470.0, -200.0, 2560.0, 1440.0)
    }

    #[test]
    fn a_normal_window_stays_normal_on_a_monitor_with_another_scale() {
        // Windows' desktop units are physical pixels, so scale shows up there.
        let laptop = Screen {
            full: rect(0.0, 0.0, 2880.0, 1920.0),
            usable: rect(0.0, 0.0, 2880.0, 1820.0),
            unit: 2.0,
        };
        let ordinary = Screen {
            full: rect(0.0, 0.0, 2560.0, 1440.0),
            usable: rect(0.0, 0.0, 2560.0, 1392.0),
            unit: 1.0,
        };
        let saved = Saved::new(&rect(100.0, 50.0, 2400.0, 1600.0), &laptop);
        assert_eq!((saved.width, saved.height), (1200.0, 800.0));
        let (frame, _) = opening(Some(&saved), &[ordinary], ordinary);
        assert_eq!((frame.width, frame.height), (1200.0, 800.0));
        let (back, _) = opening(Some(&saved), &[laptop], laptop);
        assert_eq!(back, rect(100.0, 50.0, 2400.0, 1600.0));
    }

    #[test]
    fn a_window_saved_at_the_old_default_gets_todays() {
        // Its Dock left less than 860, so the old window was made to fit.
        let mac = screen(0.0, 0.0, 1512.0, 940.0);
        let old = Saved::new(&rect(40.0, 30.0, 1320.0, 840.0), &mac);
        let (frame, _) = opening(Some(&old), &[mac], mac);
        assert_eq!(frame, rect(150.0, 60.0, 1100.0, 780.0));
        let resized = rect(96.0, 30.0, 1320.0, 700.0);
        let saved = Saved::new(&resized, &mac);
        assert_eq!(opening(Some(&saved), &[mac], mac).0, resized);
    }

    #[test]
    fn reopens_where_it_was() {
        let frame = rect(2000.0, 100.0, 1500.0, 900.0);
        let saved = Saved::new(&frame, &monitor());
        let (again, on) = opening(Some(&saved), &[macbook(), monitor()], macbook());
        assert_eq!((again, on), (frame, monitor()));
    }

    #[test]
    fn opens_inside_the_only_screen_left() {
        let saved = Saved::new(&rect(1500.0, -150.0, 2400.0, 1300.0), &monitor());
        let (frame, _) = opening(Some(&saved), &[macbook()], macbook());
        assert_eq!(frame, macbook().usable);
        let saved = Saved::new(&rect(3000.0, 500.0, 800.0, 600.0), &monitor());
        let (frame, _) = opening(Some(&saved), &[macbook()], macbook());
        assert_eq!((frame.width, frame.height), (800.0, 600.0));
        assert!(inside(&frame, &macbook().usable));
    }

    #[test]
    fn fits_when_its_monitor_is_unplugged() {
        let big = rect(0.0, 30.0, 2400.0, 1300.0);
        let got = change(&monitor(), false, false, &big, &macbook(), &[macbook()]);
        assert_eq!(got, Change::Fit(macbook().usable));
        // macOS already shrank it to fill the screen, and calls that maximized.
        let filled = macbook().usable;
        let got = change(&monitor(), false, true, &filled, &macbook(), &[macbook()]);
        assert_eq!(got, Change::Fit(filled));
    }
}

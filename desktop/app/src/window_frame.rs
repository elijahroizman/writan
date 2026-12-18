// The window's frame, as main's: on Windows and Linux the window is
// frameless, and the menus and window buttons sit in the tab strip, so the
// top of the window is one strip, as on a Mac. Linux needs the app to draw
// its own resize edges then, and to give X11 its icon. On Omarchy Hyprland
// tiles the window, so the strip neither moves it nor shows window buttons.
use gpui::{
    AnyElement, CursorStyle, Decorations, InteractiveElement, IntoElement, MouseButton,
    ParentElement, ResizeEdge, Styled, Window, WindowDecorations, div, px,
};
use std::sync::Arc;

/// How wide the edges that resize the window are.
const EDGE: f32 = 6.;

/// Whether this is Omarchy, where Hyprland tiles windows. Looked up once.
pub fn tiled() -> bool {
    static TILED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TILED.get_or_init(|| writan_services::omarchy::current_dir().is_some())
}

/// The decorations to ask for: the app's own, except on macOS, where the
/// title bar is transparent and the system draws the traffic lights.
pub fn decorations() -> Option<WindowDecorations> {
    cfg!(target_os = "linux").then_some(WindowDecorations::Client)
}

/// The app icon for X11, which shows it in the task bar and the window
/// switcher. Other systems take it from the app bundle or the executable.
pub fn icon() -> Option<Arc<image::RgbaImage>> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    // Settings' choice, in the theme's colors: the override Writan writes for the launcher.
    let chosen = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/share")))
        .map(|d| d.join("icons/hicolor/128x128/apps/writan.png"))
        .and_then(|p| std::fs::read(p).ok());
    let bundled = include_bytes!("../../services/icons/128x128.png");
    [chosen.as_deref(), Some(&bundled[..])]
        .into_iter()
        .flatten()
        .find_map(|png| image::load_from_memory_with_format(png, image::ImageFormat::Png).ok())
        .map(|i| Arc::new(i.to_rgba8()))
}

/// Whether the tab strip shows window buttons and moves the window.
pub fn window_buttons() -> bool {
    !cfg!(target_os = "macos") && !(cfg!(target_os = "linux") && tiled())
}

/// The edges that resize a frameless window, over everything else.
pub fn resize_edges(window: &Window) -> Option<AnyElement> {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return None;
    };
    if window.is_maximized() || window.is_fullscreen() || tiling.is_tiled() {
        return None;
    }
    let edge = |e: ResizeEdge, cursor: CursorStyle| {
        div()
            .absolute()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(e)
            })
    };
    let w = px(EDGE);
    Some(
        div()
            .absolute()
            .inset_0()
            .child(
                edge(ResizeEdge::Top, CursorStyle::ResizeUpDown)
                    .top_0()
                    .left(w)
                    .right(w)
                    .h(w),
            )
            .child(
                edge(ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                    .bottom_0()
                    .left(w)
                    .right(w)
                    .h(w),
            )
            .child(
                edge(ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                    .left_0()
                    .top(w)
                    .bottom(w)
                    .w(w),
            )
            .child(
                edge(ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                    .right_0()
                    .top(w)
                    .bottom(w)
                    .w(w),
            )
            .child(
                edge(ResizeEdge::TopLeft, CursorStyle::ResizeUpLeftDownRight)
                    .top_0()
                    .left_0()
                    .size(w),
            )
            .child(
                edge(ResizeEdge::TopRight, CursorStyle::ResizeUpRightDownLeft)
                    .top_0()
                    .right_0()
                    .size(w),
            )
            .child(
                edge(ResizeEdge::BottomLeft, CursorStyle::ResizeUpRightDownLeft)
                    .bottom_0()
                    .left_0()
                    .size(w),
            )
            .child(
                edge(ResizeEdge::BottomRight, CursorStyle::ResizeUpLeftDownRight)
                    .bottom_0()
                    .right_0()
                    .size(w),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_linux_icon_decodes() {
        if cfg!(target_os = "linux") {
            let icon = super::icon().expect("icon");
            assert_eq!(icon.dimensions(), (128, 128));
        }
    }
}

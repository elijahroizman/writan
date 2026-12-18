// Which theme is used in light and in dark, and the appearance itself, as
// main's src/state/appearance.ts and the theme in src/state/workspace.ts.
// Themes come from three places: the built-in ones, the user's own (kept in
// the preferences) and the themes folder, where people and their agents
// publish them (desktop/services/src/themes.rs). On Omarchy, Omarchy's theme
// in use is one more, and it is used until another is picked.
use crate::{
    Workspace,
    theme::{self, Appearance, Mode, OMARCHY_THEME_ID, ThemeDef},
};
use gpui::{App, AppContext as _, Context, Window, WindowAppearance};
use std::path::PathBuf;

#[derive(Default)]
pub struct Themes {
    /// The themes folder's, newest read.
    pub published: Vec<ThemeDef>,
    pub omarchy: Option<ThemeDef>,
    pub dir: Option<PathBuf>,
    /// The theme editor's draft, shown in place of the theme in use.
    pub preview: Option<(ThemeDef, Appearance)>,
    /// What the Omarchy icon was last told, so it changes only when needed.
    pub omarchy_icon: Option<bool>,
    /// The system's appearance, as the window last reported it.
    pub system_dark: bool,
    /// Omarchy's theme is showing: the app takes Omarchy's monospace font, as main does.
    pub monospace: bool,
    /// The app icon last set: its variant and drawing, so it changes only when needed.
    pub app_icon: Option<(String, Option<String>)>,
    /// The themes folder and Omarchy's palette as last read, to tell when either changed.
    pub(crate) seen: Looks,
}

/// Cheap signatures of the themes folder and of Omarchy's palette file.
#[derive(Default, Clone)]
pub(crate) struct Looks {
    folder: writan_services::themes::Signature,
    omarchy: writan_services::themes::Signature,
}

impl Looks {
    fn take(dir: Option<&std::path::Path>, omarchy: Option<&std::path::Path>) -> Self {
        Self {
            folder: dir.and_then(writan_services::themes::signature),
            omarchy: omarchy.and_then(writan_services::omarchy::signature),
        }
    }
    /// Whether `now` differs. A missing palette is Omarchy mid-switch, not a change yet.
    fn changed(&self, now: &Self) -> bool {
        (now.folder.is_some() && now.folder != self.folder)
            || (now.omarchy.is_some() && now.omarchy != self.omarchy)
    }
}

impl Themes {
    /// Built-in, then Omarchy's, then published, then the user's own. A
    /// custom theme with a published one's id wins.
    pub fn all(&self, custom: &[ThemeDef]) -> Vec<ThemeDef> {
        let mut all = theme::presets();
        all.extend(self.omarchy.clone());
        all.extend(
            self.published
                .iter()
                .filter(|t| !custom.iter().any(|c| c.id == t.id))
                .cloned(),
        );
        all.extend(custom.iter().cloned());
        all
    }
}

/// The theme with `id`, or Writan's own.
pub fn by_id(all: &[ThemeDef], id: &str) -> ThemeDef {
    all.iter()
        .find(|t| t.id == id)
        .cloned()
        .unwrap_or_else(|| theme::presets().remove(0))
}

pub fn system_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

impl Workspace {
    /// The appearance showing now: the one picked, or the system's.
    pub fn appearance(&self) -> Appearance {
        match self.prefs.theme_mode {
            Mode::Light => Appearance::Light,
            Mode::Dark => Appearance::Dark,
            Mode::System if self.themes.system_dark => Appearance::Dark,
            Mode::System => Appearance::Light,
        }
    }

    pub fn all_themes(&self) -> Vec<ThemeDef> {
        self.themes.all(&self.prefs.custom_themes)
    }

    /// The theme showing now, and in which appearance.
    pub fn shown_theme(&self) -> (ThemeDef, Appearance) {
        if let Some(preview) = &self.themes.preview {
            return preview.clone();
        }
        let mode = self.appearance();
        let id = match mode {
            Appearance::Light => &self.prefs.theme_light,
            Appearance::Dark => &self.prefs.theme_dark,
        };
        (by_id(&self.all_themes(), id), mode)
    }

    /// Puts the theme's colors in use, in the app and in gpui-component's
    /// widgets, and draws the window again when they changed.
    pub fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (def, mode) = self.shown_theme();
        self.themes.monospace = def.omarchy;
        let colors = theme::colors(&def, mode);
        let changed = theme::set(colors);
        self.sync_pdf_pages();
        if changed {
            sync_widgets(&colors, cx);
            set_window_theme(self.prefs.theme_mode, window);
            window.refresh();
        }
        self.sync_omarchy_icon(cx);
        self.sync_app_icon(window, cx);
    }

    /// The window, Dock and launcher icon: the tile Settings picks, in the theme's colors
    /// when its accent isn't the brand's blue, as main's startAppIcon. Drawn off the main
    /// thread; the theme editor's draft waits until it's saved.
    pub fn sync_app_icon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.themes.preview.is_some() {
            return;
        }
        let (def, mode) = self.shown_theme();
        let variant = self.prefs.app_icon.clone();
        let svg = theme::app_icon_svg(&def, mode, &variant, cfg!(target_os = "macos"));
        let key = Some((variant.clone(), svg.clone()));
        let first = self.themes.app_icon.is_none();
        if self.themes.app_icon == key {
            return;
        }
        self.themes.app_icon = key;
        if !needs_icon(first, &variant, svg.is_some()) {
            return;
        }
        cx.spawn_in(window, async move |_, cx| {
            let png = match svg {
                Some(svg) => cx
                    .background_spawn(async move { draw_icon(&svg) })
                    .await
                    .map(|png| {
                        use base64::Engine;
                        base64::engine::general_purpose::STANDARD.encode(png)
                    }),
                None => None,
            };
            let _ = cx.update(|window, _| {
                let owner = window_owner(window);
                if let Err(e) = writan_services::icon::set_app_icon(owner, &variant, png.as_deref())
                {
                    eprintln!("App icon: {e}")
                }
            });
        })
        .detach();
    }

    /// PDF pages turn dark with the app, unless Settings keeps real pages.
    pub fn sync_pdf_pages(&self) {
        let c = theme::c();
        crate::paint::dark::set_pages_dark(c.dark && !self.prefs.real_pages);
        let dark = c.dark && !self.prefs.real_pages && !self.prefs.pdf_real_pages;
        crate::paint::dark::set_pdf_dark(
            dark.then(|| (crate::paint::dark::page(), crate::paint::dark::ink())),
        );
    }

    /// Picks the theme for one appearance, or both when `mode` is None.
    pub fn use_theme(
        &mut self,
        id: &str,
        mode: Option<Appearance>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if mode != Some(Appearance::Dark) {
            self.prefs.theme_light = id.into();
        }
        if mode != Some(Appearance::Light) {
            self.prefs.theme_dark = id.into();
        }
        self.prefs.theme_picked = true;
        self.save_preferences();
        self.apply_theme(window, cx)
    }

    pub fn set_theme_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.theme_mode = mode;
        self.save_preferences();
        self.apply_theme(window, cx)
    }

    /// Main's Switch theme (⇧⌘L): the other of light and dark, fixed from then on.
    pub fn toggle_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.appearance() {
            Appearance::Light => Mode::Dark,
            Appearance::Dark => Mode::Light,
        };
        self.set_theme_mode(next, window, cx)
    }

    /// Adds a theme of the user's own, or replaces the one with its id.
    pub fn save_theme(&mut self, mut def: ThemeDef, window: &mut Window, cx: &mut Context<Self>) {
        def.custom = true;
        def.published = false;
        def.omarchy = false;
        match self.prefs.custom_themes.iter_mut().find(|t| t.id == def.id) {
            Some(t) => *t = def,
            None => self.prefs.custom_themes.push(def),
        }
        self.save_preferences();
        self.apply_theme(window, cx)
    }

    /// Deletes one of the user's own themes, or a published theme's file.
    pub fn remove_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let custom = self.prefs.custom_themes.iter().any(|t| t.id == id);
        if custom {
            self.prefs.custom_themes.retain(|t| t.id != id);
        } else if let Some(dir) = &self.themes.dir
            && let Err(e) = writan_services::themes::remove(dir, id)
        {
            self.status = e;
            return;
        }
        for slot in [&mut self.prefs.theme_light, &mut self.prefs.theme_dark] {
            if slot == id {
                *slot = theme::DEFAULT_THEME_ID.into()
            }
        }
        self.save_preferences();
        self.read_themes(window, cx);
    }

    /// Reads the themes folder and Omarchy's palette again. Files that aren't
    /// valid themes are left out.
    pub fn read_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let services = writan_services::Services::new(|_, _| {});
        let Ok(dir) = writan_services::themes::dir(&services) else {
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        self.themes.seen = Looks::take(
            Some(&dir),
            writan_services::omarchy::current_dir().as_deref(),
        );
        self.themes.published = writan_services::themes::read_folder(&dir)
            .into_iter()
            .filter(|entry| theme::is_theme_id(&entry.id))
            .filter_map(|entry| {
                let mut def = theme::parse_theme_file(&entry.text, &entry.id).ok()?;
                def.id = entry.id;
                def.published = true;
                Some(def)
            })
            .collect();
        self.themes.dir = Some(dir);
        // Mid-switch Omarchy's palette can be missing for a moment; the last
        // one stays until the new one is read.
        if let Some(palette) = writan_services::omarchy::read()
            && let Some(def) = theme::omarchy_theme(&palette.colors, palette.light_mode_file)
        {
            self.themes.omarchy = Some(def);
            if !self.prefs.theme_picked {
                self.prefs.theme_light = OMARCHY_THEME_ID.into();
                self.prefs.theme_dark = OMARCHY_THEME_ID.into();
            }
        }
        self.apply_theme(window, cx);
    }

    /// Reads the themes again when the folder or Omarchy's theme changed:
    /// each time the window comes to the front, as a theme file is edited in
    /// another app, and on Omarchy every 2 seconds, as its theme switches while
    /// Writan stays in the back. Main watched both folders with the notify
    /// crate; comparing a few files' sizes and times does the same for less.
    pub fn watch_themes(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.reread_themes(window, cx)
            }
        })
        .detach();
        let Some(current) = writan_services::omarchy::current_dir() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let current = current.clone();
                let palette = cx
                    .background_executor()
                    .spawn(async move { writan_services::omarchy::signature(&current) })
                    .await;
                let Ok(changed) = this.update(cx, |this, _| {
                    palette.is_some() && palette != this.themes.seen.omarchy
                }) else {
                    return;
                };
                if changed
                    && this
                        .update_in(cx, |this, window, cx| this.read_themes(window, cx))
                        .is_err()
                {
                    return;
                }
            }
        })
        .detach();
    }

    fn reread_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Looks::take(
            self.themes.dir.as_deref(),
            writan_services::omarchy::current_dir().as_deref(),
        );
        if self.themes.seen.changed(&now) {
            self.read_themes(window, cx)
        }
    }

    /// On Omarchy, Writan's icon follows the Omarchy theme, as main's
    /// syncOmarchyIcon.
    fn sync_omarchy_icon(&mut self, cx: &mut Context<Self>) {
        if self.themes.omarchy.is_none() || self.themes.preview.is_some() {
            return;
        }
        let (def, _) = self.shown_theme();
        let on = def.id == OMARCHY_THEME_ID;
        if self.themes.omarchy_icon == Some(on) {
            return;
        }
        self.themes.omarchy_icon = Some(on);
        cx.background_spawn(async move {
            let _ = writan_services::remote::client::run(async move {
                writan_services::omarchy_icons::omarchy_icon(
                    writan_services::Services::new(|_, _| {}),
                    on,
                )
                .await;
                Ok::<(), String>(())
            })
            .await;
        })
        .detach();
    }
}

/// gpui-component's text boxes, menus and scroll bars in the theme's colors.
fn sync_widgets(c: &theme::Colors, cx: &mut App) {
    use gpui_component::{Theme, ThemeMode};
    Theme::change(
        if c.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    let c = *c;
    Theme::update(cx, move |t| {
        let k = &mut t.colors;
        k.background = c.block;
        k.foreground = c.fg;
        k.border = c.line;
        k.input = c.line;
        k.popover = c.raised;
        k.popover_foreground = c.fg;
        k.muted = c.field;
        k.muted_foreground = c.fg_muted;
        k.selection = c.accent_soft;
        k.caret = c.fg;
        k.primary = c.accent;
        k.primary_foreground = c.accent_fg;
        k.ring = c.focus_strong;
        k.accent = c.hover;
        k.accent_foreground = c.fg;
        k.list_active = c.accent_soft;
        k.list_hover = c.hover;
        k.scrollbar_thumb = c.scrollbar;
        k.secondary = c.field;
        k.secondary_hover = c.field_hover;
        k.secondary_foreground = c.fg;
    });
}

/// The window's own frame and menus follow a fixed light or dark, or the
/// system's, as main's set_window_theme.
fn set_window_theme(_mode: Mode, _window: &mut Window) {
    // GPUI draws the frame itself (the title bar is the app's), so there is
    // nothing of the system's left to tell.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_themes_win_over_published_ones() {
        let mut published = theme::presets()[1].clone();
        published.id = "mine".into();
        published.published = true;
        let mut custom = published.clone();
        custom.name = "My own".into();
        custom.published = false;
        custom.custom = true;
        let themes = Themes {
            published: vec![published],
            ..Default::default()
        };
        let all = themes.all(std::slice::from_ref(&custom));
        assert_eq!(all.iter().filter(|t| t.id == "mine").count(), 1);
        assert_eq!(by_id(&all, "mine").name, "My own");
        assert_eq!(by_id(&all, "gone").id, theme::DEFAULT_THEME_ID);
    }
}

/// Whether the icon has to be set. At startup the bundled dark tile is already the
/// executable's and the launcher's, and setting it costs Windows a trip through the
/// shell's shortcut code.
fn needs_icon(first: bool, variant: &str, tinted: bool) -> bool {
    !(first && variant == "dark" && !tinted)
}

/// The icon as a 512 px PNG.
fn draw_icon(svg: &str) -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_str(svg, &Default::default(), &Default::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(512, 512)?;
    resvg::render(&tree, Default::default(), &mut pixmap.as_mut());
    pixmap.encode_png().ok()
}

/// The window handle Windows sets the icon on.
fn window_owner(window: &Window) -> Option<isize> {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        HasWindowHandle::window_handle(window)
            .ok()
            .and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(win) => Some(win.hwnd.get()),
                _ => None,
            })
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

#[cfg(test)]
mod icon_tests {
    use super::{draw_icon, needs_icon};
    use crate::theme::{Appearance, app_icon_svg, presets};

    #[test]
    fn startup_leaves_the_bundled_icon_alone() {
        assert!(!needs_icon(true, "dark", false));
        assert!(needs_icon(true, "dark", true));
        assert!(needs_icon(true, "blue", false));
        // Going back to the dark tile later replaces the one set before.
        assert!(needs_icon(false, "dark", false));
    }

    #[test]
    fn a_tinted_theme_draws_its_own_icon_and_writan_keeps_the_bundled_one() {
        let themes = presets();
        assert!(app_icon_svg(&themes[0], Appearance::Dark, "dark", false).is_none());
        let clay = app_icon_svg(&themes[1], Appearance::Light, "blue", true).unwrap();
        assert!(clay.contains("feDropShadow") && clay.contains("#FFFFFF"));
        let png = draw_icon(&clay).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        let image = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (512, 512));
        // The tile is drawn in the middle and the corner stays clear.
        assert!(image.get_pixel(256, 120)[3] > 200);
        assert_eq!(image.get_pixel(2, 2)[3], 0);
    }
}

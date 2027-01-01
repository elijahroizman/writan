//! The accent color picked in Windows' Settings, which Writan's own theme takes (`SystemAccent` in
//! src/lib/themeRuntime.ts). The shades are the ones Windows 11's own controls use in light and in
//! dark. Other systems have none to give.

use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
pub struct Accent {
    light: String,
    dark: String,
}

#[cfg(windows)]
pub fn read() -> Option<Accent> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let settings = UISettings::new().ok()?;
    let hex = |shade| {
        let c = settings.GetColorValue(shade).ok()?;
        Some(format!("#{:02x}{:02x}{:02x}", c.R, c.G, c.B))
    };
    Some(Accent {
        light: hex(UIColorType::AccentDark1)?,
        dark: hex(UIColorType::AccentLight2)?,
    })
}

#[cfg(not(windows))]
pub fn read() -> Option<Accent> {
    None
}

/// Calls `changed` each time Windows' colors change, for as long as the app runs.
#[cfg(windows)]
pub fn watch(changed: impl Fn() + Send + Sync + 'static) {
    use windows::Foundation::TypedEventHandler;
    use windows::UI::ViewManagement::UISettings;
    let Ok(settings) = UISettings::new() else {
        return;
    };
    let handler = TypedEventHandler::new(move |_, _| {
        changed();
        Ok(())
    });
    if settings.ColorValuesChanged(&handler).is_ok() {
        // Windows stops telling once this is dropped.
        std::mem::forget(settings);
    }
}

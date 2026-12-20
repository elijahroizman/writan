//! The country or region the computer is set to, for defaults that differ by place, such as a new
//! Word document's paper. Read from the system's settings, the way Word does: Windows' regional
//! format, macOS's Region, and Linux's locale (`LC_PAPER` when set).

/// The two-letter region of a locale name: `US` from `en-US`, `en_US.UTF-8` or `zh-Hant-TW`.
fn region_of(locale: &str) -> Option<String> {
    let name = locale.split(['.', '@']).next()?;
    name.split(['-', '_'])
        .skip(1)
        .find(|part| part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()))
        .map(|part| part.to_ascii_uppercase())
}

#[cfg(windows)]
fn locale() -> Option<String> {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    let mut name = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut name) };
    (n > 1).then(|| String::from_utf16_lossy(&name[..n as usize - 1]))
}

#[cfg(target_os = "macos")]
fn locale() -> Option<String> {
    use objc2_foundation::NSLocale;
    // The Region setting; `regionCode` needs macOS 14.
    #[allow(deprecated)]
    let code = NSLocale::currentLocale().countryCode()?;
    Some(format!("und-{code}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn locale() -> Option<String> {
    // The order the C library reads them in for paper sizes.
    ["LC_ALL", "LC_PAPER", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .filter(|v| v != "C" && v != "POSIX" && !v.starts_with("C."))
}

/// The computer's region, such as `US` or `DE`, or null when the system doesn't say.
#[tauri::command]
pub fn system_region() -> Option<String> {
    locale().as_deref().and_then(region_of)
}

#[cfg(test)]
mod tests {
    use super::region_of;

    #[test]
    fn reads_the_region_of_a_locale_name() {
        assert_eq!(region_of("en-US").as_deref(), Some("US"));
        assert_eq!(region_of("en_GB.UTF-8").as_deref(), Some("GB"));
        assert_eq!(region_of("zh-Hant-TW").as_deref(), Some("TW"));
        assert_eq!(region_of("sr_RS@latin").as_deref(), Some("RS"));
        assert_eq!(region_of("und-PH").as_deref(), Some("PH"));
        assert_eq!(region_of("es-419"), None);
        assert_eq!(region_of("de"), None);
    }
}

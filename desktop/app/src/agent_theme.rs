//! Restyling Writan itself, as main's `agents/theme.ts`: an agent on this computer reads the
//! themes, publishes its own into the themes folder and switches the app to it. The GPUI app
//! draws its chrome from a theme's colors (`theme.rs`, `appearance.rs`).
use super::*;
use crate::theme::{self, Mode};

pub fn tools() -> Vec<Value> {
    vec![
        tool(
            "read_app_theme",
            "Reads how Writan itself looks: the themes in use, every theme, and the themes folder. A theme sets Writan’s colors. Agents on this computer only.",
            json!({
                "theme_id": { "type": "string", "description": "Also returns its file." },
                "guide": { "type": "boolean", "description": "The guide to writing one. Read it before publishing." },
            }),
            &[],
        ),
        tool(
            "set_app_theme",
            "Changes Writan’s colors, only when your person asks. Publishes `theme` as `theme_id` and switches to it, switches to an existing `theme_id`, or sets `appearance`. Agents on this computer only.",
            json!({
                "theme_id": { "type": "string", "description": "Like \"nightfall\"." },
                "theme": { "type": "object", "description": "{ \"name\", \"accent\", \"light\", \"dark\", \"variants\"? }, as the guide says." },
                "appearance": { "type": "string", "enum": ["light", "dark", "system"] },
            }),
            &[],
        ),
    ]
}

fn guide() -> String {
    let roles: Vec<String> = theme::ROLES
        .iter()
        .map(|(key, _, _, hint)| format!("{key} ({})", hint.to_lowercase()))
        .collect();
    [
        "Themes restyle Writan: its window, sidebars, menus and dialogs. They don’t change the documents themselves. In dark mode, Word, PowerPoint, Excel and PDF pages are dark: the `page` role sets their color in `variants.dark`, and the documents’ text and colors are worked out to read on it.".to_owned(),
        "A theme survives updates and needs no trust step.".into(),
        String::new(),
        "A theme has an `accent` (hex, for buttons, switches and focus rings) and two tones: `light` and `dark` (hex). Each appearance’s surfaces, borders and text are worked out from its tone, so text stays readable. Pick tones that carry the theme’s hue: Writan tints every surface with them. Give only one tone and the other is made from it.".into(),
        "`variants.light` and `variants.dark` set single color roles for one appearance, over what the tones give. Prefer the tones; use roles to fix what they can’t. Values are hex, rgb() or hsl().".into(),
        format!("Roles: {}.", roles.join("; ")),
        String::new(),
        "Make small changes and ask your person how it looks.".into(),
        format!("To undo, set the theme \"{}\", Writan’s own, or another built-in.", theme::DEFAULT_THEME_ID),
    ]
    .join("\n")
}

fn describe(t: &theme::ThemeDef) -> String {
    let from = if t.omarchy {
        " (follows Omarchy"
    } else if t.published {
        " (themes folder"
    } else if t.custom {
        " (made in Writan"
    } else {
        " (built in"
    };
    format!("- {}: {}{from})", t.id, t.name)
}

pub fn run(
    app: &mut Workspace,
    name: &str,
    args: &Value,
    local: bool,
    w: &mut Window,
    cx: &mut Context<Workspace>,
) -> ToolResult<Answer> {
    if !local {
        return Err("Only an agent on the computer Writan runs on can change how it looks.".into());
    }
    app.read_themes(w, cx);
    let all = app.all_themes();
    if name == "read_app_theme" {
        let mode = match app.prefs.theme_mode {
            Mode::Light => "light".to_owned(),
            Mode::Dark => "dark".to_owned(),
            Mode::System => format!(
                "system ({} now)",
                if app.themes.system_dark {
                    "dark"
                } else {
                    "light"
                }
            ),
        };
        let mut lines = vec![
            format!(
                "In use: \"{}\" in light mode, \"{}\" in dark mode. Appearance: {mode}.",
                app.prefs.theme_light, app.prefs.theme_dark
            ),
            String::new(),
            "Themes:".into(),
        ];
        lines.extend(all.iter().map(describe));
        lines.push(String::new());
        if let Some(dir) = &app.themes.dir {
            lines.push(format!("Themes folder: {}", dir.display()));
        }
        if let Some(id) = str_arg(args, "theme_id") {
            let t = all.iter().find(|t| t.id == id).ok_or_else(|| {
                format!(
                    "There’s no theme “{id}”. The themes are: {}.",
                    all.iter()
                        .map(|t| t.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
            lines.push(String::new());
            lines.push(format!("Theme \"{}\":", t.id));
            lines.push(serde_json::to_string_pretty(&theme::theme_file(t)).unwrap_or_default());
        }
        lines.push(String::new());
        lines.push(if bool_arg(args, "guide") == Some(true) {
            format!("Guide:\n{}", guide())
        } else {
            "guide: true returns the guide to writing a theme.".into()
        });
        return Ok(Answer::text(lines.join("\n")));
    }
    let theme_id = str_arg(args, "theme_id");
    let appearance = str_arg(args, "appearance");
    let given = args.get("theme").filter(|t| !t.is_null());
    if let Some(a) = appearance
        && !["light", "dark", "system"].contains(&a)
    {
        return Err("appearance is light, dark or system.".into());
    }
    if given.is_some() && theme_id.is_none() {
        return Err("Give theme_id to publish the theme under.".into());
    }
    if theme_id.is_none() && appearance.is_none() {
        return Err("Give theme_id, appearance, or both.".into());
    }
    let mut done = vec![];
    if let Some(id) = theme_id {
        if let Some(t) = given {
            let presets: Vec<String> = theme::presets().into_iter().map(|t| t.id).collect();
            if !theme::is_theme_id(id) || presets.iter().any(|p| p == id) {
                return Err(format!(
                    "“{id}” can’t name a theme. Use lowercase letters, digits and hyphens, and not a built-in theme’s id ({}) or system, light or dark.",
                    presets.join(", ")
                ));
            }
            let def = theme::parse_theme_file(&t.to_string(), id)?;
            if app.prefs.custom_themes.iter().any(|t| t.id == id) {
                return Err(format!(
                    "“{id}” is a theme the person made in Writan. Use another id."
                ));
            }
            let dir = app
                .themes
                .dir
                .clone()
                .ok_or("The theme wasn’t published: Writan has no themes folder.")?;
            let mut file = def.clone();
            file.id = id.into();
            let path =
                writan_services::themes::publish(&dir, id, &theme::theme_file(&file).to_string())
                    .map_err(|e| format!("The theme wasn’t published: {e}"))?;
            app.read_themes(w, cx);
            if !app.themes.published.iter().any(|t| t.id == id) {
                return Err(format!(
                    "The theme was saved to {}, but Writan didn’t load it: the themes folder may be full (32 themes, 2 MB).",
                    path.display()
                ));
            }
            done.push(format!("Published “{}” to {}.", def.name, path.display()));
        } else if !app.all_themes().iter().any(|t| t.id == id) {
            return Err(format!(
                "There’s no theme “{id}”. The themes are: {}.",
                app.all_themes()
                    .iter()
                    .map(|t| t.id.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        app.use_theme(id, None, w, cx);
        done.push(if id == theme::DEFAULT_THEME_ID {
            "Writan is back to its own theme.".to_owned()
        } else {
            format!("Writan now uses “{id}” in light and dark mode.")
        });
    }
    if let Some(a) = appearance {
        let mode = match a {
            "light" => Mode::Light,
            "dark" => Mode::Dark,
            _ => Mode::System,
        };
        app.set_theme_mode(mode, w, cx);
        done.push(format!("Appearance: {a}."));
    }
    Ok(Answer::text(done.join(" ")))
}

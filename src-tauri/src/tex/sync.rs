// Ask the TeX distribution's SyncTeX reader for the first match. Both it and the
// PDF viewer measure points from the top left. Pages and lines here start at 1.
use super::{command, find, safe_name};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime};

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Location {
    Pdf { page: u32, x: f64, y: f64 },
    // None names the build copy of the editor's source, including unsaved documents.
    Source { path: Option<PathBuf>, line: u32 },
}

// SyncTeX also lists system files. Only open .tex files within the document's
// folder. Resolve symlinks before checking, then keep the user's folder spelling.
fn relative_input(dir: &Path, input: &Path) -> Option<PathBuf> {
    let file = dir.join(input).canonicalize().ok()?;
    let root = dir.canonicalize().ok()?;
    let relative = file.strip_prefix(root).ok()?;
    if !file.extension()?.eq_ignore_ascii_case("tex") || !file.is_file() {
        return None;
    }
    Some(relative.to_owned())
}

fn parse(output: &str, tex: &Path, dir: Option<&Path>) -> Option<Location> {
    let field = |prefix: &str| output.lines().find_map(|s| s.strip_prefix(prefix));
    if let Some(input) = field("Input:") {
        let input = dir.or_else(|| tex.parent())?.join(input);
        let path = if input.canonicalize().ok()? == tex.canonicalize().ok()? {
            None
        } else {
            Some(dir?.join(relative_input(dir?, &input)?))
        };
        let line = field("Line:")?.parse().ok()?;
        return (line > 0).then_some(Location::Source { path, line });
    }
    let page = field("Page:")?.parse().ok()?;
    let x: f64 = field("x:")?.parse().ok()?;
    let y: f64 = field("y:")?.parse().ok()?;
    (page > 0 && x.is_finite() && y.is_finite()).then_some(Location::Pdf { page, x, y })
}

pub(super) async fn lookup(tex: &Path, dir: Option<&Path>, query: Location) -> Option<Location> {
    let pdf = tex.with_extension("pdf");
    let mut cmd = command(&find("synctex")?);
    // Request coordinates only, even if the user has configured an external editor.
    cmd.env_remove("SYNCTEX_EDITOR")
        .env_remove("SYNCTEX_VIEWER")
        .stdin(Stdio::null());
    match query {
        Location::Pdf { page, x, y } => {
            cmd.args(["edit", "-o"])
                .arg(format!("{page}:{x}:{y}:{}", pdf.display()));
        }
        Location::Source { path, line } => {
            let input = match path {
                // An absolute query against relative input names can match a
                // shorter suffix first (intro.tex instead of parts/intro.tex).
                Some(p) => relative_input(dir?, &p)?,
                None => tex.to_owned(),
            };
            cmd.args(["view", "-i"])
                .arg(format!("{line}:0:{}", input.display()))
                .arg("-o")
                .arg(&pdf);
        }
    }
    let mut cmd = tokio::process::Command::from(cmd);
    let output = tokio::time::timeout(Duration::from_secs(5), cmd.kill_on_drop(true).output())
        .await
        .ok()?
        .ok()?;
    parse(&String::from_utf8_lossy(&output.stdout), tex, dir)
}

#[tauri::command]
pub async fn tex_sync<R: Runtime>(
    app: AppHandle<R>,
    key: String,
    job: String,
    dir: Option<PathBuf>,
    query: Location,
) -> Option<Location> {
    let tex = app
        .path()
        .app_cache_dir()
        .ok()?
        .join("tex")
        .join(safe_name(&key, "document"))
        .join(format!("{}.tex", safe_name(&job, "document")));
    lookup(&tex, dir.as_deref(), query).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_are_local_and_use_the_first_result() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("doc");
        std::fs::create_dir(&dir).unwrap();
        let tex = root.path().join("build.tex");
        for file in [
            &tex,
            &dir.join("part one.tex"),
            &dir.join("notes.txt"),
            &root.path().join("outside.tex"),
        ] {
            std::fs::write(file, "").unwrap();
        }
        let source = |input: &str| parse(&format!("Input:{input}\nLine:17\n"), &tex, Some(&dir));
        assert!(matches!(
            source(tex.to_str().unwrap()),
            Some(Location::Source {
                path: None,
                line: 17
            })
        ));
        assert!(
            matches!(source("./part one.tex"), Some(Location::Source { path: Some(p), line: 17 }) if p == dir.join("part one.tex"))
        );
        let nested = dir.join("parts/part one.tex");
        std::fs::create_dir(dir.join("parts")).unwrap();
        std::fs::write(&nested, "").unwrap();
        assert_eq!(
            relative_input(&dir, &nested).unwrap(),
            Path::new("parts/part one.tex")
        );
        assert!(source("../outside.tex").is_none());
        assert!(source("notes.txt").is_none());
        assert!(matches!(
            parse("Page:2\nx:12.5\ny:20\nPage:3\nx:1\ny:2", &tex, None),
            Some(Location::Pdf {
                page: 2,
                x: 12.5,
                y: 20.0
            })
        ));
        assert!(parse("Page:0\nx:0\ny:0", &tex, None).is_none());
        assert!(parse("SyncTeX Warning: No tag", &tex, None).is_none());
    }
}

//! Run CLI jobs with the same fonts, document models and display lists as the editor.
use super::*;
use anyhow::{Result, bail, ensure};
use serde_json::json;
use std::path::Path;
use writan_services::headless::Job;

pub fn run(job: &Job, w: &mut Window, cx: &mut Context<Workspace>) -> Result<i32> {
    let path = Path::new(&job.file);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut file = File::open(Some(path), &name, w, cx)?;
    let mut host = Host(w.text_system().clone());
    if job.command == "check" {
        let mut problems = vec![];
        match &mut file {
            File::Word(t) => {
                t.check_layout(w);
                if let Some((_, list)) = &t.check {
                    for p in list {
                        problems
                            .push(json!({"where": "Document", "text": p.label, "fix": p.button()}));
                    }
                }
            }
            File::Other(n) => match &mut n.model {
                Model::Sheet(v) => {
                    for (i, sheet) in v.sheets().iter().enumerate() {
                        let cells = v.check_cells(i, 1000);
                        for (label, cells) in [
                            ("Broken formula", cells.broken),
                            ("Number stored as text", cells.numbers),
                        ] {
                            for (r, c, text) in cells {
                                problems.push(json!({"where": format!("{}!R{}C{}",sheet.name,r+1,c+1), "text": format!("{label}: {text}")}));
                            }
                        }
                    }
                    for (i, at) in v.circular() {
                        problems.push(json!({"where":format!("{}!R{}C{}",v.sheets()[*i].name, at.row+1, at.col+1), "text":"Circular reference"}));
                    }
                }
                Model::Slides(v) => {
                    let (width, height) = v.size();
                    for i in 0..v.slides().len() {
                        for el in v.elements(&mut host, i) {
                            if el.x >= width
                                || el.y >= height
                                || el.x + el.width < 0.
                                || el.y + el.height < 0.
                            {
                                problems.push(json!({"where":format!("Slide {}", i+1),"text":format!("{} is outside the slide",el.name)}));
                            }
                        }
                    }
                }
                _ => bail!("Cannot check this format"),
            },
        }
        if job.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({"file":job.file,"problems":problems}))?
            );
        } else if problems.is_empty() {
            println!("{name}: no layout problems found.");
        } else {
            println!(
                "{name}: {} problem{}",
                problems.len(),
                if problems.len() == 1 { "" } else { "s" }
            );
            for p in &problems {
                println!(
                    "{}: {}",
                    p["where"].as_str().unwrap_or_default(),
                    p["text"].as_str().unwrap_or_default()
                );
            }
        }
        return Ok(i32::from(!problems.is_empty()));
    }
    let base = path.file_stem().unwrap_or_default().to_string_lossy();
    let out = Path::new(job.out.as_deref().unwrap_or("."));
    std::fs::create_dir_all(out)?;
    let bytes = file.export_pdf(&mut host)?;
    let pdf = hayro::hayro_syntax::Pdf::new(bytes)
        .map_err(|e| anyhow::anyhow!("Cannot read rendered document: {e:?}"))?;
    let mut sheets = vec![];
    if let File::Other(n) = &file
        && let Model::Sheet(v) = &n.model
    {
        for (i, s) in v.sheets().iter().enumerate().filter(|(_, s)| !s.hidden) {
            let safe = s
                .name
                .split(|c: char| c.is_whitespace() || r#"\/:*?"<>|"#.contains(c))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("-");
            sheets.push(if safe.is_empty() {
                (i + 1).to_string()
            } else {
                format!("{}-{safe}", i + 1)
            });
        }
    }
    for (i, page) in pdf.pages().iter().enumerate() {
        let suffix = sheets
            .get(i)
            .cloned()
            .unwrap_or_else(|| (i + 1).to_string());
        let path = out.join(format!("{base}-{suffix}.png"));
        let (width, height) = page.render_dimensions();
        let scale = job.width.map_or((8000. / width).min(1.3333334), |w| {
            (w as f32 / width).next_up()
        });
        ensure!(
            scale.is_finite()
                && scale > 0.
                && height * scale <= u16::MAX as f32
                && width * scale * height * scale <= 80_000_000.,
            "Image too large. Use a smaller --width."
        );
        let settings = hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        };
        let pixmap = hayro::render(
            page,
            &hayro::RenderCache::new(),
            &Default::default(),
            &Default::default(),
            &settings,
        );
        std::fs::write(&path, pixmap.into_png()?)?;
        println!("{}", path.display());
    }
    Ok(0)
}

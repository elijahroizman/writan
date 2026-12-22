//! When a compile needs BibTeX or Biber again, and what either says is wrong.
//!
//! LaTeX doesn't notice an edited `.bib` file, so each run is stamped with everything it read: the
//! citations and the bibliography files' sizes and times. A compile with the same stamp skips it.

use super::{command, entry_mtime, find, read_lossy, sha256_str, CompileCtx};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

const STAMP_FILE: &str = ".writan-bib";

pub(super) struct BibRun {
    tool: &'static str,
    stamp: String,
}

pub(super) enum Bib {
    /// Nothing to do. Carries what the last run said was wrong, as log lines.
    Settled(String),
    /// The document stopped citing anything, so its old bibliography was dropped.
    Dropped,
    Run(BibRun),
}

/// What the LaTeX run that just finished asks of the bibliography.
pub(super) fn check(ctx: &CompileCtx<'_>) -> Bib {
    let bbl = ctx.build.join(format!("{}.bbl", ctx.job));
    let bcf = ctx.build.join(format!("{}.bcf", ctx.job));
    let (tool, reads, sources) = if bcf.is_file() {
        let bcf = read_lossy(&bcf);
        let sources = datasources(&bcf);
        ("biber", bcf, sources)
    } else {
        let mut lines = String::new();
        aux_lines(ctx.build, &format!("{}.aux", ctx.job), &mut lines, 0);
        let sources = aux_sources(&lines);
        if sources.is_empty() {
            return Bib::Settled(String::new());
        }
        if !lines.contains("\\citation{") {
            // BibTeX calls this an error, but it's only a document nobody has cited in yet.
            return if fs::remove_file(&bbl).is_ok() {
                Bib::Dropped
            } else {
                Bib::Settled(String::new())
            };
        }
        ("bibtex", lines, sources)
    };
    let mut key = format!("{tool}\n{reads}");
    for name in sources {
        let file = resolve(ctx, &name);
        if file.starts_with(ctx.build) {
            // From `filecontents`, which writes it again on every run.
            key.push_str(&format!("\n{name} {}", read_lossy(&file)));
            continue;
        }
        let len = fs::metadata(&file).map_or(0, |m| m.len());
        let time = entry_mtime(&file)
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        key.push_str(&format!("\n{name} {len} {time}"));
    }
    let stamp = sha256_str(&key);
    let last = fs::read_to_string(ctx.build.join(STAMP_FILE)).unwrap_or_default();
    match last.split_once('\n') {
        Some((old, said)) if old == stamp && (bbl.is_file() || !said.is_empty()) => {
            Bib::Settled(said.to_string())
        }
        _ => Bib::Run(BibRun { tool, stamp }),
    }
}

/// Where BibTeX looks: it reads files from where it runs, so the document's folder comes first.
fn inputs(ctx: &CompileCtx<'_>) -> OsString {
    let mut inputs = OsString::from(ctx.cwd.as_os_str());
    inputs.push(if cfg!(windows) { ";" } else { ":" });
    inputs
}

/// A bibliography file beside the document, or in the user's own TeX folder.
pub(super) fn resolve(ctx: &CompileCtx<'_>, name: &str) -> PathBuf {
    let file = ctx.cwd.join(name);
    if file.is_file() || !name.ends_with(".bib") {
        return file;
    }
    find("kpsewhich")
        .and_then(|program| {
            // Looking where BibTeX will.
            command(&program)
                .current_dir(ctx.build)
                .env("BIBINPUTS", inputs(ctx))
                .arg("-progname=bibtex")
                .arg(name)
                .output()
                .ok()
        })
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|path| !path.is_empty())
        .map_or(file, |path| ctx.build.join(path.trim_start_matches("./")))
}

impl BibRun {
    /// The program to run, or the log line that says TeX doesn't have it.
    pub(super) fn command(&self, ctx: &CompileCtx<'_>) -> Result<Command, String> {
        let Some(program) = find(self.tool) else {
            return Err(format!(
                "! Your TeX doesn't have {}, which makes this document's bibliography.\n",
                self.tool
            ));
        };
        let mut cmd = command(&program);
        cmd.current_dir(ctx.build);
        if self.tool == "biber" {
            cmd.arg("--input-directory").arg(ctx.cwd);
        } else {
            let inputs = inputs(ctx);
            cmd.env("BIBINPUTS", &inputs).env("BSTINPUTS", &inputs);
        }
        cmd.arg(ctx.job);
        Ok(cmd)
    }

    /// Records the finished run, and returns what it said was wrong as log lines.
    pub(super) fn finish(&self, ctx: &CompileCtx<'_>, ok: bool) -> String {
        let said = if ok {
            String::new()
        } else {
            let log = read_lossy(&ctx.build.join(format!("{}.blg", ctx.job)));
            let said = if self.tool == "biber" {
                biber_errors(&log)
            } else {
                bibtex_errors(&log)
            };
            if said.is_empty() {
                format!("! {} couldn't make the bibliography.\n", self.tool)
            } else {
                said
            }
        };
        let _ = fs::write(
            ctx.build.join(STAMP_FILE),
            format!("{}\n{said}", self.stamp),
        );
        said
    }
}

/// Forgets the last run, whose output is gone.
pub(super) fn forget(build: &Path) {
    let _ = fs::remove_file(build.join(STAMP_FILE));
}

/// The lines BibTeX reads from an `.aux` file and the ones it takes in (one per `\include`).
fn aux_lines(build: &Path, name: &str, out: &mut String, depth: usize) {
    if depth > 4 {
        return;
    }
    for line in read_lossy(&build.join(name)).lines() {
        if let Some(inner) = argument(line, "\\@input{") {
            aux_lines(build, inner, out, depth + 1);
        } else if ["\\citation{", "\\bibdata{", "\\bibstyle{"]
            .iter()
            .any(|c| line.starts_with(c))
        {
            out.push_str(line);
            out.push('\n');
        }
    }
}

fn argument<'a>(line: &'a str, command: &str) -> Option<&'a str> {
    line.strip_prefix(command)?.split('}').next()
}

fn aux_sources(lines: &str) -> Vec<String> {
    let named = |command: &str, ext: &str| -> Vec<String> {
        lines
            .lines()
            .filter_map(|l| argument(l, command))
            .flat_map(|names| names.split(','))
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(|n| {
                if n.ends_with(ext) {
                    n.to_string()
                } else {
                    format!("{n}{ext}")
                }
            })
            .collect()
    };
    let mut bibs = named("\\bibdata{", ".bib");
    if !bibs.is_empty() {
        bibs.extend(named("\\bibstyle{", ".bst"));
    }
    bibs
}

/// The files a Biber control file names: `<bcf:datasource type="file" …>refs.bib</bcf:datasource>`.
fn datasources(bcf: &str) -> Vec<String> {
    bcf.split("<bcf:datasource ")
        .skip(1)
        .filter_map(|rest| {
            let (_, rest) = rest.split_once('>')?;
            Some(rest.split_once('<')?.0.trim().to_string())
        })
        .collect()
}

/// `I was expecting a ',' or a '}'---line 5 of file refs.bib` as `refs.bib:5: I was expecting …`.
fn bibtex_errors(log: &str) -> String {
    let mut out = String::new();
    let mut before = "";
    for line in log.lines() {
        if let Some((message, place)) = line.split_once("---line ") {
            // A long message puts its place on the next line.
            let message = if message.is_empty() { before } else { message };
            if let Some((number, file)) = place.split_once(" of file ") {
                if file.ends_with(".bib") {
                    out.push_str(&format!("{file}:{number}: {message}\n"));
                } else {
                    out.push_str(&format!("! BibTeX: {message}\n"));
                }
            }
        }
        before = line;
    }
    out
}

/// `ERROR - BibTeX subsystem: refs.bib, line 5, syntax error: …` as `refs.bib:5: syntax error: …`.
fn biber_errors(log: &str) -> String {
    let mut out = String::new();
    // Older versions name a temporary copy in an error, after saying which file they read.
    let mut reading = "";
    for line in log.lines() {
        if let Some((_, file)) = line.split_once("Found BibTeX data source '") {
            reading = file.trim_end_matches('\'');
        }
        let Some((_, message)) = line.split_once("ERROR - ") else {
            continue;
        };
        let place = message
            .strip_prefix("BibTeX subsystem: ")
            .and_then(|m| m.split_once(", line "))
            .and_then(|(file, rest)| Some((file, rest.split_once(", ")?)));
        match place {
            Some((file, (number, message))) if file.ends_with(".bib") || !reading.is_empty() => {
                let file = if file.ends_with(".bib") {
                    file
                } else {
                    reading
                };
                out.push_str(&format!("{file}:{number}: {message}\n"));
            }
            _ => out.push_str(&format!("! Biber: {message}\n")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_files_a_bibliography_reads() {
        let build = tempfile::tempdir().unwrap();
        fs::create_dir(build.path().join("ch")).unwrap();
        fs::write(
            build.path().join("a.aux"),
            "\\relax\n\\@input{ch/one.aux}\n\\bibstyle{plain}\n\\bibdata{refs,more.bib}\n",
        )
        .unwrap();
        fs::write(build.path().join("ch/one.aux"), "\\citation{knuth}\n").unwrap();
        let mut lines = String::new();
        aux_lines(build.path(), "a.aux", &mut lines, 0);
        assert!(lines.starts_with("\\citation{knuth}\n"));
        assert_eq!(aux_sources(&lines), ["refs.bib", "more.bib", "plain.bst"]);
        assert_eq!(
            datasources("<bcf:datasource type=\"file\" glob=\"false\">refs.bib</bcf:datasource>"),
            ["refs.bib"]
        );
        assert!(aux_sources("\\citation{a}\n").is_empty());
    }

    #[test]
    fn errors_name_the_bib_file_and_line() {
        assert_eq!(
            bibtex_errors("Database file #1: refs.bib\nI was expecting a `,' or a `}'---line 5 of file refs.bib\n :   year\nI couldn't open database file nope.bib\n---line 3 of file a.aux\n"),
            "refs.bib:5: I was expecting a `,' or a `}'\n! BibTeX: I couldn't open database file nope.bib\n"
        );
        assert_eq!(
            biber_errors("[9] bibtex.pm:1> INFO - Found BibTeX data source 'refs.bib'\n[9] Utils.pm:1> ERROR - BibTeX subsystem: /tmp/biber_tmp_x/refs.bib_12.utf8, line 7, syntax error: found \"y\"\n"),
            "refs.bib:7: syntax error: found \"y\"\n"
        );
        assert_eq!(
            biber_errors("[9] Utils.pm:1> ERROR - BibTeX subsystem: refs.bib, line 5, syntax error: found \"x\"\n[9] Biber.pm:1> INFO - ERRORS: 1\n[9] Utils.pm:1> ERROR - Cannot find 'nope.bib'!\n"),
            "refs.bib:5: syntax error: found \"x\"\n! Biber: Cannot find 'nope.bib'!\n"
        );
    }
}

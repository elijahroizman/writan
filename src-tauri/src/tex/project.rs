//! Documents made of several files: which one is compiled, the labels and citations the others
//! add, and whether a file the last compile read has changed since.

use super::{bib, entry_mtime, safe_name, strip_comment, CompileCtx};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;
use tauri::{AppHandle, Manager, Runtime};

/// Limits on looking through a project, so a file in a huge folder can't hold up a compile.
const MAX_FILES: usize = 500;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 2000;
/// How many folders above a file are searched for the document that includes it.
const MAX_UP: usize = 3;

const DEPS_FILE: &str = ".writan-deps";

struct Input {
    name: String,
    /// `\import{dir}{file}`: the folder the file's own inputs are in too.
    dir: Option<String>,
    /// `\include`, which writes an `.aux` file of its own.
    include: bool,
}

/// The braced arguments after `rest`'s start, up to `count`, skipping `[options]`.
fn arguments(mut rest: &str, count: usize) -> Vec<&str> {
    let mut out = Vec::new();
    while out.len() < count {
        rest = rest.trim_start();
        if let Some(options) = rest.strip_prefix('[') {
            let Some((_, after)) = options.split_once(']') else {
                break;
            };
            rest = after;
            continue;
        }
        let Some((argument, after)) = rest.strip_prefix('{').and_then(|r| r.split_once('}')) else {
            break;
        };
        out.push(argument.trim());
        rest = after;
    }
    out
}

/// Calls `found` with each command's name and what follows it, outside comments.
fn commands<'a>(source: &'a str, mut found: impl FnMut(&'a str, &'a str)) {
    for line in source.lines() {
        let line = strip_comment(line);
        let mut from = 0;
        while let Some(at) = line[from..].find('\\') {
            let start = from + at + 1;
            let end = line[start..]
                .find(|c: char| !c.is_ascii_alphabetic())
                .map_or(line.len(), |n| start + n);
            if end > start {
                found(&line[start..end], &line[end..]);
                from = end;
            } else {
                // `\\`, `\%`: the escaped character isn't the start of a command.
                from = start + line[start..].chars().next().map_or(0, char::len_utf8);
            }
        }
    }
}

fn inputs(source: &str) -> Vec<Input> {
    let mut out = Vec::new();
    commands(source, |command, rest| {
        let (dir, name) = match command {
            "input" | "include" | "subfile" | "subfileinclude" => {
                match arguments(rest, 1).first() {
                    Some(name) => (None, *name),
                    // Plain TeX's `\input chapter`.
                    None if command == "input" => {
                        (None, rest.split_whitespace().next().unwrap_or(""))
                    }
                    None => return,
                }
            }
            "import" | "subimport" | "inputfrom" | "subinputfrom" | "includefrom"
            | "subincludefrom" => match arguments(rest, 2)[..] {
                [dir, name] => (Some(dir.to_string()), name),
                _ => return,
            },
            _ => return,
        };
        // A name made by a macro can't be read from here.
        if !name.is_empty() && !name.contains(['\\', '#', '{']) {
            out.push(Input {
                name: name.to_string(),
                dir,
                include: command == "include",
            });
        }
    });
    out
}

/// `path` without `.` and `..`, keeping the spelling of the folders it goes through.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

fn with_extension(path: &Path, ext: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(ext);
    PathBuf::from(name)
}

/// The file TeX would read for `name`: with `.tex` added, or as it's written.
fn tex_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = clean(&dir.join(name));
    [with_extension(&path, ".tex"), path]
        .into_iter()
        .find(|p| p.is_file())
}

fn read(path: &Path) -> Option<String> {
    (fs::metadata(path).ok()?.len() <= MAX_FILE_BYTES).then(|| super::read_lossy(path))
}

/// Visits every file `source`, compiled in `dir`, takes in. `text` gives a file's text; `visit`
/// returns false to stop.
fn walk(
    source: &str,
    dir: &Path,
    text: &dyn Fn(&Path) -> Option<String>,
    visit: &mut dyn FnMut(&Path, &str, bool) -> bool,
) {
    let mut seen = HashSet::new();
    let mut queue = vec![(inputs(source), dir.to_path_buf())];
    while let Some((inputs, base)) = queue.pop() {
        for input in inputs {
            let from = input
                .dir
                .as_ref()
                .map_or_else(|| base.clone(), |d| clean(&base.join(d)));
            let Some(path) = tex_file(&from, &input.name).or_else(|| tex_file(dir, &input.name))
            else {
                continue;
            };
            if seen.len() >= MAX_FILES || !seen.insert(path.clone()) {
                continue;
            }
            let Some(text) = text(&path) else { continue };
            if !visit(&path, &text, input.include) {
                return;
            }
            queue.push((self::inputs(&text), from));
        }
    }
}

/// `% !TEX root = ../main.tex`, which TeXShop, TeXstudio and VS Code read too.
fn magic_root(source: &str, dir: &Path) -> Option<PathBuf> {
    let name = source.lines().take(30).find_map(|line| {
        let rest = line.trim_start().strip_prefix('%')?.trim_start();
        let rest = rest.strip_prefix('!')?.trim_start();
        let (tex, rest) = rest.split_at_checked(3)?;
        let (root, rest) = rest.trim_start().split_at_checked(4)?;
        if !tex.eq_ignore_ascii_case("tex") || !root.eq_ignore_ascii_case("root") {
            return None;
        }
        Some(rest.trim_start().strip_prefix('=')?.trim())
    })?;
    tex_file(dir, name)
}

fn is_document(source: &str) -> bool {
    let mut found = false;
    commands(source, |command, rest| {
        found |= command == "begin" && arguments(rest, 1) == ["document"];
    });
    found
}

/// The document `path`, holding `source`, is part of: the one its magic comment names, or the
/// nearest that includes it. None when it's a document itself, or nothing includes it.
fn root_of(path: &Path, source: &str) -> Option<PathBuf> {
    let dir = path.parent()?;
    if let Some(root) = magic_root(source, dir) {
        return (root != path).then_some(root);
    }
    if is_document(source) {
        return None;
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    for dir in dir.ancestors().take(MAX_UP + 1) {
        // A home folder or a disk isn't a project.
        if dir.parent().is_none() || home.as_deref().is_some_and(|h| dir == Path::new(h)) {
            return None;
        }
        let mut documents: Vec<PathBuf> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .take(MAX_ENTRIES)
            .flatten()
            .map(|e| e.path())
            .filter(|p| p != path && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("tex")))
            .collect();
        documents.sort_by_key(|p| (p.file_stem().is_none_or(|n| n != "main"), p.clone()));
        for document in documents.into_iter().take(MAX_FILES) {
            let Some(text) = read(&document).filter(|t| is_document(t)) else {
                continue;
            };
            let mut includes = false;
            walk(&text, dir, &read, &mut |file, _, _| {
                includes = file == path;
                !includes
            });
            if includes {
                return Some(document);
            }
        }
    }
    None
}

/// Makes the folders in the build folder that `\include{chapters/intro}` writes its `.aux` to:
/// TeX doesn't, and stops.
pub(super) fn make_include_folders(source: &str, cwd: &Path, build: &Path) {
    if !source.contains("\\include") && !source.contains("\\input") {
        return;
    }
    let make = |text: &str| {
        for input in inputs(text).iter().filter(|i| i.include) {
            let Some(folder) = Path::new(&input.name).parent() else {
                continue;
            };
            if folder
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
            {
                let _ = fs::create_dir_all(build.join(folder));
            }
        }
    };
    make(source);
    walk(source, cwd, &read, &mut |_, text, _| {
        make(text);
        true
    });
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Cite {
    key: String,
    title: String,
}

#[derive(Serialize, Default)]
pub struct Symbols {
    labels: BTreeSet<String>,
    cites: Vec<Cite>,
}

/// The `.bib` files a file names, from the document's folder.
fn bibliographies(source: &str, dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    commands(source, |command, rest| {
        if !["bibliography", "addbibresource", "addglobalbib"].contains(&command) {
            return;
        }
        for name in arguments(rest, 1).iter().flat_map(|names| names.split(',')) {
            let file = clean(&dir.join(name.trim()));
            out.push(if file.extension().is_some_and(|e| e == "bib") {
                file
            } else {
                with_extension(&file, ".bib")
            });
        }
    });
    out
}

/// `\documentclass[../main]{subfiles}` compiles by itself, with the preamble of the document it names.
fn subfiles_root(dir: &Path, source: &str) -> Option<PathBuf> {
    let mut root = None;
    commands(source, |command, rest| {
        if command == "documentclass" && arguments(rest, 1) == ["subfiles"] {
            let name = rest.split_once('[').and_then(|(_, r)| r.split_once(']'));
            root = name.and_then(|(name, _)| tex_file(dir, name.trim()));
        }
    });
    root
}

fn symbols(path: &Path, source: &str) -> Symbols {
    let root = root_of(path, source).or_else(|| subfiles_root(path.parent()?, source));
    let document = root.as_deref().unwrap_or(path);
    let Some(dir) = document.parent() else {
        return Symbols::default();
    };
    let mut out = Symbols::default();
    let mut bibs = BTreeSet::new();
    let mut collect = |text: &str| {
        bibs.extend(bibliographies(text, dir));
        commands(text, |command, rest| match command {
            "label" => out
                .labels
                .extend(arguments(rest, 1).iter().map(|l| l.to_string())),
            "bibitem" => out.cites.extend(arguments(rest, 1).iter().map(|key| Cite {
                key: key.to_string(),
                title: String::new(),
            })),
            _ => {}
        });
    };
    // The open file as it is in the editor, the others as they were last saved.
    let text = |file: &Path| {
        if file == path {
            Some(source.to_string())
        } else {
            read(file)
        }
    };
    if document != path {
        collect(source);
    }
    if let Some(main) = text(document) {
        collect(&main);
        walk(&main, dir, &text, &mut |file, text, _| {
            if file != path {
                collect(text);
            }
            true
        });
    }
    for bib in bibs {
        out.cites.extend(entries(&read(&bib).unwrap_or_default()));
    }
    let mut seen = HashSet::new();
    out.cites.retain(|c| seen.insert(c.key.clone()));
    out
}

/// A `.bib` file's entries, with their titles in plain text.
fn entries(bib: &str) -> Vec<Cite> {
    let mut out = Vec::new();
    let starts: Vec<usize> = bib
        .match_indices('@')
        .map(|(at, _)| at)
        .filter(|at| {
            bib[..*at]
                .rsplit('\n')
                .next()
                .is_some_and(|l| l.trim().is_empty())
        })
        .collect();
    for (n, start) in starts.iter().enumerate() {
        let entry = &bib[start + 1..starts.get(n + 1).copied().unwrap_or(bib.len())];
        let Some((kind, rest)) = entry.split_once(['{', '(']) else {
            continue;
        };
        if ["comment", "string", "preamble"].contains(&kind.trim().to_ascii_lowercase().as_str()) {
            continue;
        }
        let Some((key, fields)) = rest.split_once(',') else {
            continue;
        };
        let key = key.trim();
        if !key.is_empty() && !key.contains(char::is_whitespace) {
            out.push(Cite {
                key: key.to_string(),
                title: title(fields).unwrap_or_default(),
            });
        }
    }
    out
}

fn title(fields: &str) -> Option<String> {
    let lower = fields.to_ascii_lowercase();
    let value = lower.match_indices("title").find_map(|(at, word)| {
        // Not `booktitle` or `titleaddon`.
        if fields[..at].ends_with(|c: char| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(
            fields[at + word.len()..]
                .trim_start()
                .strip_prefix('=')?
                .trim_start(),
        )
    })?;
    let mut depth = 0;
    let mut out = String::new();
    for c in value.chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth <= 0 {
                    break;
                }
            }
            '"' if depth == 0 && !out.is_empty() => break,
            '"' if depth == 0 => {}
            ',' if depth == 0 && !value.starts_with('"') => break,
            c if c.is_whitespace() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
        if out.len() > 120 {
            break;
        }
    }
    Some(out.trim().to_string())
}

fn stamp(path: &Path) -> (u64, u128) {
    let len = fs::metadata(path).map_or(0, |m| m.len());
    let time = entry_mtime(path)
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    (len, time)
}

/// Remembers the document's own files that a compile read: its inputs, the packages and classes
/// beside it, and its bibliography. (TeX's `-recorder` would list them, but it can't be used with
/// a precompiled preamble, where it takes the format's path for the document's name.)
pub(super) fn record(source: &str, ctx: &CompileCtx<'_>, root: Option<&Path>) {
    let mut files: BTreeSet<PathBuf> = subfiles_root(ctx.cwd, source).into_iter().collect();
    let bibs = |text: &str| -> Vec<PathBuf> {
        let named = bibliographies(text, ctx.cwd).into_iter();
        named
            .map(
                |file| match file.strip_prefix(ctx.cwd).ok().and_then(Path::to_str) {
                    // One in the user's own TeX folder is found the way BibTeX finds it.
                    Some(name) => bib::resolve(ctx, name),
                    None => file,
                },
            )
            .collect()
    };
    files.extend(bibs(source));
    let packages = |text: &str, files: &mut BTreeSet<PathBuf>| {
        commands(text, |command, rest| {
            let ext = match command {
                "usepackage" | "RequirePackage" => ".sty",
                "documentclass" | "LoadClass" => ".cls",
                _ => return,
            };
            for name in arguments(rest, 1).iter().flat_map(|names| names.split(',')) {
                let file = with_extension(&clean(&ctx.cwd.join(name.trim())), ext);
                if file.is_file() {
                    files.insert(file);
                }
            }
        });
    };
    packages(source, &mut files);
    walk(source, ctx.cwd, &read, &mut |file, text, _| {
        files.insert(file.to_path_buf());
        files.extend(bibs(text));
        packages(text, &mut files);
        true
    });
    let mut out = String::new();
    for file in files {
        let (len, time) = stamp(&file);
        out.push_str(&format!("{len} {time} {}\n", file.display()));
    }
    if let Some(root) = root {
        // Saved since it was read for this compile: it counts as changed.
        let same = read(root).is_some_and(|t| t.trim_start_matches('\u{feff}') == source);
        let (len, time) = if same { stamp(root) } else { (0, 0) };
        out.push_str(&format!("{len} {time} {}\n", root.display()));
    }
    let _ = fs::write(ctx.build.join(DEPS_FILE), out);
}

fn changed(build: &Path) -> bool {
    super::read_lossy(&build.join(DEPS_FILE)).lines().any(|l| {
        let mut parts = l.splitn(3, ' ');
        let (Some(len), Some(time), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            return false;
        };
        let now = stamp(Path::new(path));
        now.0.to_string() != len || now.1.to_string() != time
    })
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tauri::async_runtime::spawn_blocking(work).await.ok()
}

#[derive(Serialize)]
pub struct Project {
    /// The document the file is part of; null when it's compiled itself.
    root: Option<PathBuf>,
    /// The files TeX reads from disk to compile it.
    files: Vec<PathBuf>,
}

fn project_of(path: &Path, source: &str) -> Project {
    let root = root_of(path, source);
    let main = root.as_deref().and_then(read);
    let mut files: Vec<PathBuf> = Vec::new();
    // The file itself too, unless it's what's handed to TeX.
    files.extend(root.iter().cloned());
    files.extend(root.is_some().then(|| path.to_path_buf()));
    files.extend(path.parent().and_then(|dir| subfiles_root(dir, source)));
    let source = main.as_deref().unwrap_or(source);
    if let Some(dir) = root.as_deref().unwrap_or(path).parent() {
        files.extend(bibliographies(source, dir));
        walk(source, dir, &read, &mut |file, text, _| {
            files.push(file.to_path_buf());
            files.extend(bibliographies(text, dir));
            true
        });
    }
    Project { root, files }
}

/// The document a file is part of, and the files it's made of.
#[tauri::command]
pub async fn tex_project(path: PathBuf, source: String) -> Option<Project> {
    blocking(move || project_of(&path, &source)).await
}

/// Every label and citation key in the document a file is part of.
#[tauri::command]
pub async fn tex_symbols(path: PathBuf, source: String) -> Symbols {
    blocking(move || symbols(&path, &source))
        .await
        .unwrap_or_default()
}

/// Whether a file the tab's last compile read has changed since.
#[tauri::command]
pub async fn tex_stale<R: Runtime>(app: AppHandle<R>, key: String) -> bool {
    let Ok(cache) = app.path().app_cache_dir() else {
        return false;
    };
    let build = cache.join("tex").join(safe_name(&key, "document"));
    blocking(move || changed(&build)).await.unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(
            "a-draft.tex",
            "\\begin{document}\n% \\input{chapters/intro}\n\\end{document}",
        );
        write("main.tex", "\\documentclass{book}\n\\begin{document}\\label{top}\n\\include{chapters/intro}\n\\input chapters/list\n\\bibliography{refs, more.bib}\n\\end{document}");
        write(
            "chapters/intro.tex",
            "\\chapter{One}\\label{ch:one}\n\\input{chapters/deep/proof}",
        );
        write(
            "chapters/list.tex",
            "\\label{ch:list} 5\\% \\label{after} % \\label{not}",
        );
        write("chapters/deep/proof.tex", "Proof.");
        write("chapters/loose.tex", "Nothing includes this.");
        write("refs.bib", "@string{x = {y}}\n@book{knuth,\n  booktitle = {No},\n  Title = {The {\\TeX}book,\n   again},\n}\n@article{b, title = \"Quoted, too\", year = 1984}\n@misc{c, note={me@example.org}}\n");
        dir
    }

    #[test]
    fn finds_the_document_a_file_is_part_of() {
        let dir = project();
        let root = |name: &str| {
            let path = dir.path().join(name);
            root_of(&path, &read(&path).unwrap())
        };
        let main = Some(dir.path().join("main.tex"));
        assert_eq!(root("chapters/intro.tex"), main);
        assert_eq!(root("chapters/list.tex"), main);
        assert_eq!(root("chapters/deep/proof.tex"), main);
        assert_eq!(root("main.tex"), None);
        assert_eq!(root("chapters/loose.tex"), None);
        // The magic comment wins, with or without its extension.
        let loose = dir.path().join("chapters/loose.tex");
        assert_eq!(root_of(&loose, "% !TeX root = ../main\nText"), main);
        assert_eq!(
            root_of(&loose, "%!TEX root=../a-draft.tex"),
            Some(dir.path().join("a-draft.tex"))
        );
        assert_eq!(root_of(&loose, "% !TEX root = ../gone.tex"), None);
    }

    #[test]
    fn collects_labels_and_citations_from_every_file() {
        let dir = project();
        let found = symbols(&dir.path().join("chapters/intro.tex"), "\\label{unsaved}");
        assert_eq!(
            found.labels.iter().map(String::as_str).collect::<Vec<_>>(),
            ["after", "ch:list", "top", "unsaved"]
        );
        let subfile =
            "\\documentclass[../main.tex]{subfiles}\n\\begin{document}\\label{sub}\\end{document}";
        let part = dir.path().join("chapters/loose.tex");
        assert_eq!(root_of(&part, subfile), None);
        let labels = symbols(&part, subfile).labels;
        assert!(labels.contains("sub") && labels.contains("ch:one"));
        let cites: Vec<_> = found
            .cites
            .iter()
            .map(|c| (c.key.as_str(), c.title.as_str()))
            .collect();
        assert_eq!(
            cites,
            [
                ("knuth", "The \\TeXbook, again"),
                ("b", "Quoted, too"),
                ("c", "")
            ]
        );
    }

    #[test]
    fn lists_what_tex_reads_for_a_chapter() {
        let dir = project();
        let path = dir.path().join("chapters/intro.tex");
        let found = project_of(&path, &read(&path).unwrap());
        assert_eq!(found.root, Some(dir.path().join("main.tex")));
        for name in [
            "main.tex",
            "chapters/intro.tex",
            "chapters/list.tex",
            "chapters/deep/proof.tex",
            "refs.bib",
        ] {
            assert!(found.files.contains(&dir.path().join(name)), "{name}");
        }
        assert!(!found.files.contains(&dir.path().join("a-draft.tex")));
    }

    #[test]
    fn makes_folders_for_included_files() {
        let dir = project();
        let build = tempfile::tempdir().unwrap();
        make_include_folders(
            "\\include{a/b/c}\\include{../out/x}\\includegraphics{pics/y}\\input{main}",
            dir.path(),
            build.path(),
        );
        assert!(build.path().join("a/b").is_dir());
        assert!(
            build.path().join("chapters").is_dir(),
            "from a file that's taken in"
        );
        assert!(!build.path().join("pics").exists());
    }

    #[test]
    fn notices_a_changed_input() {
        let build = tempfile::tempdir().unwrap();
        let file = build.path().join("my chapter.tex");
        fs::write(&file, "one").unwrap();
        let (len, time) = stamp(&file);
        assert!(!changed(build.path()));
        fs::write(
            build.path().join(DEPS_FILE),
            format!("{len} {time} {}\n", file.display()),
        )
        .unwrap();
        assert!(!changed(build.path()));
        fs::write(&file, "longer").unwrap();
        assert!(changed(build.path()));
    }
}

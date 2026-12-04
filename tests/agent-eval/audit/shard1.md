# Shard 1: process docs (AGENTS, CONTRIBUTING, template, development, releasing, stress READMEs)

Repo at 0dbc4e2d. Line numbers are per file. "CI" means `.github/workflows/ci.yml` unless named.

Main finding: the PR-title rule is written out 5 times (AGENTS.md:24, CONTRIBUTING.md:15-21, releasing.md:75, pr-checks.yml:3-10 comment, template:2), and `pr-checks.yml:26-27` already enforces it. Nothing checks the PR body, the model line, the model allowlist, the Co-Authored-By trailers, the screenshots or the shortcut rule. Each of these can be checked: most with one `pr-checks.yml` job, one with a lint script.

---

## AGENTS.md (6497 bytes)

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 3 | How to run/test is in development.md and CONTRIBUTING.md | JUDGMENT | links resolve | keep (link-check it) |
| 2 | 7 | Only Opus, Fable, Sonnet, Sol, Astra, Muse Wonder Full, SWE, Neon may open PRs | ENFORCEABLE (declared only) | none today | PR-body check: the model named in the `Created with …` line must match an allowlist file (`.github/pr-models.txt`). It can't prove which model actually ran. M |
| 3 | 9 | Other models hand work to the maintainer | JUDGMENT | — | keep, 1 line |
| 4 | 10 | Neon orchestrator may not, plain Neon may | ENFORCEABLE | — | same check, deny pattern `orchestrator`. S |
| 5 | 11 | Only Muse Wonder Full, not other Muse models | ENFORCEABLE | — | same check, exact match `Muse Wonder Full`. S |
| 6 | 12 | Unsure of your model: don't open a PR | JUDGMENT | contradicts #16 (harness-only line) | keep. Decide which of #6 and #16 wins |
| 7 | 16-18 | One goal per PR; image-types example; unrelated work goes elsewhere | JUDGMENT | — | keep, shorten to 2 sentences. Duplicate of CONTRIBUTING:11 |
| 8 | 20 | Run CONTRIBUTING checks before opening | RESTATES | CI frontend/app jobs (ci.yml:209-211, 287) | delete; CI runs them |
| 9 | 24 | Title is Conventional Commits, types, scope grammar, `!`, one space | RESTATES | .github/workflows/pr-checks.yml:26-27 | delete; keep one example line |
| 10 | 28 | Use the template; fill every section | ENFORCEABLE | none | PR-body check: all 4 `## ` headings present, each non-empty after stripping `<!-- -->` and a lone `-`. S |
| 11 | 28 | Plain bullets, leave implementation detail to the diff | JUDGMENT | — | keep, shorter |
| 12 | 30 | What changed: user-visible, why | JUDGMENT | — | keep (the non-empty part is #10) |
| 13 | 31 | Screenshots: before/after, cropped, 2x, or "No visible change." | ENFORCEABLE (partly) | none | PR-body check: the section has ≥1 image or exactly `No visible change.`. Fetch each image. Fail at the uncropped full-window sizes 2800×1800, 1400×900 and 1280×720. Warn when the diff touches `src/**/*.{tsx,css}` but the section says "No visible change.". 2x itself can't be proven. M |
| 14 | 31 | Upload with `scripts/pr-screenshots.sh`; needs push access | RESTATES | scripts/pr-screenshots.sh:2-15 | delete; keep a pointer |
| 15 | 32 | Evidence: commands and output; "Tests pass" isn't evidence | ENFORCEABLE (weak) + JUDGMENT | none | PR-body check: the Evidence section has ≥1 backtick span or fenced block. Reject it if it only says /tests? pass/i. S |
| 16 | 33 | Known limitations; "None known." only after looking | ENFORCEABLE (non-empty) + JUDGMENT | none | same body check. Keep the "after looking" sentence |
| 17 | 35-41 | End with `Created with <model> in <harness>.`; full name, no nickname; name subagents too | ENFORCEABLE | none | PR-body check: the last non-empty line matches `^Created with (.+?)( in (.+))?\.$`. The model part needs a version token (`\d`), so bare "Opus" fails. S |
| 18 | 41 | A review ends with the same kind of line for the reviewer | ENFORCEABLE | none | `pull_request_review` job: the review body's last line matches `^Reviewed with .+ in .+\.$` (or the same `Created with` form). S |
| 19 | 45 | Each commit has a `Co-Authored-By:` trailer | ENFORCEABLE | none | PR job with `fetch-depth: 0`. When the body has a model line, every commit in `base..head` must have a `Co-Authored-By: .+ <.+>` trailer (`git log --format=%(trailers:key=Co-Authored-By)`). S |
| 20 | 49 | Nightly only when the maintainer asks | JUDGMENT | — | keep |
| 21 | 49 | Exactly `gh workflow run nightly.yml --ref main` | RESTATES | nightly.yml:17-19, 62-67 (a publishing run off main fails) | delete; the workflow enforces the ref |
| 22 | 49 | Never pass `-f notes` | ENFORCEABLE | nightly.yml:36-39 accepts it from anyone | nightly.yml: fail when `inputs.notes != ''` unless a second input `notes_key` matches a secret only the maintainer knows. Agents run as the maintainer's account, so actor checks can't tell them apart. S |
| 23 | 49 | Never edit a nightly's title or notes afterwards | JUDGMENT (detect only) | — | keep. Optional `on: release: [edited]` workflow for `v*-nightly-*` that regenerates the notes and opens an issue when they differ. M |
| 24 | 50 | Stable releases follow releasing.md; agents may write stable notes | JUDGMENT | — | keep |
| 25 | 54 | Arial/Times/Courier render as Liberation on Linux; screenshots mislead | JUDGMENT | — | keep, shorten. Optional: `launch()` warns when `fc-match Arial` isn't Arial. S |
| 26 | 56 | Calibri/Cambria are always Carlito/Caladea; not a bug | JUDGMENT | — | keep |
| 27 | 58 | Monospace uses system `monospace`; without DejaVu, Nimbus Mono | JUDGMENT (slightly imprecise) | src/styles/app.css:7 lists ui-monospace, SF Mono, JetBrains Mono, Menlo, Consolas before `monospace` | keep, say "falls back to" |
| 28 | 62 | Screenshots at 2x; `launch()` does 2x; pass `deviceScaleFactor: 2` | RESTATES + ENFORCEABLE | tests/stress/ui/harness.mjs:16-19, 22 | lint: any `newContext(` in `tests/**` or `scripts/*.mjs` whose file calls `.screenshot(` must pass `deviceScaleFactor`. S |
| 29 | 64 | Crop with `shot(page, path, selector)` | RESTATES | harness.mjs:160-167 | delete |
| 30 | 64 | Letter page is 1056 px; needs a taller viewport | ENFORCEABLE | harness.mjs:164-167 doesn't check | `shot()` throws when the target's bounding box is clipped by the viewport. S |
| 31 | 66 | Linux screenshots differ from Mac (FreeType, Inter) | JUDGMENT | — | keep |

Deletable once the checks exist: about 2.6 KB of 6.5 KB (#8, 9, 13-19 detail, 21, 22, 28-30).

## CLAUDE.md (11 bytes)

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 1 | `@AGENTS.md` import | JUDGMENT | how Claude Code loads AGENTS.md | keep |

Deletable: 0.

## CONTRIBUTING.md (4586 bytes)

Mostly for outside contributors (HUMAN), but it duplicates AGENTS.md almost line for line.

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 3 | Outside PRs welcome; open an issue first for a large change | HUMAN | — | keep |
| 2 | 7 | Report bugs in issues with version and system | HUMAN | — | keep |
| 3 | 11 | One goal per PR | JUDGMENT | duplicates AGENTS.md:16-18 | keep here, delete from AGENTS.md |
| 4 | 15-21 | Title grammar, examples, PR title check fails | RESTATES | pr-checks.yml:26-31 | shorten to 1 line and 1 example |
| 5 | 25-30 | The template's four sections and what goes in each | RESTATES (template) + ENFORCEABLE | .github/pull_request_template.md:6-26 | body check (AGENTS #10); keep the one-liners for humans |
| 6 | 28 | Drag images into GitHub or use pr-screenshots.sh; `PR_SCREENSHOTS_REMOTE` for forks | RESTATES | scripts/pr-screenshots.sh:12-15, 27 | shorten to a pointer |
| 7 | 32 | Model line if a model made it; leave it out if a human did | ENFORCEABLE | — | same body check. The line is optional; when present it must parse |
| 8 | 36 | `npm run typecheck` passes after building the engine; tsc-rs | RESTATES + ENFORCEABLE | package.json:9,13; CI runs it inside `npm run build` (ci.yml:287) | make it impossible to get wrong: the `typecheck` script runs `node scripts/engine.mjs` first (it skips when fresh). S. Then delete |
| 9 | 37 | `npm run build` passes | RESTATES | ci.yml:287 | delete |
| 10 | 38 | Rust: `cargo check` in src-tauri | RESTATES | ci.yml:209-211, 235 | delete |
| 11 | 39 | Use `shortcut()` from platform.ts; don't hard-code ⌘/⌥ | ENFORCEABLE | src/lib/platform.ts:37; IconButton/Kbd/segmented control already apply it (src/components/ui.tsx:134, 203-204, 583) | see Checks #3. M |
| 12 | 41 | Development doc explains setup | JUDGMENT | link | keep |
| 13 | 45 | Listed model opens PR; a different model reviews; no self-review; don't merge before review | ENFORCEABLE + JUDGMENT | none | required check "model review": a review whose last line names a model different from the PR body's. M. Conflicts with the maintainer's current practice (review optional) |
| 14 | 47 | Unlisted model hands work to maintainer | JUDGMENT | duplicate of AGENTS.md:9 | keep one copy |
| 15 | 51 | Stable from tags; nightly command; pointer | RESTATES | release.yml:22-26; nightly.yml:17-19 | shorten to a pointer |

Deletable: about 1.6 KB (#4-6 detail, 8-10, 15).

## .github/pull_request_template.md (1020 bytes)

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 1-4 | Title format; one goal; CONTRIBUTING explains | RESTATES | pr-checks.yml | keep 1 line. The template is what the body check parses |
| 2 | 6-26 | Four sections with prompt comments | ENFORCEABLE (structure) | — | keep; the body check uses these headings as its schema |
| 3 | 28 | End with `Created with <model> in <harness>.` | ENFORCEABLE | — | keep; checked by the body check |

Deletable: about 0.1 KB. The template should stay, because it is the input format.

## docs/internals/development.md (10988 bytes)

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 3 | Agents: read AGENTS.md | JUDGMENT | — | keep |
| 2 | 7 | Node 20.19+/22.12+; CI uses Node 22 | ENFORCEABLE + slightly STALE | no `engines` in package.json; ci.yml:449 uses Node 24 | add `"engines"` and `.npmrc engine-strict=true`. S. Then delete |
| 3 | 9-11 | Per-OS system packages | HUMAN | ci.yml:202 lists a subset | keep |
| 4 | 15-21 | Setup commands, wasm-bindgen 0.2.129 | HUMAN + ENFORCEABLE (version) | crates/Cargo.toml:59-61 | version-pin check (Checks #6) |
| 5 | 23 | dev/build compile the engine; CLI version must match | RESTATES | package.json:7,9; crates/Cargo.toml:59-61; ci.yml:18-20 | delete |
| 6 | 25 | Browser version uses pickers/downloads | RESTATES | src/lib/platform.ts browser fallbacks | delete or keep 1 line |
| 7 | 29-37 | Building installers; unsigned self-builds | HUMAN | — | keep |
| 8 | 41-50 | Command list | RESTATES | package.json:6-22 | delete, except the two `cargo test` dirs |
| 9 | 52 | Why tsc-rs (benchmarks) | JUDGMENT | — | keep, 1 sentence |
| 10 | 56 | `?open=/dev-samples/...` | RESTATES | src/main.tsx:30; .gitignore:3 | keep 1 line (useful pointer) |
| 11 | 58-66 | Test build, `__workspace`, `__TAURI_INTERNALS__`, `__texFake`, `__fsFake` | RESTATES | src/main.tsx:36; src/state/tex.ts:38-45; src/lib/platform.ts:235 | shorten to the command block |
| 12 | 70 | What CI checks per component | RESTATES + STALE (incomplete) | ci.yml:22-480. It omits app-native macOS/Windows, web, workers, packaging, release, properties, formal, perf, OCR | delete; ci.yml:3 says it |
| 13 | 72-79 | Run browser tests (Node 22, wasm target, playwright install) | RESTATES | ci.yml:256-326; identical in tests/stress/README.md:22-29 | keep one copy (here) |
| 14 | 81 | Port 4173, BROWSER_TEST_JOBS, timeouts, fake bridge | RESTATES | scripts/test-browser.mjs:11-15, 167, 181 | delete |
| 15 | 85 | cargo check; `#[ignore]` network/TeX tests | RESTATES | src-tauri/src (4 `#[ignore]`) | delete |
| 16 | 87 | Never add paths differing only in case | ENFORCEABLE | passes today (`git ls-files \| tr A-Z a-z \| sort \| uniq -d` is empty) | CI step. S |
| 17 | 91-124 | Source tree map | RESTATES + small STALE | all paths exist. `editors/{docx,pptx,pdf,markdown,text}` omits `xlsx` (src/editors/xlsx) | trim to the non-obvious annotations; path-check the rest |
| 18 | 128-133 | Regenerate icons with `tauri icon` + cp list | ENFORCEABLE (script) | — | make it `npm run icons`, then delete. S |
| 19 | 135 | favicon is the full-bleed mark | JUDGMENT | — | keep |
| 20 | 137 | `node scripts/app-icons.mjs` regenerates variants | RESTATES | scripts/app-icons.mjs | shorten |
| 21 | 141-148 | Tour pictures procedure | JUDGMENT/HUMAN | scripts/tour-shots.mjs, src-tauri/examples/collab_relay.rs exist | keep |
| 22 | 152 | `check-windows-hooks.py` with makensis | RESTATES + ENFORCEABLE | scripts/check-windows-hooks.py:2-12; not in CI | CI step on `src-tauri/windows/**` with `apt install nsis`. S-M |
| 23 | 154 | Release output file names | RESTATES | duplicate of releasing.md:25, 125-129 | delete here |

Deletable: about 5 KB.

## docs/internals/releasing.md (29980 bytes)

This is mainly a maintainer runbook and design record (HUMAN/JUDGMENT). AGENTS.md:50 sends agents here for stable releases. I classified it by section, not by sentence.

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 3-10 | Channels, feeds, switching behaviour | JUDGMENT | src/state/updateChannel.ts, src/lib/updater.ts | keep |
| 2 | 14-18 | Nightly version scheme and why | RESTATES (mostly) | nightly.yml:3-15; scripts/nightly.mjs:2-43 | shorten to the why |
| 3 | 20-29 | Names table; tagVersion/versionFromTag/version_from_tag/version_cmp | RESTATES | scripts/nightly.mjs:135; src/lib/versions.ts:79,109; src-tauri/src/update.rs:103,158 | keep the table, drop the prose |
| 4 | 31-39 | Linux package version mapping and why | JUDGMENT | checked by scripts/check-linux-packages.sh | keep |
| 5 | 43 | Release PR: title, CHANGELOG section shape, bump 5 files | ENFORCEABLE | release.yml:48-53 only checks that a section exists, at tag time | release-PR check for title `chore(release): X.Y.Z`: package.json, package-lock.json, src-tauri/Cargo.toml, Cargo.lock and tauri.conf.json all equal X.Y.Z; CHANGELOG.md top heading `## X.Y.Z — YYYY-MM-DD`; it has `### Plus N more` and a compare link. S |
| 6 | 43 | Write notes for someone on Stable, 5-7 bold bullets | JUDGMENT | — | keep |
| 7 | 44 | Downloaded plugin version needs a `plugin-<id>-<version>` pre-release | ENFORCEABLE | plugins.yml:3-17 | same release-PR check: `gh release view plugin-<id>-<version>` for each non-bundled plugin.json. S |
| 8 | 45 | Merge, then tag the merge commit | ENFORCEABLE (partly) | release.yml:49 takes the version from tauri.conf.json, not the tag | release.yml: fail when `GITHUB_REF_NAME != v$version`. S |
| 9 | 47 | What the Release workflow does | RESTATES | release.yml:3-15 | shorten; keep "don't publish the draft by hand" |
| 10 | 51-59 | Cutting a nightly; `-f notes` maintainer-only | RESTATES + ENFORCEABLE | nightly.yml:17-43, 62-67 | see AGENTS #22 |
| 11 | 61-71 | Prepare/publish nightly steps | RESTATES | nightly.yml:53-320; scripts/nightly.mjs:154-215 | shorten heavily |
| 12 | 73-75 | PR titles | RESTATES | pr-checks.yml:3-10, 26-27 (5th copy) | delete; keep "a feat summary becomes a nightly highlight" |
| 13 | 77-86 | Feeds, concurrency group, check_update | RESTATES + JUDGMENT | release.yml:144-145; nightly.yml:308-309; update.rs:245,275; updater.ts:161 | keep the why only |
| 14 | 88-90 | Release cache triggers and schedule | RESTATES | release-cache.yml:16-26 | shorten to "run it before tagging if…" |
| 15 | 92-98 | Arch package and pacman repo | RESTATES + JUDGMENT | scripts/arch-package.sh, pacman-repo.sh, src-tauri/linux/pacman-install.sh | keep the why |
| 16 | 100-111 | Signing secrets, what happens if one is lost | HUMAN | — | keep |
| 17 | 113-117 | APT repository | HUMAN/JUDGMENT | src-tauri/linux/postinst | keep |
| 18 | 121 | Keep `com.eliroizman.workspace`, `workspace.*` keys, signing key | ENFORCEABLE | tauri.conf.json:6 | test that the identifier, the updater pubkey and the storage-key prefix stay unchanged. S |
| 19 | 123-137 | Rename rationale and per-OS upgrade paths | JUDGMENT (historical) | — | keep, move to a history file |
| 20 | 139 | LaTeX plugin bumped to 1.0.2; publish before tagging | STALE | plugins/latex/plugin.json:3 is `1.0.0` (reset from 1.1.0 by 22f2dcb0); tags 1.0.0-1.1.0 exist | delete |

Deletable: about 12-14 KB (mostly prose that restates workflow comments in nightly.yml and release.yml).

## tests/stress/README.md (4127 bytes)

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 3 | Priority: data loss, malformed input, fidelity | JUDGMENT | — | keep |
| 2 | 5-9 | Directory map (ui, native, samples/gen, harness bins, corpus, perf) | RESTATES | tests/stress/*; harness/src/bin/{drive,fuzz,save-app,undoall}.rs | shorten |
| 3 | 11 | Sample policy: commit small, hash large in manifest.tsv | JUDGMENT + ENFORCEABLE | corpus/fetch.sh verifies hashes | CI: fail when a file over N KB is added under tests/stress/samples. S |
| 4 | 15-20 | Native test commands, sequential "on the smaller machine" | RESTATES + vague | ci.yml:209-211 | delete the machine note |
| 5 | 22-29 | Browser tests install/run | RESTATES | duplicate of development.md:72-79 | delete; link |
| 6 | 31 | Port 4173, 180 s timeout, curated list in test-browser.mjs | RESTATES | scripts/test-browser.mjs:11-15, 72 | delete |
| 7 | 33 | What CI checks | RESTATES | ci.yml (3rd copy) | delete |
| 8 | 35 | Native scripts fake IPC; opening without exception isn't a pass | JUDGMENT | — | keep |
| 9 | 39 | Coverage limits; "Tests did not modify updater feeds"; "this host" | JUDGMENT + STALE-ish | reads like a past run's report | keep the limits, drop the report wording |
| 10 | 41 | Refresh mtimes, use `--force` for regression builds | JUDGMENT | scripts/engine.mjs mtime skip | keep |
| 11 | 45 | `npm run perf`, `--webkit`, PERF_BUDGET_* opt-in | RESTATES | scripts/perf.mjs:2,12-18; ci.yml:330-337 | shorten |

Deletable: about 2.3 KB.

## tests/stress/native/README.md (4282 bytes)

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 3 | Install Playwright with `npm i --no-save playwright` | STALE | package.json devDependencies has `playwright 1.65.1` | delete |
| 2 | 5-24 | Manual preview script, then save-conflict | RESTATES | save-conflict and pdf-flatten are in scripts/test-browser.mjs:27,32, which owns the preview | delete; say "runs in npm run test:browser" |
| 3 | 28 | save-conflict purpose | RESTATES | script header | delete |
| 4 | 30 | Rust side covered by cargo test | RESTATES | src-tauri/src/files.rs tests | delete |
| 5 | 32-38 | pdf-unchanged: manual, needs the signed GPO PDF | JUDGMENT | scripts/test-browser.mjs:72 | keep (it's the only manual one) |
| 6 | 40-45 | pdf-flatten purpose and commands | RESTATES | test-browser.mjs:32 | delete |
| 7 | 47 | "on bbb. Browser plugin not available." | STALE | leftover from an agent session; the host name means nothing to readers | delete |
| 8 | 49 | Full-disk tests, WRITAN_FULL_DIR, unshare | RESTATES | src-tauri/src/files.rs:569, 642-647 | delete |
| 9 | 51 | desktop-open.py checks the launcher via GIO | RESTATES | tests/stress/native/desktop-open.py | shorten |
| 10 | 53-59 | macOS slide clipboard manual smoke test | HUMAN (manual QA) | — | keep |
| — | — | pdf-page-select.mjs, pdf-rotate-note.mjs not mentioned; pdf-rotate-note isn't in test-browser.mjs | gap | test-browser.mjs:55 has only pdf-page-select | note |

Deletable: about 2.7 KB.

## tests/stress/corpus/README.md (986 bytes)

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 3 | manifest.tsv columns and categories | RESTATES | corpus/manifest.tsv | keep (it has no header doc of its own) |
| 2 | 5 | fetch.sh rejects mismatches; don't update a hash to make a download pass | JUDGMENT | corpus/fetch.sh | keep |
| 3 | 7 | Only irs-fw9-password.pdf committed; used by ui/offline-ocr.mjs | ENFORCEABLE | both exist | CI: `git ls-files tests/stress/corpus/files` must equal that one file. S |

Deletable: about 0.2 KB.

## tests/stress/samples/README.md (1138 bytes)

| # | lines | claim | class | evidence | action |
|---|---|---|---|---|---|
| 1 | 3 | Generated fixtures; regenerate "on bbb" with make-corpus-samples.py | RESTATES + STALE (host) | samples/make-corpus-samples.py | drop "on bbb" |
| 2 | 5-7 | Which test covers each sample | RESTATES | crates/office-core/tests/docx_table_order.rs, crates/office-word/tests/cjk_numbering.rs, tests/stress/ui/tracked-changes.mjs | delete. Covers 3 of about 60 samples; the README title "Corpus fix samples" misdescribes the folder |
| 3 | 9 | Content controls preserved; rendering is a limitation | JUDGMENT | — | keep |

Deletable: about 0.6 KB.

---

## Checks to write (ranked by value/effort)

1. **`pr-checks.yml` job `body`: PR description schema (S-M).** Run it on `pull_request: [opened, edited, synchronize]`. Read `github.event.pull_request.body` through env, as `title` does, and parse it with a small `scripts/check-pr-body.mjs`. It fails when:
   - one of `## What changed`, `## Screenshots`, `## Evidence` or `## Known limitations` is missing, or is empty after stripping `<!-- … -->` and a lone `-`;
   - Screenshots has neither an image (`![…](…)` or `<img`) nor exactly `No visible change.`;
   - Evidence has no inline code or fenced block, or is only "tests pass";
   - the last non-empty line, when present, doesn't match `^Created with (.+?)(?: in (.+?))?\.$`;
   - the model part matches no pattern in a new `.github/pr-models.txt`. The patterns encode AGENTS.md:7-11: `^Claude (Opus|Fable|Sonnet) \d`, `^Sol \d`, `^Astra`, `^Muse Wonder Full`, `^SWE`, `^Neon(?! orchestrator)`;
   - the model part is a bare nickname without a version digit.

   Release PRs (`chore(release):`) are exempt. Human PRs (no model line) stay allowed. Limit: it checks what the PR declares, not which model actually ran.
2. **`pr-checks.yml` job `trailers` (S).** Check out with `fetch-depth: 0`. When the body has a model line, every commit in `origin/$BASE..HEAD` must carry `Co-Authored-By: <name> <email>` (`git log --format='%(trailers:key=Co-Authored-By,valueonly)'`).
3. **`scripts/check-shortcuts.mjs` (M).** Scan `src/**/*.tsx` and `plugins/**/*.ts` for `⌘⌥⇧⌃` in string or JSX text. Skip comments, arguments of `shortcut(`, `platform.shortcut(` and `withKeys(`, `label=` on `IconButton` or `CommandButton` (`IconButton` applies `shortcut()`, src/components/ui.tsx:134, and `CommandButton` wraps it, src/editors/docx/DocxEditor.tsx:550), `<Kbd keys=`, menu-item `shortcut:` fields (rendered through Kbd, ui.tsx:516), and `platform.isMac ?` ternaries. Run it in ci.yml `frontend` or as an `npm run lint` step. A lighter way to get most of the benefit: widen `shortcut()` to every `title=` and `aria-label=` by convention, through a `Tooltip` component.
4. **Screenshot image check, part of check 1 (M).** Download each image in the Screenshots section and fail at the full-window sizes 2800×1800, 1400×900 and 1280×720 (uncropped). Pair it with `shot()` throwing when the target is clipped by the viewport (harness.mjs:164) and a lint requiring `deviceScaleFactor` wherever a script creates a context and calls `.screenshot(`.
5. **Release-PR check (S).** For a title `chore(release): X.Y.Z`, the five version files must equal X.Y.Z, and CHANGELOG.md's top section must be `## X.Y.Z — YYYY-MM-DD` with `### Plus N more` and a compare link. The `plugin-<id>-<version>` pre-release must exist for each downloaded plugin. Add a release.yml guard: `GITHUB_REF_NAME == v<tauri.conf.json version>`.
6. **`scripts/check-pins.mjs` (S).** Every `wasm-bindgen@`, `--version 0.2.x` and "wasm-bindgen-cli 0.2.x" in ci.yml, build.yml, web.yml, release-cache.yml and *.md must equal the pin in crates/Cargo.toml:61. Also have engine.mjs compare `wasm-bindgen --version` to the pin at runtime.
7. **Nightly notes gate (S).** nightly.yml `prepare`: when `inputs.notes != ''`, require `inputs.notes_key` to equal `secrets.NIGHTLY_NOTES_KEY`. Agents can't read the secret, and they share the maintainer's account, so `github.actor` can't tell them apart. A matching Claude Code PreToolUse hook could block `gh workflow run nightly.yml … -f notes` and `gh release edit v*-nightly-*`. That only covers Claude Code.
8. **Case-collision and repo hygiene (S).** In ci.yml `changes` or a new tiny job: `git ls-files | tr A-Z a-z | sort | uniq -d` must be empty, and `tests/stress/corpus/files` must hold only the allowed file.
9. **Markdown link and path check (S).** A `scripts/check-docs.mjs` that resolves every relative link and every backticked repo path in AGENTS.md, CONTRIBUTING.md and docs/internals/*.md (it would have flagged "on bbb", but not missing xlsx). Run it in pr-checks.yml.
10. **`typecheck` builds the engine first (S).** `"typecheck": "node scripts/engine.mjs && tsc-rs …"`. That removes the CONTRIBUTING.md:36 caveat. Add `engines` to package.json for the Node range.
11. **Model-review gate (M, needs a maintainer decision).** A required check that passes when a review's last line names a model other than the body's `Created with` model.

## Surprising / contradictions / duplication

- **PR-title rule written 5 times** (AGENTS.md:24, CONTRIBUTING.md:15-21, releasing.md:73-75, pr-checks.yml:3-10, template:2). The workflow enforces it. Keep the workflow and one example line.
- **Browser-test setup duplicated verbatim** (development.md:72-79 = tests/stress/README.md:22-29). The **CI summary** appears 3 times (development.md:70, stress/README.md:33, ci.yml:3) and the first two are incomplete. **Release output names** appear twice (development.md:154, releasing.md:25/125-129).
- **AGENTS.md:12 vs :41.** "If unsure of your model, don't open a PR" vs "if you can't tell which model you are, name only the harness" (which implies opening one).
- **CONTRIBUTING.md:45 vs the maintainer's memory notes.** CONTRIBUTING says wait for a different model's review before merging. The maintainer's saved guidance says the review is optional and agents squash-merge on green. One of them should change before a review gate is enforced.
- **Harness attribution vs AGENTS.md.** Claude Code's injected PR attribution is `🤖 Generated with [Claude Code]…`, but AGENTS.md:35-41 requires `Created with <model> in <harness>.` as the last line. A body check that requires the last line will fail PRs that follow the harness default unless the check allows a trailing harness line.
- **CONTRIBUTING.md:39 "don't hard-code ⌘ or ⌥"** is misleading as written. The codebase deliberately writes shortcuts Mac-style everywhere (src/lib/platform.ts:33-36) and converts them in `shortcut()`, IconButton and Kbd. The real rule is "text with ⌘ must pass through shortcut() or a component that applies it".
- **releasing.md:139 vs plugins/latex/plugin.json.** The doc says LaTeX is at 1.0.2. The release commit 22f2dcb0 reset it from 1.1.0 to 1.0.0, although `plugin-latex-1.1.0` already exists. That's worth a look in case installed copies treat 1.0.0 as older than what they have (out of scope here).
- **Agent-session leftovers in READMEs:** "on bbb" (native/README.md:47, samples/README.md:3), "Browser plugin not available.", and "this host disallows…" (stress/README.md:39).
- **native/README.md documents a manual preview loop** for scripts that `npm run test:browser` already runs (save-conflict, pdf-flatten). pdf-rotate-note.mjs is neither documented nor in the curated list.

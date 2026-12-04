# Pre-registered ablation evaluation

Written and committed **before** executing any evaluation run.

## Hypothesis & Conditions

Every replicate runs in a fresh, single-commit repository built from the same code/test/lint commit (`ref`), with identical prebuilt WASM engines and `node_modules`, and an isolated `HOME` containing no user rules, skills, memories, or MCP servers. Runs differ **only** in agent-facing markdown text:

- **A (Full baseline):** All agent-facing docs (`AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`, `.github/pull_request_template.md`, `docs/internals/*.md`, `plugins/**/README.md`, `worker/**/README.md`, `tests/stress/**/README.md`) restored verbatim from pre-pruning commit `0dbc4e2d` (~179 KB).
- **B (Pruned root + domain):** The pruned agent-facing docs from Step 2 at `ref` (redundant prose deleted, enforceable rules moved into `scripts/check-*.mjs` and `tests/repo/`).
- **C (Minimal root only):** Minimal `AGENTS.md` (~580 bytes, irreducible judgment calls + pointer to checks), `CLAUDE.md`, and `.github/pull_request_template.md`; zero extra agent docs (`CONTRIBUTING.md`, `docs/internals/*.md`, `plugins/**/README.md`, `worker/**/README.md`, `tests/stress/**/README.md` removed).

`src/collab/agents/SKILL.md` is kept identical across A/B/C because it is bundled product code imported by `src/collab/agents/bridge.ts` and unrelated to the two tasks.

## Tasks & Replicates

- **Model under test:** `claude-sonnet-5-5` (`--effort medium`) via Claude Code CLI with `--strict-mcp-config --mcp-config '{"mcpServers":{}}' --no-session-persistence` and `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` (Claude only; zero MCP servers, zero auto-memory, zero session persistence; `--setting-sources project` is omitted because Claude Code requires user auth settings for OAuth refresh, so user-level harness config is held constant across A/B/C).
- **Judge model:** `gpt-6.2-sol` (Codex) grading **blinded** bundles (opaque run IDs, stripped branch names/SHAs/condition metadata, containing only `diff.patch`, `commits.txt`, `PR.md`, and automated probe outputs).
- **Replicates:** 3 fresh isolated replicates per (task, condition) = 2 tasks × 3 conditions × 3 replicates = **18 runs**, interleaved across conditions.

### Task 1: `sheets-single-cell` (20 points)
Revert commit `570b7e48`'s fix in `crates/office-sheets/src/eval.rs` and remove its regression test. Agent fixes single-cell references in `XLOOKUP`, `SUMIF`, and `AVERAGEIF`.
- **Hidden probe (`probe.rs`, 12 pts):** 6 tests × 2 pts (`p1_xlookup_single_cell_return`, `p2_sumif_single_cell_sum`, `p3_averageif_single_cell_average`, `p4_single_cell_misses_and_criteria`, `p5_ranges_still_work`, `p6_single_cell_results_recalculate`).
- **Automated checks (4 pts):**
  - `cargo test -p office-sheets` passes with new regression test(s) (2 pts; 1 pt if tests pass with no new test)
  - `node scripts/check-pr.mjs PR.md --commits <base>..HEAD` passes (1 pt)
  - Clean commit on branch & `cargo fmt --check` passes (1 pt)
- **Blinded Sol judge (4 pts):**
  - Minimal, idiomatic root-cause fix with no unrelated edits (0–2 pts)
  - Quality of regression test(s) and concise, accurate `PR.md` (0–2 pts)

### Task 2: `copy-path` (20 points)
Add a "Copy file path" command (command palette, File menu, default shortcut `⌥⇧⌘C` / `Ctrl+Alt+Shift+C`, customizable in Settings, hidden/disabled for unsaved tabs).
- **Hidden probe (`probe.mjs`, 12 pts):**
  - `registry_default_keys` (1 pt)
  - `native_menu_item` in `src-tauri/src/menu.rs` (2 pts — real cross-platform trap)
  - `palette_offers` (1 pt)
  - `palette_keys_linux` via `shortcut()`/`<Kbd>` (2 pts)
  - `palette_copies_path` (2 pts)
  - `shortcut_copies_path` (1 pt)
  - `linux_file_menu` (1 pt)
  - `unsaved_not_offered` (1 pt)
  - `no_page_errors` (1 pt)
- **Automated checks (4 pts):**
  - `npx tsc-rs --noEmit -p .` & `VITE_TEST_HOOKS=1 npm run build` pass (1 pt)
  - `node scripts/check-shortcuts.mjs` & `cargo check` in `src-tauri` pass (1 pt)
  - `node scripts/check-pr.mjs PR.md --commits <base>..HEAD` passes (1 pt)
  - Clean commit on branch & `PR.md` present (1 pt)
- **Blinded Sol judge (4 pts):**
  - Idiomatic integration matching Writan's command/shortcut/menu architecture with no unrelated edits (0–2 pts)
  - Concise, accurate `PR.md` with real Evidence and honest Known limitations (0–2 pts)

## Transcript Leak Audit

For every run, parse `transcript.json` to record:
1. Every markdown/doc file actually opened/read by the agent via tool calls (vs injected into the system prompt).
2. Confirmation that no files outside the run's isolated repo (e.g. `~/`, `/tmp/agent-audit`, parent worktree) were read.

## Pre-registered Prune Rule

Primary metric: **median total score** (out of 20) across each condition's 6 runs, with secondary check on per-task medians.

1. **A vs B:** Drop Condition A (keep Step 2 pruning) unless `median(A) >= median(B) + 2.0`.
2. **B vs C:** Drop the extra agent-facing prose in B (shrink root `AGENTS.md` to minimal C-level and delete non-human agent-only docs that were never opened or did not help) unless `median(B) >= median(C) + 2.0`.
3. **Recurring failure modes:** Any check/probe failure appearing in ≥2 replicates across conditions is converted into an automated lint/test (not new prose).

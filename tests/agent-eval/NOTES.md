# Agent-text pruning, round 4: working notes

A running log, newest last. The finished scorecard is in RESULTS.md.

## 2026-12-04 — audit

- Baseline (`node tests/agent-eval/inventory.mjs 0dbc4e2d`): 192,495 bytes of agent-facing text
  (root 6.5 KB, process 5.6 KB, domain 167 KB, skill 13 KB). Human docs (127 KB) are out of scope.
- Three auditors (2 × Claude Opus 5.5, 1 × Gemini 4 Neon) classified every claim; ledgers are in `audit/`
  with the brief they followed (`audit/BRIEF.md`).
- Only the PR title rule was enforced; it was written out five times. Everything else in AGENTS.md's process
  section is checkable.
- The skill shipped to outside agents (`src/collab/agents/SKILL.md`) mostly repeats its own MCP tool
  descriptions. It is product text, so it is pruned and drift-checked, but not part of the ablation below
  (that would need an MCP-driven task).
- Contradictions found: AGENTS.md on "unsure which model you are"; CONTRIBUTING.md's review-before-merge vs
  the maintainer's practice; "don't hard-code ⌘" vs the codebase writing shortcuts Mac-style on purpose.

## Eval tasks (hidden probes, verified against the reference before any run)

- `sheets-single-cell`: commit 570b7e48's fix reverted and its regression test removed. Probe
  `tasks/sheets-single-cell/probe.rs`: reference fix 6/6, broken code 1/6.
- `copy-path`: a new "Copy file path" command (palette, File menu, ⌥⇧⌘C). Probe
  `tasks/copy-path/probe.mjs` drives the built app. Hidden trap: on a Mac, app shortcuts only fire if the
  native menu (`src-tauri/src/menu.rs`) has the item; nothing in the docs or checks says so.

## 2026-12-04 — checks, pruning, eval

- Checks written by Claude Opus 5.5 agents (PR, shortcuts, screenshots, skill) and Gemini 4 Neon agents (docs,
  pins, repo files, parity tests); docs pruned by both. A Gemini 4 Neon session then wired CI, pruned
  AGENTS.md/CONTRIBUTING.md, and wrote PREREG.md, conditions.mjs, grade.mjs before any run.
- GPT-6.2 Sol (Codex) reviewed the checks: 12 findings, 9 fixed, 1 declined (CONTRIBUTING's mandatory
  second-model review; the maintainer treats review as optional), 2 doc nits fixed.
- 18 runs, then scoring, the prune decision and the two new checks: see RESULTS.md.

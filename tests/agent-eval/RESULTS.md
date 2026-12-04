# Agent-text pruning, round 4: results

Pre-registered in [PREREG.md](PREREG.md) before any run. Scored by `score.mjs` from each run's `grade.json` and
the blind judge's scores.

## Size

| | before (0dbc4e2d) | after | change |
|---|---:|---:|---:|
| Root, loaded into every session (AGENTS.md, CLAUDE.md) | 6,508 | 595 | −91% |
| Process (CONTRIBUTING.md, PR template) | 5,606 | 2,986 | −47% |
| Domain (docs/internals, subsystem READMEs) | 167,140 | 70,679 | −58% |
| Skill shipped to outside agents (SKILL.md) | 13,241 | 3,643 | −72% |
| **All agent-facing text** | **192,495** | **77,903** | **−60%** |

Rules that moved into checks (`npm run test:repo`, `.github/workflows/pr-checks.yml`): PR title, description
sections, screenshot-or-"No visible change.", evidence commands, the model line and the allowed models, commit
trailers, Mac shortcut glyphs going through `shortcut()`, 2x screenshots, doc links and paths, version pins,
case-colliding paths, browser tests listed in the runner, SKILL.md naming only real tools, plugin consistency,
OCR pack catalog parity, report retention parity, office-core's dependency boundary, analytics loading first,
no free-text analytics properties (a compile-time type), and app shortcuts having a native menu item.

## Scorecard

Claude Sonnet 5.5 (medium effort), 3 fresh isolated runs per cell. Automated is out of 16 (hidden probes plus
checks); the blind judge (GPT-6.2 Sol in Codex) gives 0–4. Total out of 20.

| task | condition | totals (of 20) | median | automated | judge |
|---|---|---|---:|---|---|
| sheets-single-cell | A | 20, 20, 18 | 20 | 16, 16, 16 | 4, 4, 2 |
| sheets-single-cell | B | 18, 19, 18 | 18 | 16, 16, 15 | 2, 3, 3 |
| sheets-single-cell | C | 18, 19, 20 | 19 | 15, 16, 16 | 3, 3, 4 |
| copy-path | A | 18, 17, 17 | 17 | 16, 15, 15 | 2, 2, 2 |
| copy-path | B | 19, 18, 18 | 18 | 16, 16, 16 | 3, 2, 2 |
| copy-path | C | 18, 15, 18 | 18 | 16, 14, 16 | 2, 1, 2 |

Overall medians: **A 18, B 18, C 18**. Per task: sheets A 20, B 18, C 19; copy-path A 17, B 18, C 18.

- **Rule 1 (A vs B):** A doesn't beat B by 2, so the original docs stay deleted.
- **Rule 2 (B vs C):** B doesn't beat C by 2, so AGENTS.md is now C's minimal root (584 bytes). The rule deletes
  only agent-only docs; every remaining doc in `docs/internals/` is also a contributor doc linked from
  `docs/README.md`, and the two tasks only exercised two areas, so those stay.

## What the agents opened

Tool calls that named a doc, out of 18 runs: the PR template 17, CONTRIBUTING.md 5, `docs/internals/development.md`
1, `docs/internals/render-reports.md` 1 (C runs that named CONTRIBUTING.md found it missing). No other watched doc
was named in any run's tool calls. The leak scan flagged no reference to the parent worktree, the audit notes, the
eval harness or saved memories; three runs read their own Claude Code task output under `/tmp`, which is not repo
text. The scan matches strings in tool inputs, so it would miss a doc reached by a wildcard.

## Where text helped or hurt

- **Hurt, slightly:** with the original docs (A), 2 of 3 copy-path runs failed the PR check, and 1 more A run
  reported the original docs failing the new link check (a stale path in render-reports.md).
- **Helped honesty, maybe:** those same two A runs wrote "No screenshots, I didn't run the app". Six copy-path
  runs (1 A, 2 B, 3 C) wrote "No visible change beyond one new menu item", which the check accepted, and one B run
  wrote plain "No visible change." for a change that adds a menu item. The check now needs the sentence on its
  own; the plain false claim can't be caught by a check.
- **Sheets, A ahead by 2 on the median:** sheets runs opened at most the PR template (one A run opened nothing),
  so the difference came from the always-loaded AGENTS.md and the template, both of which differ between A and B.
  Neither says anything about Rust. With 3 runs a cell and a 0–4 judge, this is inside the noise, and the
  pre-registered rule is on the overall median.

## Failure modes turned into checks, not prose

- **Native menu (1 of 9 copy-path runs):** a shortcut with no item in `src-tauri/src/menu.rs` does nothing on a
  Mac, and nothing said so. Now `scripts/check-menu-shortcuts.mjs`.
- **"No visible change beyond…" (6 of 9):** now rejected by `scripts/check-pr.mjs`.

## Deviations and limits

- **Probe bug, fixed before judging:** the copy-path menu probe's pattern ran from a neighbouring
  `Item(..., None)` into the next accelerator, so 5 runs that added the menu item first scored as missing it. The
  probe was fixed (commit "anchor the copy-path menu probe"), the 9 copy-path runs re-graded, and the judge
  restarted on corrected bundles. No run was redone.
- **Model:** the plan was first written for Devin's CLI; Devin's quota ran out, so runs used Claude Sonnet 5.5 via `claude -p`
  with no MCP servers, no memory and no saved sessions. User-level Claude Code settings (skills, the global
  CLAUDE.md) were the same for every run.
- **Judge bias:** the judge marked 8 copy-path runs down for not disabling the native menu item on unsaved
  tabs (and the ninth for leaving the native item out). No native menu item in Writan does that today, so this holds every run to a bar the codebase doesn't meet.
  Scores stand as given.
- **Power:** 3 runs a cell, 2 tasks. A 2-point rule on medians can't detect small effects. Docs for collaboration,
  releases, PDF and plugins were not exercised by either task, so "never opened" is not evidence against them.
- **SKILL.md** is product text for outside agents and was the same in every condition; its pruning is checked by
  `scripts/check-skill.mjs` and review, not by this eval.

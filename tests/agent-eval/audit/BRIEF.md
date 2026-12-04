# Agent-text audit brief (shared by all shards)

Repo: /home/eli/.t3/worktrees/writan/t3-743e3661-91eed6acbeff146b (Writan: Tauri + React + Rust office suite).
Read-only task. Do not edit, commit or push anything in the repo. Write only your output file under /tmp/agent-audit/.

Goal: we are replacing unstructured agent-facing text (AGENTS.md, CONTRIBUTING.md, internal docs, skills) with
executable code, types, lints and tests, and keeping only text that automated checks cannot replace.

For each file in your shard, split it into claims (one sentence or bullet, or a short paragraph that makes one point)
and classify every claim as exactly one of:

- RESTATES: says what the code, types, config, CI workflow or package.json already say. An agent reading the code gets
  the same fact. Cite the code location (path:line) that states it. Proposed action: delete.
- STALE: wrong or out of date versus the code today. Cite the evidence. Proposed action: delete or fix.
- ENFORCEABLE: a rule an agent must follow that a linter, type, test, CI step or script could check or make
  impossible to break (naming patterns, required files, forbidden strings, link validity, "always call X before Y" when
  an API could require it, required flags). Say exactly what check would enforce it, where it would run (CI workflow
  file, script, Rust/TS test), and how hard (S/M/L). Proposed action: write the check, then delete the prose.
- JUDGMENT: needs human or agent judgment that no check can make (why a design choice was made, trade-offs, what a
  reviewer should look at, product taste, non-obvious hazards that only bite at runtime on another OS). Proposed
  action: keep, and give a shorter wording if the current one is wordy.
- HUMAN: written for end users or the maintainer as a person (user-facing docs, release runbooks with secrets/manual
  steps, privacy commitments), not instructions for coding agents. Proposed action: keep, out of scope.

Verify against the code. Do not guess: grep for the function, flag, script, path or workflow each claim names. A claim
that names a path or command that no longer exists is STALE.

Output: a Markdown file at the path your shard names, with:
1. A table per file: `| # | lines | claim (<=15 words) | class | evidence (path:line) | action |`
2. Per file: bytes, and the bytes you estimate could be deleted (RESTATES + STALE + ENFORCEABLE once checked).
3. A list "Checks to write" ranked by value/effort: for each ENFORCEABLE claim worth doing, the exact check
   (e.g. "scripts/check-docs.mjs: fail if any relative Markdown link in *.md does not resolve; run in ci.yml job X").
4. A short list of anything surprising (claims that contradict each other across files, duplicated text across files).

Keep it factual and terse. Final reply: path of your output file and a 5-line summary.

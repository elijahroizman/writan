# Notes for AI agents

- One goal per pull request. Keep unrelated changes out.
- Only Opus, Fable, Sonnet, Sol, Astra, Muse Wonder Full, SWE, and plain Neon may open pull requests.
- Use `.github/pull_request_template.md`, end the description with `Created with <model> in <harness>.` (full public model name), and end each commit with a `Co-Authored-By:` trailer.
- Before finishing, run `node scripts/check-pr.mjs PR.md` (if writing a PR) and the repo checks in `scripts/check-*.mjs`.
- Nightlies are maintainer-requested only; never pass `-f notes` or edit nightly release notes.

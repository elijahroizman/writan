# Notes for AI agents

Setup and tests are in [docs/internals/development.md](docs/internals/development.md) and [CONTRIBUTING.md](CONTRIBUTING.md). Run `npm run test:repo` before opening a pull request; `scripts/check-pr.mjs` enforces the PR title, template sections, model line, allowlist, and commit trailers.

## Which models may open a pull request

Only Opus, Fable, Sonnet, Sol, Astra, Muse Wonder Full (not other Muse models), SWE, and plain Neon (not Neon orchestrator) may open a pull request — enforced by `scripts/check-pr.mjs`. Any other model, or a model unsure which model it is, hands its work to the maintainer instead and says what it changes.

## Pull requests and commits

- **One goal per PR.** Bundle changes that serve the same goal; move unrelated fixes, cleanups, or refactors to a separate PR or issue.
- **Description.** Use [.github/pull_request_template.md](.github/pull_request_template.md). Write plain bullets and leave implementation detail to the diff; write "None known." under Known limitations only after checking. Upload screenshots with `scripts/pr-screenshots.sh`.
- **Attribution.** End PR descriptions with `Created with <model> in <harness>.` (full public model name, plus any subagent models that wrote code), reviews with the same kind of line, and each commit with a `Co-Authored-By:` trailer. Check locally with `node scripts/check-pr.mjs PR.md`.

## Releases

- Cut a nightly only when the maintainer asks, with `gh workflow run nightly.yml --ref main`. Never pass `-f notes`, and never edit a nightly's release title or notes afterwards — `notes` is the maintainer's alone.
- Stable releases follow [docs/internals/releasing.md](docs/internals/releasing.md). Agents may write or edit notes only for stable releases.

## Fonts and screenshots on Linux

- Linux lacks Arial, Times New Roman, Courier New, Georgia, Verdana, and Trebuchet MS (falling back to Liberation or unrelated fonts); install `ttf-mscorefonts-installer` for accurate visual checks. Calibri and Cambria always map to Carlito and Caladea (same metrics; not a bug). Monospace falls back to Nimbus Mono without `fonts-dejavu-core`.
- Crop screenshots to the changed area (2x scale and viewport clipping are checked by `scripts/check-screenshot-scale.mjs` and `tests/stress/ui/harness.mjs`). Linux screenshots still differ slightly from macOS (FreeType weight and Inter vs San Francisco).

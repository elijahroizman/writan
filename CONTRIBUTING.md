# Contributing

Pull requests from outside the project are welcome. Opening one doesn't mean it will be merged, so for a large change, open an issue first and ask whether it fits.

## Bugs and ideas

Report bugs and suggest features in [GitHub issues](https://github.com/elijahroizman/writan/issues). For a bug, include the Writan version, your OS, and a file that reproduces it if you can share one.

## Pull requests

- **One idea per PR.** Bundle changes that serve one fix, feature, or cleanup; move unrelated work to a separate PR or issue.
- **Title and description.** Follow Conventional Commits (e.g. `fix(excel): keep column widths when a sheet is renamed`) and fill every section of [.github/pull_request_template.md](.github/pull_request_template.md). Write plain bullets and leave implementation detail to the diff; write "None known." under Known limitations only after checking. Drag screenshots into GitHub, or upload them with `scripts/pr-screenshots.sh`. CI checks the title with `.github/workflows/pr-checks.yml`.
- **Checks.** Run `npm run test:repo`, `npm run typecheck` (after `npm run engine` or `npm run build` has built the engine), `npm run build`, and `cargo check` in `desktop/app` when touching Rust. See [docs/internals/development.md](docs/internals/development.md) for setup and browser tests.
- **Models.** Only Opus, Fable, Sonnet, Sol, Astra, Muse Wonder Full, SWE, and plain Neon (not Neon orchestrator) may open a PR, and a model may not review its own PR. A model that isn't on that list, or can't tell which model it is, hands its work to the maintainer instead. If a model made the change, end the description with `Created with <model> in <harness>.`, naming every model that wrote part of it (the one opening the PR first) and, on a review, the reviewer; if you wrote it yourself, leave that line out.

## Releases

See [docs/internals/releasing.md](docs/internals/releasing.md).

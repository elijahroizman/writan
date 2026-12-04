# Contributing

Pull requests from outside the project are welcome. Opening one doesn't mean it will be merged, so for a large change, open an issue first and ask whether it fits.

## Bugs and ideas

Report bugs and suggest features in [GitHub issues](https://github.com/elijahroizman/writan/issues). For a bug, include the Writan version, your OS, and a file that reproduces it if you can share one.

## Pull requests

- **One goal per PR.** Bundle changes that serve one fix, feature, or cleanup; move unrelated work to a separate PR or issue.
- **Title and description.** Follow Conventional Commits (e.g. `fix(excel): keep column widths when a sheet is renamed`) and fill every section of [.github/pull_request_template.md](.github/pull_request_template.md). Write plain bullets and leave implementation detail to the diff; write "None known." under Known limitations only after checking. Drag screenshots into GitHub, or upload them with `scripts/pr-screenshots.sh`. CI checks the title, sections, model line, and commit trailers with `scripts/check-pr.mjs`.
- **Checks.** Run `npm run test:repo`, `npm run typecheck` (after `npm run engine` or `npm run build` has built the engine), `npm run build`, and `cargo check` in `src-tauri` when touching Rust. See [docs/internals/development.md](docs/internals/development.md) for setup and browser tests.
- **Models.** Only models on [AGENTS.md](AGENTS.md#which-models-may-open-a-pull-request)'s list may open a PR, and a model may not review its own PR. If a model made the change, end the description with `Created with <model> in <harness>.`; if you wrote it yourself, leave that line out.

## Releases

See [docs/internals/releasing.md](docs/internals/releasing.md).

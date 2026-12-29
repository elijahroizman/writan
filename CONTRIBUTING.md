# Contributing

Pull requests from outside the project are welcome. Opening one doesn't mean it will be merged, so for a large change, open an issue first and ask whether it fits.

## Bugs and ideas

Report bugs and suggest features in [GitHub issues](https://github.com/elijahroizman/writan/issues). For a bug, include the Writan version, your OS, and a file that reproduces it if you can share one.

## Pull requests

- **Title and description.** Follow Conventional Commits (e.g. `fix(excel): keep column widths when a sheet is renamed`) and fill every section of [.github/pull_request_template.md](.github/pull_request_template.md). Write plain bullets and leave implementation detail to the diff; write "None known." under Known limitations only after checking. Drag screenshots into GitHub, or upload them with `scripts/pr-screenshots.sh`. CI checks the title with `.github/workflows/pr-checks.yml`.
- **Checks.** Run `npm run check:changed` before each push: it runs the quick checks your changes need, side by side. For the rest, run `npm run test:repo`, `npm run typecheck` (after `npm run engine` or `npm run build` has built the engine), `npm run build`, and `cargo check` in `src-tauri` when touching Rust. [Development](docs/internals/development.md) covers setup, and [testing](docs/internals/testing.md) says what to run for which change.
- **Commits.** A nightly's notes list every `feat` commit that reaches main, so title those for someone using Writan. Use `refactor`, `test` or `chore` for the steps on the way.
- **Docs.** Update the page in `docs/user/` when people will notice the change, following [the rules for docs](AGENTS.md#documentation).
- **Interface.** Build UI from the components Writan already has. Look in `src/components/ui.tsx` first, then at how the nearest similar screen does it. Don't write a lookalike of an existing control or restyle one for a single screen; if it falls short, extend the shared one. Add a new component only when nothing existing does the job, and say why in the pull request.
- **Performance check.** Open the pull request as a draft and mark it ready for review when the work and review are finished, or earlier if you suspect a slowdown. If it changes the app, CI compares its performance with main once it's ready, and again on every push after that. A draft gets every other check but can't merge.
- **Models.** If a model made the change, end the description with `Created with <model> in <harness>.`, naming every model that wrote part of it (the one opening the PR first) and, on a review, the reviewer; if you wrote it yourself, leave that line out.

## Releases

See [docs/internals/releasing.md](docs/internals/releasing.md).

# Testing

Run `npm run check:changed` before each push. It looks at what differs from `origin/main`, runs the quick checks those files need side by side, and prints only what fails. CI runs the rest, and `ci` has to be green to merge.

## Which change needs what

| You changed | Run before you push | CI adds |
| --- | --- | --- |
| Anything | `npm run check:changed` | |
| `src/` | The browser tests of that feature | Every browser test, the web build and the performance comparison |
| An engine in `crates/` | `cargo test -p <crate>` in `crates/` | Crates that depend on it, real files, LibreOffice and Microsoft's validator |
| What a saved Office file contains | Also [the validator](#microsofts-validator) | The same |
| How a page, sheet or slide is drawn | Also look at it, at 2x | |
| `src-tauri/` | `cargo test` in `src-tauri/` | Lint on all three systems, text recognition and sharing tests on macOS and Windows, files over SSH |
| Sharing or the relay | The [sharing tests](#browser-tests) | The same |
| `src-tauri/linux/` or packaging scripts | `scripts/check-linux-packages.sh` and `scripts/check-linux-nightly.sh` (need Docker) | The same |
| `src-tauri/windows/hooks.nsh` | `python3 scripts/check-windows-hooks.py` (needs `makensis`) | The same. It only compiles the script, so try a real upgrade before a release. |
| Something that could be slower | [The performance comparison](#performance) | The same, once the pull request is ready |

## Repo tests

`npm run test:repo` runs `tests/repo`: scripts, version pins, links in the docs, and rules that nothing else enforces. When something goes wrong twice, a test here is often the fix. `tests/properties` has tests for frontend code that runs without a browser, such as the PDF save steps.

## Engine tests

In `crates/`, `cargo test -p office-word` runs one crate's tests. The ones that read real files or need another app are left out unless you ask:

```sh
python3 crates/samples.py /tmp/office-samples
OFFICE_SAMPLES=/tmp/office-samples node scripts/engine-samples.mjs
```

This needs LibreOffice, .NET, and the Python packages python-docx, python-pptx and openpyxl.

## Microsoft's validator

`tests/office-validator` checks a file with Microsoft's Open XML SDK, which catches much of what makes Office offer to repair a file. It needs .NET 8 or newer.

```sh
dotnet run --project tests/office-validator -- file.xlsx
cd crates && cargo test --lib -- --ignored fit_offices_formats
```

The second command checks files the engines save. When you write a new part or element, add it to one of those tests. The validator misses some things, such as the order of a workbook's lists of slicers. The maintainer opens files in Office [before a stable release](releasing.md#cut-a-stable-release) for those, so a pull request needn't say that it wasn't tried there. Name a risk you found instead.

## Browser tests

They run the built app in Chromium with a fake desktop backend, so saving, recovery and closing work as in the app.

```sh
npx playwright install --with-deps chromium    # once
npm run build:test
npm run test:browser
```

- **One test:** run `npx vite preview --port 1420`, then `node tests/stress/ui/<test>.mjs`. Add `ENGINE=webkit` for the engine that Macs and Linux use, and `SLOWDOWN=6` for a slow computer (Chromium only).
- **Sharing tests** need the relay: `(cd src-tauri && cargo build -p collab-relay) && npm run test:browser -- --sharing`.
- **A new test** goes in a list in `scripts/test-browser.mjs`, or the repo tests fail.
- **Test hooks** are only in builds made with `VITE_TEST_HOOKS=1`, which `build:test` sets. They include `window.__workspace`, and fakes for the folder sidebar (`__fsFake`) and TeX (`__texFake`).
- **To try your own files** in the test build, link them in with `ln -s ../dev-samples dist/dev-samples`.

They don't cover real windows, menus, file dialogs, installers or updates. [The stress suite](../../tests/stress/README.md) lists the gaps and the manual checks.

## Performance

CI compares every pull request that changes the app with main, once it's no longer a draft. To do the same yourself, build both and compare them on one quiet machine:

```sh
VITE_TEST_HOOKS=1 npm run build    # in a checkout of main, and in yours
node scripts/perf-compare.mjs <main>/dist dist
```

- Use `npm run build`, never `build:test`, whose engine isn't optimized.
- It runs each scenario on both builds in turns, and reports what got slower, stalls the page or uses more memory. Memory is measured only in Chromium on Linux. `--webkit` runs WebKit.
- A scenario whose code is the same in both builds isn't compared. `--all` compares it anyway.
- Read the numbers for a normal-sized file first, with its peak memory (`peakMb`). A huge file shows where time goes, but most people never open one.

**When nothing measures your change**, add a scenario to `tests/stress/perf/bench.mjs` and list it in `scripts/perf-compare.mjs`. Both builds run it, so if main doesn't have the feature yet, mark the metric with `mainCannot`.

Other tools: `node tests/stress/perf/profile.mjs <file>` shows where opening a file spends its time, `tests/stress/perf/memory.mjs` shows what the engines hold, and `node scripts/perf-desktop.mjs` measures the packaged app's start.

## Real files

Files people send and files found on the web break things that made-up ones don't. `tests/stress/corpus` lists public documents to download, and `tests/stress/samples` holds small files made for one bug each. Commit only files made from scratch or in the public domain.

For PDFs, `scripts/compare-pdf-to-docx.mjs` measures [conversion to Word](pdf-to-word.md#measuring-a-change), and `scripts/compare-ocr.mjs` measures [text recognition](pdf-and-ocr.md#text-recognition).

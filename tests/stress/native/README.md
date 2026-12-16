# Native-side stress tests

Playwright scripts that fake the host backend (`window.__WRITAN_HOST__`). `save-conflict.mjs`, `pdf-flatten.mjs`, and `pdf-page-select.mjs` run in `npm run test:browser` (see `scripts/test-browser.mjs`). `pdf-rotate-note.mjs` runs standalone against a `VITE_TEST_HOOKS=1` preview.

## Manual checks

- `pdf-unchanged.mjs`: verifies unchanged PDF saves keep original bytes/signatures, undo restores them, and edits persist. Fetch the signed GPO PDF from `../corpus/manifest.tsv`, serve it at `/dev-samples/us-budget-2025-appendix.pdf` on a `VITE_TEST_HOOKS=1` preview (`http://localhost:4173/`), and run:

```sh
node tests/stress/native/pdf-unchanged.mjs http://localhost:4173/ chromium
node tests/stress/native/pdf-unchanged.mjs http://localhost:4173/ webkit
pdfsig /tmp/writan-pdf-chromium-unchanged.pdf
```

- On Linux, `python3 tests/stress/native/desktop-open.py` checks `desktop/services/linux/main.desktop` multi-file argument forwarding via GIO without launching Writan.

## macOS slide clipboard smoke test

Open the packaged Writan app on macOS and create a blank presentation. Run the steps below twice on fresh slides: first use the system menu bar's **Edit > Copy**, **Cut**, and **Paste**, then use **⌘C**, **⌘X**, and **⌘V**. The browser clipboard test does not exercise the macOS menu.

1. Insert and select a shape. Copy and paste it, then move the selected duplicate to a visibly different position. Cut it: only the moved shape should disappear. Paste: it should reappear at the moved position, not on top of the original.
2. Enter text in a slide text box and select a word. Copy and paste it at the end of the text. Select a different word and cut it, then paste it back. Check that the cut removes only that word, and paste restores it rather than inserting the previously copied word.
3. Focus Speaker notes and repeat the text steps with different words. Check that the pasted text stays in the notes and the slide is unchanged.

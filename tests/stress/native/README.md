# Native tests and checks by hand

These scripts run in a browser with a fake desktop backend. `scripts/test-browser.mjs` says which ones CI runs. The rest need a file we can't commit, or a real desktop.

## Unchanged and signed PDFs

Checks that saving an unchanged PDF keeps its bytes and signature, that undo restores them, and that edits are kept. Do this after changing how PDFs are saved.

1. Download the signed budget PDF listed in `../corpus/manifest.tsv`.
2. Serve it as `/dev-samples/us-budget-2025-appendix.pdf` from a `VITE_TEST_HOOKS=1` build at `http://localhost:4173/`.
3. Run:

   ```sh
   node tests/stress/native/pdf-unchanged.mjs http://localhost:4173/ chromium
   node tests/stress/native/pdf-unchanged.mjs http://localhost:4173/ webkit
   pdfsig /tmp/writan-pdf-chromium-unchanged.pdf
   ```

## Opening several files on Linux

`python3 tests/stress/native/desktop-open.py` checks that `src-tauri/linux/main.desktop` passes on every file, without starting Writan.

## Copy and paste on slides, on a Mac

The browser tests don't use the Mac's menu bar, so do this in the packaged app. Go through the steps twice, on new slides: first with **Edit > Copy**, **Cut** and **Paste** in the menu bar, then with ⌘C, ⌘X and ⌘V.

1. **A shape.** Copy and paste it, and move the copy. Cut the copy: only that one goes. Paste: it comes back where you moved it, not on top of the original.
2. **Text in a text box.** Copy a word and paste it at the end. Cut a different word, then paste it back. You should get the word you cut, not the one you copied.
3. **Speaker notes.** Do the same with other words. The text stays in the notes, and the slide doesn't change.

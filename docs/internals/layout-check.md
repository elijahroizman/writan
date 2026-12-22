# The layout check and screenshots

## Screenshots of the window

`src-tauri/src/snapshot.rs` takes a picture of the window with the webview's own screenshot: WKWebView's `takeSnapshotWithConfiguration` on macOS, WebView2's `CapturePreview` on Windows and WebKitGTK's `webkit_web_view_get_snapshot` on Linux. Each returns the visible page as a PNG at the screen's scale, and the `window_snapshot` command hands it to the page. `src/lib/capture.ts` crops it to an element or an area and scales it. Because the picture is the screen's own pixels, every CSS color, font and transform shows as it does on screen. The browser build has no screenshot: there a rendering report uses the editor's own drawing (`EditorHandle.preview`), and `view_document` draws.

`capture` can hide parts of the page while it takes the picture: rendering reports hide their own dialog and other people's carets, boxes and name tags (`.peer-*`), and `view_document` hides the carets and tags. The page hides them for two frames, so they flicker once.

Three things take screenshots:

- Rendering reports (`src/lib/renderReport.ts`): the document's view at up to 2× ([rendering reports](render-reports.md)).
- `view_app` (`src/collab/agents/frontend.ts`): the whole window, at most 1600 pixels wide.
- `view_document` (`src/collab/agents/screen.ts`): only the slide, page or cells the agent asks for, when they're on screen in the tab the person is looking at, the tab has the agent's last change, and no dialog covers it. A Word page only partly on screen is drawn instead, so the agent always gets the whole page. Only the scrolling area counts as on screen, not the sidebars or the sheet's headings over the cells. If the tab, slide, sheet or scroll changes while the picture is taken, the picture is dropped. When there's no screenshot, `view_document` draws the part from the engine's display list (`src/collab/agents/picture.ts`), with the same fonts, and says so. On a slide, each shape is outlined and labeled with its id either way. A label goes just outside its shape, or wherever around it covers the least text (`placeTags`).

The browser tests stand in for the webview with Playwright's own page screenshot (`window_snapshot` in `tests/stress/ui/harness.mjs`).

## The layout check

`src/check/` finds layout problems in a document open in the engines, and fixes them with the engines' own commands. The same code runs in three places, so they list the same problems:

- The sidebar's Check block (`src/check/CheckSection.tsx`). The first check waits for **Check layout**, because it lays out every slide or page; after that, the block checks again 0.8 seconds after each change while it's showing.
- The MCP tools `check_document` and `fix_problem` (`src/collab/agents/check.ts`), on the agent's copy of the document. `fix_problem` with `all` fixes one problem at a time and checks again in between, since each fix moves things.
- `writan check` (`src/headless.ts`).

Each problem has an id made of its kind and place (`overflow:2:7` is slide 2, shape 7), so an agent can name it in `fix_problem` after checking. A fix checks the document again first and runs only if the problem is still there, on the engine that was checked, as one undo step. `fix_problem` counts a fix only when its problem is gone afterwards.

**Presentations** (`slides.ts`) read each slide's display list, which the engine laid out with the real fonts, and the shapes' boxes. Text past its box compares each shape's drawn text with its box, allowing a quarter of a line. Contrast composites the fills drawn before the text under its middle (a picture under it skips the check) and uses WCAG 2's ratios: 3:1 for text 18 pt and up, or 14 pt bold, 4.5:1 below. Its fix makes all of the shape's text black or white, so it's offered only when that color reads well on everything behind the text. Titles that move compare each title placeholder's box with the one most titles share. A layout with no title placeholder, such as Blank in a new presentation, leaves titles in plain text boxes: `titles.ts` takes the slide's largest text, near its top, as its title, and lists one that sits or looks differently than most on that layout. An agent's `add_slide` copies those boxes, so its slides match to begin with. Shapes nearly lined up are 0.5 to 4 pixels off another shape's edge or middle, and aren't already lined up with something on that side. A font counts as mixed when the theme doesn't name it and it has under a fifth of the deck's text; bullets don't count.

**Word documents** (`word.ts`) use two engine functions added for the check: `splitParagraphs`, which lists each paragraph that breaks across pages with how many of its lines are on each, and `directLooks`, which lists the fonts and sizes set on each paragraph's text rather than by its style. A widow or orphan is a part of one line; a paragraph with a page or column break typed into it is split on purpose and left alone. The fix starts the paragraph on the next page, which helps only one that fits on a page. **Match the rest** takes away the font or size set on the paragraph's text, so it has its style's (`font` with `""`, `size` with 0). Every Word fix leaves a header, footer or note being edited first, since the check's paths are the body's.

**Workbooks** (`sheets.ts`) use the engine's `checkCells` (`crates/office-sheets/src/check.rs`), at most 50 of each per sheet: text that typing would have stored as a number, with the same parser typing uses, and formulas with `#REF!` outside their quoted text. `coveringCharts` lists the charts on top of filled cells, with how far right each covers none (`crates/office-sheets/src/view/charts.rs`); a new chart goes there to begin with.

Fonts: `src/check/fonts.ts` tells whether the computer has a font by measuring text in it against each generic family. Fonts Writan ships, and fonts its shipped ones match width for width, never count as missing.

## `writan check` and `writan render`

These need the engines and the page's fonts, so `src-tauri/src/headless.rs` starts Writan with one hidden window that loads `headless.html`, a second Vite entry, instead of the app. It skips the single-instance plugin, the window state, the menu and the rest of the app's setup, so a running Writan is untouched; on a Mac the process has no Dock icon. The page asks for the job (`headless_job`), opens the file in the engine, lays it out until the fonts it asked for have arrived, then prints the check or writes each picture with `write_file`, and ends the process with `headless_done`. Pictures are drawn as `view_document` draws them, as PNG. A run that takes more than five minutes stops with exit code 2.

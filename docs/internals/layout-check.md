# The layout check and screenshots

`src/check/` finds layout problems in an open document and fixes them. `src-tauri/src/snapshot.rs` takes pictures of the window. AI agents use both to see what they've made.

## One check in two places

The same code runs in the sidebar's **Check** block and in the MCP tools `check_document` and `fix_problem`. Add a check in `src/check/`, never in one of the two, so they keep listing the same problems.

- **A problem's id** is its kind and place, such as `overflow:2:7` for slide 2, shape 7. Agents pass it back to `fix_problem`, so an id has to stay the same between two checks of an unchanged document.
- **A fix checks again first**, and runs only if the problem is still there, as one undo step.
- **Fixing everything** goes one problem at a time with a check in between, since each fix moves other things. One that doesn't leave fewer problems isn't counted.
- **The first check waits for a click** in the sidebar, because it lays out every page or slide.

## What each check avoids

- **Contrast** skips text over a picture. The fix, black or white text, is offered only when it reads well on everything behind the text.
- **Titles** in a plain text box count too, since the Blank layout has no title placeholder. `src/check/titles.ts` finds them, and an agent's `add_slide` copies their place.
- **Word fixes** first leave a header, footer, note or text box that's being edited, because the check's paths are the body's.
- **A paragraph with a break typed into it** is split on purpose, so it's never a widow or orphan.
- **Blank pages and large gaps** are read from the finished pages (`crates/office-word/src/view/page_gaps.rs`), never noted while pages fill, so layout costs nothing more. What didn't fit is worked out again with the page filler's own `keep_back`. If that doesn't end the page where it ended, nothing is said. A new rule for where pages end needs a cause there too.
- **A button that closes a gap** has to pass `is_safe` there, which looks at what a deletion takes along: marks, controls, the paragraph between two tables. `random_documents_lose_only_the_gap` presses every button and compares all that's left.
- **A page someone ended on purpose** looks like a mistake only between two paragraphs of running text. Even then it has no button: fixing everything would take the breaks out of an exam with a question on each page.
- **Fonts** that Writan ships, or matches width for width, never count as missing.

## Screenshots

Screenshots come from the webview itself, so they show what's on screen, at the screen's scale. The browser build has none, and draws the document instead.

- `view_document` uses a screenshot only when the part an agent asks for is fully on screen, in the tab the person is looking at, with the agent's last change in it and no dialog over it. Otherwise it draws that part from the engine's display list and says so.
- If the tab, slide, sheet or scroll position changes while the picture is taken, it's dropped.
- Other people's carets, boxes and name tags are hidden for two frames while it's taken, so they flicker once.
- [Rendering reports](render-reports.md) also hide their own dialog.

Browser tests use Playwright's page screenshot instead (`window_snapshot` in `tests/stress/ui/harness.mjs`).

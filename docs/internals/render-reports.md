# Rendering reports

A rendering report is how someone can file a public GitHub issue for a document that renders wrongly. It is deliberately separate from [usage analytics](analytics.md): analytics are anonymous and cannot carry content by construction; a report carries content only after the person inspects a preview, reads that the report will be public, and presses **Send report**.

## Flow

`report-render` in `state/shortcuts.ts` is the command behind **File → This Document Looks Wrong…**, the command palette and the tab menu. The web guest build has the same dialog behind its **Looks wrong** button. Both open `components/RenderReportDialog.tsx` through `state/renderReport.ts` for the active document.

`lib/renderReport.ts` prepares the report locally:

1. `prepareSave()` commits pending editor input, then `getBytes()` reads the document exactly as it is in the editor. Unsaved documents can be reported too; no save to disk is needed.
2. `html2canvas` draws the active `EditorSlot` element (`data-report-tab`) at up to 2x. The element is only the document view, not the titlebar or other tabs, so other file names stay out of the screenshot. Live collaborator carets, selections, boxes, location dots and name tags are skipped as collaboration presence rather than document rendering.
3. The dialog shows the screenshot and lists exactly what will be sent: the document file (shown by name and size), the screenshot, technical metadata and the reporter's note. It says the document, screenshot, file name and note become public in a GitHub issue. It does not include the file's folder path.
4. Only the dialog's **Send report** button zips the pieces with `jszip` and calls `sendRenderReport`. The zip contains `document.<extension>`, `screenshot.png` and `report.json`. Compression is `STORE`: Office files and PNGs are already compressed, and the worker can validate and unpack entries without a zip dependency.

`report.json` has the schema version, report purpose, file name, kind, application version, platform, language, byte counts, screenshot dimensions and the reporter's note. It has no path, analytics installation ID, account identity or contact address.

Files over 35 MB are refused before upload. The zip itself is capped at 45 MB in Rust and in the worker.

## Upload, storage and GitHub issues

The service is `worker/writan-report`, a separate Cloudflare Worker from `writan-join` because that join service is documented never to carry document content. It validates the zip structure, required entries, PNG signature, byte counts and document hash. It writes the document, screenshot and original zip to the private `writan-render-reports` R2 bucket, but serves those report files through public per-report worker links because the consent dialog says the report becomes public.

The worker passes metadata and links to a SQLite Durable Object. That object is the atomic source for three things: a small per-IP rate limit, the separate render-report counter, and duplicate detection by document SHA-256. A new report creates a public GitHub issue titled `Render report 0042 · Word · Windows`, with `render-report`, `needs-triage`, one app label and one platform label. The body order is fixed: Writan version, OS, file size, reporter's note, screenshot, then the file. Reporting the same document bytes again adds the new report as a comment on the open issue instead of creating another issue. Maintainers move issues from `needs-triage` to `confirmed` or `wont-fix`, and the fix PR closes the issue.

The GitHub token stays in the worker as `GITHUB_TOKEN`; clients never see it. The worker creates the fixed labels when first used. Issue links to report files stop working when the daily retention job deletes files early enough that none is kept for 30 days; the public issue itself is not deleted. The maintainer can delete report files sooner with the bearer-token admin API in the worker README.

The desktop app's webview CSP stays closed, so `src-tauri/src/render_report.rs` posts the already-consented zip with the same `ureq` agent pattern as analytics. It accepts only plain HTTPS origins, plus localhost for development. Browser builds post directly; the worker answers Writan Pages origins and localhost with CORS for that. The default endpoint is the worker's workers.dev address; `VITE_RENDER_REPORT_URL` can point a build elsewhere.

Deploying the worker is not part of the application build: see `worker/writan-report/README.md`. Until it is deployed, uploads fail cleanly and the dialog offers **Try again** without losing the locally prepared report.

## Privacy review checklist

When changing this flow, check all four places together:

- `PRIVACY.md` says what users are promised.
- The dialog still says the document, screenshot, file name and note become public before the button exists.
- `report.json` and the zip do not gain paths, personal names beyond the document file name, contact details, analytics IDs or other documents. Screenshots still omit live collaborator presence.
- New metadata is necessary to reproduce rendering and is called out in the dialog and privacy page.

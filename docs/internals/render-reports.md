# Rendering reports

A rendering report is how someone sends Writan's developer a document that renders wrongly. It is deliberately separate from [usage analytics](analytics.md): analytics are anonymous and cannot carry content by construction; a report carries content only after the person inspects a preview and presses **Send report**. Reports are private. They land in Writan's Linear workspace, never in a public GitHub issue.

## Flow

`report-render` in `state/shortcuts.ts` is the command behind **File → This Document Looks Wrong…** (the native menu on macOS and Windows, the in-app File menu on Linux), the command palette and the tab menu. The web guest build has the same dialog behind its **Looks wrong** button. Both open `components/RenderReportDialog.tsx` through `state/renderReport.ts` for the active document.

`lib/renderReport.ts` prepares the report locally:

1. `prepareSave()` commits pending editor input, then `getBytes()` reads the document exactly as it is in the editor. Unsaved documents can be reported too; no save to disk is needed.
2. `html2canvas` draws the active `EditorSlot` element (`data-report-tab`) at up to 2x. The element is only the document view, not the titlebar or other tabs, so other file names stay out of the screenshot. Live collaborator carets, selections, boxes, location dots and name tags are skipped as collaboration presence rather than document rendering.
3. The dialog shows the screenshot and lists exactly what will be sent: the document file (shown by name and size), the screenshot, technical metadata and the reporter's note. It says the report goes privately to Writan's developer and that the document and screenshot are deleted after `REPORT_RETENTION_DAYS` (30) days. It does not include the file's folder path.
4. Only the dialog's **Send report** button zips the pieces with `jszip` and calls `sendRenderReport`. The zip contains `document.<extension>`, `screenshot.png` and `report.json`. Compression is `STORE`: Office files and PNGs are already compressed, and the worker can validate and unpack entries without a zip dependency.

`report.json` has the schema version, report purpose, file name, kind, application version, platform, language, byte counts, screenshot dimensions and the reporter's note. It has no path, analytics installation ID, account identity or contact address.

Files over 35 MB are refused before upload. The zip itself is capped at 45 MB in Rust and in the worker.

## Upload, storage and Linear

The service is `worker/writan-report`, a separate Cloudflare Worker from `writan-join` because that join service is documented never to carry document content. It validates the zip structure, required entries, PNG signature, byte counts and document hash, then writes the document and screenshot to the private `writan-render-reports` R2 bucket under a random 256-bit key. The worker serves those two files at `/files/<key>/screenshot.png` and `/files/<key>/document`, and nothing lists the keys, so only someone holding a link can fetch them.

A SQLite Durable Object then files the report in Linear with the worker's `LINEAR_API_KEY` secret, in the team named by `LINEAR_TEAM_KEY` (`WRI`). A new document becomes an issue titled `Rendering report 0042` (the app and OS are in the description) with the `Rendering report` label. Its description lists the Writan version, OS, file name and size, the reporter's note in a code fence, and links to the screenshot and the document with the date they are deleted. The screenshot is a link rather than an embedded image because Linear copies embedded images into its own storage, where they would outlive retention. The object maps each document's SHA-256 to its issue in the current team for 30 days. The same bytes sent again become a comment on that issue with the new send's details and its own screenshot, unless the issue is done, canceled, a duplicate, archived or deleted, in which case a new issue starts. Filings are serialized so two copies of a new document can't both become issues. The worker picks the issue's id before asking Linear and, while Linear shows no issue with it, retries with the same id, so a lost answer doesn't lead to a second issue. On failure it deletes the files only if no request carrying their links went to Linear. The upload's answer is the same for a new report and a duplicate. The object also holds the report counter and the rate limit of 5 posts a day per sender. A sender is an HMAC of the IP address and the date, keyed with a worker secret, so no address is ever stored.

The service must stay on Cloudflare's free tier. Workers and the Durable Object run on the free plan, which fails rather than bills. R2 bills past 10 GB-month, so the Durable Object books room for each report's files before they are written: at most 5 GB stored and 100 bookings a day across everyone, then 503. Failed uploads don't refund a booking, and stored bytes come back only once the files are deleted. A file link reaches R2 only for a live key the object knows, so guessed links cost no R2 operations. `worker/writan-report/README.md` has the numbers.

Retention is one constant, `RETENTION_DAYS` in `src/index.js`. Links stop working an hour before it, when the Durable Object stops answering for their key, and the hourly cron deletes the files then. A bucket lifecycle rule deletes anything left after 30 days. The Linear issue and its text stay. Besides the issue, the Durable Object keeps the document hash → issue map and the file bookings for up to 30 days, and the daily sender fingerprints for a day. Status, assignment and triage are Linear's own.

The desktop app's webview CSP stays closed, so `src-tauri/src/render_report.rs` posts the already-consented zip with the same `ureq` agent pattern as analytics. It accepts only plain HTTPS origins, plus localhost for development. Browser builds post directly; the worker answers Writan Pages origins and localhost with CORS for that. The default endpoint is the worker's workers.dev address; `VITE_RENDER_REPORT_URL` can point a build elsewhere.

Deploying the worker is not part of the application build: see `worker/writan-report/README.md`. If the service or Linear is unreachable, uploads fail cleanly and the dialog offers **Try again** without losing the locally prepared report.

## Privacy review checklist

When changing this flow, check all four places together:

- `PRIVACY.md` says what users are promised.
- The dialog still says where the report goes and how long its files are kept before the button exists, and `REPORT_RETENTION_DAYS` in `lib/renderReport.ts` matches the worker's `RETENTION_DAYS`.
- `report.json` and the zip do not gain paths, personal names beyond the document file name, contact details, analytics IDs or other documents. Screenshots still omit live collaborator presence.
- New metadata is necessary to reproduce rendering and is called out in the dialog and privacy page.

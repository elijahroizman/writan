# Rendering reports

Consented rendering reports are deliberately separate from [usage analytics](analytics.md): analytics are anonymous and cannot carry content, while a report carries a document only after the user inspects a preview and presses **Send report**. Reports are private and land in Writan's Linear workspace, never in a public GitHub issue.

Client preparation, dialog, and transport live in `src/lib/renderReport.ts`, `src/components/RenderReportDialog.tsx`, and `desktop/services/src/render_report.rs`. The screenshot is the webview's own picture of the document view, with the dialog and other people's presence hidden while it's taken ([screenshots](layout-check.md#screenshots-of-the-window)). In the browser build it's the editor's own drawing of the document.

## Upload, storage and Linear

`worker/writan-report` is a separate Cloudflare Worker from `writan-join` because `writan-join` is documented never to carry document content. See `worker/writan-report/src/index.js` for exact limits and implementation, and [worker/writan-report/README.md](../../worker/writan-report/README.md) for deployment.

- **R2 storage:** Validates the zip and stores the document and screenshot in the private `writan-render-reports` bucket under a random 256-bit key, served at `/files/<key>/document` and `/files/<key>/screenshot.png` with no listing.
- **Linear and Durable Object:** A SQLite Durable Object serializes filings into Linear (`LINEAR_TEAM_KEY`, label `Rendering report`), deduplicates identical document SHA-256 hashes into comments on open issues for `RETENTION_DAYS`, retries lost creates with a pre-chosen issue UUID, and rate-limits uploads to 5/UTC-day per sender using a daily HMAC of the IP (`IP_HASH_KEY`, swept the next day so no raw IP is stored). Screenshots are linked rather than embedded because Linear copies embedded images into its own storage past retention.
- **Retention:** Links stop working an hour before `RETENTION_DAYS`, an hourly cron deletes the R2 objects, and a 30-day bucket lifecycle rule cleans up anything left. The Linear issue text stays.
- **Free-tier caps:** Workers and the Durable Object run on the free plan (fail instead of bill). Before writing to R2, the Durable Object enforces a 5 GB stored cap and 100 bookings/day (503 past either, no refund on failed upload), and gates `/files/<key>` reads so guessed keys cost no R2 operations.

## Privacy review checklist

- Keep [PRIVACY.md](../../PRIVACY.md) and the dialog's disclosure aligned on where reports go and how long files are kept, and justify any new metadata as necessary to reproduce rendering.
- `report.json` and the zip must not gain file paths, personal names beyond the document file name, contact details, analytics IDs, or other documents; screenshots must omit `.peer-*` live collaborator presence.

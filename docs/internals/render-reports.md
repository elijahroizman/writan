# Rendering reports

A person can send a document that Writan draws wrong. Unlike [usage analytics](analytics.md), a report carries the document itself, so it goes only after they've seen a preview of what will be sent and pressed **Send report**. Reports land in Writan's private Linear workspace, never in a public GitHub issue.

The app's side is `src/lib/renderReport.ts`, `src/components/RenderReportDialog.tsx` and `src-tauri/src/render_report.rs`. The screenshot is [the window's own picture](layout-check.md#screenshots) of the document.

## Privacy rules

- **PRIVACY.md, the dialog and `RETENTION_DAYS` in the worker have to say the same** about where reports go and for how long.
- **`report.json` never gets** file paths, analytics IDs, contact details, or names beyond the document's file name. Anything new has to be needed to reproduce the drawing.
- **Other people's carets are hidden in the screenshot.** A new kind of presence marker has to be added to the list in `renderReport.ts`.
- **Nothing sends a report but the dialog's button.**

## The worker

`worker/writan-report` is apart from `writan-join`, because that one is documented never to carry a document. [Its README](../../worker/writan-report/README.md) says how to deploy it. Why it works the way it does:

- **Files are in a private R2 bucket behind random 256-bit links**, written only into the Linear issue. Nothing lists them.
- **The issue links the screenshot instead of embedding it.** Linear copies an embedded image into its own storage, where it would outlive our promise.
- **Links stop working an hour before 30 days**, because the deletion runs hourly. A lifecycle rule on the bucket deletes what that misses. The issue's text stays.
- **Filing is one at a time and picks the issue's id beforehand.** So a lost answer can't lead to two issues, and a document reported again becomes a comment on the open one.
- **The answer is the same for a document reported before**, so nobody can use a copy to find out whether someone else reported it.
- **Files are kept when it isn't certain that Linear refused**, since an issue may link them.
- **A sender is counted by an HMAC of their address and the day**, never the address itself. At most 5 reports a day.
- **Storage stops at 5 GB and 100 reports a day**, which keeps R2 in its free tier whatever anyone sends. A guessed link costs no R2 read, because the directory has to know it first.

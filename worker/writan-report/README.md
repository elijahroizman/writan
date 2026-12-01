# writan-report

Receives a rendering report only after someone uses **File → This Document Looks Wrong…**, inspects the preview and public disclosure, and chooses **Send report**. The body is one zip with the current document file, the screenshot shown in that dialog, and a small `report.json` metadata file. Anonymous usage analytics never use this service and never include documents.

The worker validates and unpacks the stored zip, serves the document and screenshot at per-report links, and files a public GitHub issue in `elijahroizman/writan` with those links. The dialog warns the reporter that these files and their note are public. A SQLite Durable Object keeps the separate render-report counter, deduplicates the same document hash into a comment on the open issue, and rate-limits posts by source IP (5 per day). IPs are not written into report metadata or issues.

Reports are titled `Render report 0042 · Word · Windows` with labels `render-report`, `needs-triage`, one app label and one platform label. The body order is fixed: Writan version, OS, file size, reporter's note, screenshot, then the file. New issues start at `needs-triage`; maintainers move them to `confirmed` or `wont-fix`, and the fix PR closes the issue.

## Deploying

Create a fine-grained GitHub token with Issues read/write access to `elijahroizman/writan` for a dedicated bot account or GitHub App, never the maintainer's personal token, then:

```sh
cd worker/writan-report
npx wrangler r2 bucket create writan-render-reports
npx wrangler secret put GITHUB_TOKEN
npx wrangler secret put ADMIN_TOKEN
npx wrangler deploy
```

The worker creates the fixed labels it needs. `ADMIN_TOKEN` protects the maintainer list/delete endpoints:

```sh
curl -H "Authorization: Bearer $TOKEN" https://writan-report.floral-bird-5f7a.workers.dev/reports
curl -X DELETE -H "Authorization: Bearer $TOKEN" https://writan-report.floral-bird-5f7a.workers.dev/reports/<id>
```

Anyone with a report link can download that report's document, screenshot or zip while it exists. A scheduled run deletes report files 30 days after upload; deleting sooner with the endpoint above breaks the links but does not delete the public GitHub issue.

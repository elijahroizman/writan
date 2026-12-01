# writan-report

Receives a rendering report only after someone uses **File → This Document Looks Wrong…**, inspects the preview and chooses **Send report**. The body is one zip with the current document file, the screenshot shown in that dialog, and a small `report.json` metadata file. Anonymous usage analytics never use this service and never include documents.

Reports are private. The worker validates the zip, stores the document and screenshot in the private R2 bucket under a random 256-bit key, and files the report in Writan's Linear workspace (team `WRI`, label `Rendering report`). The issue links the screenshot and the document at `/files/<key>/…`. They are links, not an embedded image, because Linear copies embedded images into its own storage. Those links are the only way to read the files, and they stop working when the hourly cron deletes the files after `RETENTION_DAYS` (30) in `src/index.js`. The issue itself stays in Linear.

A SQLite Durable Object keeps the report counter, maps each document's hash to its Linear issue so the same document sent again becomes a comment (or a new issue if the old one is done, canceled or deleted), and rate-limits posts by source IP (5 a day). IPs are swept after a day and never written into reports.

## Staying on the free tier

The account runs Workers on the free plan, where going over a limit fails requests instead of billing. R2 is the one part that bills past its free tier (10 GB-month of storage, 1M Class A and 10M Class B operations a month), so the worker caps itself well inside it:

- At most 5 GB of report files are stored at once, and at most 100 reports are accepted a day across everyone. Past either cap, new reports get a 503 until retention frees room. 100 a day is about 6,000 writes a month.
- File links read one fixed key each, and only after the Durable Object confirms the key exists, so made-up links cost no R2 operations. The hourly cleanup lists the bucket once (about 720 list calls a month).
- The account has a Cloudflare budget alert for any charge above $0.01.

Both caps are constants at the top of `src/index.js`.

## Deploying

The worker runs on the maintainer's Cloudflare account next to `writan-join`, at https://writan-report.floral-bird-5f7a.workers.dev. It needs a Linear personal API key that can create issues, comments and labels in the `WRI` team.

```sh
cd worker/writan-report
npx wrangler r2 bucket create writan-render-reports
npx wrangler secret put LINEAR_API_KEY
npx wrangler deploy
```

The worker creates the `Rendering report` label the first time it files a report. To send reports to another team, change `LINEAR_TEAM_KEY` in `wrangler.toml` and deploy.

## Testing

`node --test worker/writan-report/test/index.test.js` runs without installing anything. It fakes R2, the Durable Object's SQLite and Linear's GraphQL API.

# writan-report

Receives a rendering report only after someone uses **File → This Document Looks Wrong…**, inspects the preview and chooses **Send report**. The body is one zip with the current document file, the screenshot shown in that dialog, and a small `report.json` metadata file. Anonymous usage analytics never use this service and never include documents.

Reports are private. The worker validates the zip, stores the document and screenshot in the private R2 bucket under a random 256-bit key, and files the report in Writan's Linear workspace (team `WRI`, label `Rendering report`). The issue links the screenshot and the document at `/files/<key>/…`. They are links, not an embedded image, because Linear copies embedded images into its own storage. Those links are the only way to read the files, and anyone holding one can download both files without a Linear login until they are deleted. They stop working after `RETENTION_DAYS` (30) in `src/index.js`, an hour early in fact: from then the Durable Object no longer answers for their key, whether or not the files are gone yet. The hourly cron deletes the files, and the bucket's lifecycle rule (a deployment step below) deletes anything left after 30 days. The issue itself stays in Linear.

A SQLite Durable Object keeps the report counter, maps each document's hash to its Linear issue for 30 days so the same document sent again becomes a comment (or a new issue if the old one is done, canceled or deleted), and rate-limits posts to 5 per sender per UTC day. The sender is stored only as an HMAC of the IP address and the date, keyed with the `IP_HASH_KEY` secret, and those rows are swept the next day. Neither the Durable Object nor a restored copy of its storage holds an address. The worker refuses uploads until `IP_HASH_KEY` is set. The upload's answer is the same for a new report and a duplicate.

The worker chooses each Linear issue's id before creating it and records it as unconfirmed. While Linear shows no issue with that id, the next copy of the document (within the map's 30 days) asks again with the same id, so a lost answer doesn't make two issues. On a failure before any request carrying a report's links went to Linear, its files are deleted; after one, they stay until retention, since Linear may hold the links whatever it answered.

## Staying on the free tier

The account runs Workers on the free plan, where going over a limit fails requests instead of billing. R2 is the one part that bills past its free tier (10 GB-month of storage, 1M Class A and 10M Class B operations a month), so the worker caps itself well inside it:

- At most 5 GB of report files are stored at once, and at most 100 reports are booked in any 24 hours across everyone. Past either cap, new reports get a 503. A booking counts against the day even if the upload then fails, so there are at most 200 writes a day, about 6,000 a month. Stored bytes are given back only once the files are deleted.
- File links read one fixed key each, and only after the Durable Object confirms the key exists and hasn't expired, so made-up links cost no R2 operations. Cleanup deletes known keys and never lists the bucket.
- A lifecycle rule on the bucket deletes anything under `reports/` after 30 days, in case the cron fails.
- The account has a Cloudflare budget alert for any charge above $0.01.

Both caps are constants at the top of `src/index.js`.

## Deploying

The worker runs on the maintainer's Cloudflare account next to `writan-join`, at https://writan-report.floral-bird-5f7a.workers.dev. It needs a Linear personal API key that can create issues, comments and labels in the `WRI` team.

```sh
cd worker/writan-report
npx wrangler r2 bucket create writan-render-reports
npx wrangler r2 bucket lifecycle add writan-render-reports expire-reports reports/ --expire-days 30
npx wrangler secret put LINEAR_API_KEY
openssl rand -hex 32 | npx wrangler secret put IP_HASH_KEY   # nobody needs to keep this
npx wrangler deploy
```

The worker creates the `Rendering report` label the first time it files a report. To send reports to another team, change `LINEAR_TEAM_KEY` in `wrangler.toml` and deploy.

## Testing

`node --test worker/writan-report/test/index.test.js` runs without installing anything. It fakes R2, the Durable Object's SQLite and Linear's GraphQL API.

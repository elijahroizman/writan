# writan-report

Cloudflare Worker receiving consented rendering reports. For architecture, R2 storage, Durable Object deduplication/rate limiting, Linear filing, retention, and free-tier caps, see [docs/internals/render-reports.md](../../docs/internals/render-reports.md) and `src/index.js`.

## Deploying

The worker runs on the maintainer's Cloudflare account next to `writan-join`, at https://writan-report.floral-bird-5f7a.workers.dev, with a Cloudflare budget alert for any charge above $0.01. It needs a Linear personal API key that can create issues, comments and labels in the `WRI` team.

```sh
cd worker/writan-report
npx wrangler r2 bucket create writan-render-reports
npx wrangler r2 bucket lifecycle add writan-render-reports expire-reports reports/ --expire-days 30
npx wrangler secret put LINEAR_API_KEY
openssl rand -hex 32 | npx wrangler secret put IP_HASH_KEY   # nobody needs to keep this
npx wrangler deploy
```

The worker creates the `Rendering report` label the first time it files a report. To send reports to another team, change `LINEAR_TEAM_KEY` in `wrangler.toml` and deploy.

# writan-report

Receives the rendering reports people choose to send, and files them in Linear. Why it works the way it does, and its privacy rules, are in [rendering reports](../../docs/internals/render-reports.md).

## Deploying

It runs on the maintainer's Cloudflare account at https://writan-report.floral-bird-5f7a.workers.dev, with a budget alert for any charge above $0.01. It needs a Linear personal API key that can create issues, comments and labels in the `WRI` team.

```sh
cd worker/writan-report
npx wrangler r2 bucket create writan-render-reports
npx wrangler r2 bucket lifecycle add writan-render-reports expire-reports reports/ --expire-days 30
npx wrangler secret put LINEAR_API_KEY
openssl rand -hex 32 | npx wrangler secret put IP_HASH_KEY   # nobody needs to keep this
npx wrangler deploy
```

It makes the `Rendering report` label with the first report. To file in another team, change `LINEAR_TEAM_KEY` in `wrangler.toml` and deploy.

## Test

From the repository's root:

```sh
node --test worker/writan-report/test/index.test.js
```

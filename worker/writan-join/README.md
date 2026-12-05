# writan-join

Cloudflare Worker + SQLite Durable Object mapping ephemeral 6-digit join codes to a host's `iroh` `EndpointAddr` (`src/index.js`, `wrangler.toml`). No document content, edit operations, or encryption keys pass through it.

## Self-hosting / Redeploying

Requires a free Cloudflare account (Workers Free supports SQLite Durable Objects):

```bash
cd worker/writan-join
npx wrangler deploy
```

Set `WRITAN_JOIN_URL` (desktop runtime or build) and `VITE_WRITAN_JOIN_URL` (web build) to point Writan at another directory.

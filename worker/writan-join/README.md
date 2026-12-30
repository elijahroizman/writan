# writan-join

The code directory for sharing a document and for pairing computers. It keeps a computer's iroh address, what it shares and a key to ask to join with, under a six-digit code, for ten minutes at a time. It's one Cloudflare Worker with one SQLite Durable Object. The limits are at the top of `src/index.js`.

Documents, changes and the secrets that let someone in never pass through it, and that has to stay so. What it could do if someone took it over is under [over the internet](../../docs/internals/collaboration-connections.md#over-the-internet), and what shows it when computers are paired under [two words](../../docs/internals/remote-files.md#two-words).

## Run your own

You need a free Cloudflare account.

```sh
cd worker/writan-join
npx wrangler deploy
```

Then point Writan at it: `WRITAN_JOIN_URL` for the app, when it's built or when it runs, and `VITE_WRITAN_JOIN_URL` for the web build. Only computers that use the same directory find each other's codes.

## Test

From the repository's root:

```sh
node --test worker/writan-join/test/index.test.js
```

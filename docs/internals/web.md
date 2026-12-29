# The web build

Someone you share a document with can edit it in their browser. **Copy link** in the Share panel gives a link such as `https://v1-0-1-n202611300930.writan.pages.dev/#482913`. The code after `#` never reaches the web server.

It's the app's own frontend built with `npm run build:web`, with `src/web/WebApp.tsx` in place of `App` (the `virtual:app-shell` alias in `vite.config.ts`). It leaves out tabs, Home, Settings, new files, LaTeX and AI agents. One link is one document, and each browser tab joins its own.

## One build per version

A guest's engine has to be the sharer's ([one engine for everyone](collaboration.md#one-engine-for-everyone)). So each release's build stays at its own address on Cloudflare Pages, and the app's link names its own version. Two things follow:

- **`webAlias` in `src/collab/webLink.ts` and `alias` in `scripts/deploy-web.mjs` have to agree.** Pages cuts an address to 28 characters, hence the short form for nightlies.
- **A release isn't published when its web build fails**, since the app's links would lead nowhere. `.github/workflows/web.yml` lists the secrets it needs.

`https://writan.pages.dev` is the latest stable build. A code typed there can be from any version, so the page compares engines first and offers the sharer's version's build. Each build has an `engine.json` for that. Pages answers a missing file with the page itself and a 200, so only an `engine.json` with the right id counts. A copy someone built themselves names a version that may have no build, or one with another engine.

## Joining

The page looks the code up and dials the host like the app does, with the guest's half of the code in WebAssembly (`crates/collab-wasm`, `src/collab/webJoin.ts`). The host needs nothing extra: it asks about a browser guest with [two words](collaboration-connections.md#two-words) like about anyone else. [Reconnecting](collaboration-connections.md#when-the-connection-drops) is the same too.

A browser has no UDP, so it always goes through n0's relays. Codes for the local network don't work in it.

The name and the answer about usage data are cookies for the parent domain (`src/web/cookies.ts`), because every version has its own subdomain, and local storage is per subdomain. Without that, people would be asked again for each version.

## Building and testing

`crates/collab-wasm` has C code in its crypto library, so it needs a C compiler that targets WebAssembly. `scripts/engine.mjs` says which. The rest of the app builds without it.

`tests/stress/ui/web-p2p.mjs` tests joining over the internet and says at the top how to run it. CI doesn't run it, because it needs the internet and a second build.

## Known gaps

- Pages keeps every nightly's build. Nothing removes old ones.
- Nobody has recorded trying it in Safari or Firefox themselves.

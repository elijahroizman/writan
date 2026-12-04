# The web build

Someone you share a document with can edit it in their browser, with nothing to install. The Share panel's **Copy link** gives a link such as `https://v1-0-1-n202611300930.writan.pages.dev/#482913`. Opening it asks for a name and about usage data, then joins the document the way the app's Join does. This page is about how that works.

## What it is

The same frontend as the app, built with `npm run build:web`. Its shell is `src/web/WebApp.tsx` in place of `App` (the `virtual:app-shell` alias in `vite.config.ts`). It has the editors (`components/EditorSlot.tsx`), the engine in WebAssembly, the share button, the document's chat and the people in it. It doesn't have tabs, Home, Settings, new files, plugins, version history or AI agents. One link is one document, and each browser tab joins its own. The bar at the top has **Download a copy** and **Download Writan**, which opens the GitHub releases page.

The onboarding keeps the name and the usage-data answer in cookies shared by every version's build (`src/web/cookies.ts`), so nobody is asked twice. Its analytics are in [analytics](analytics.md#the-web-build).

## Joining

The link's hash is the code the person sharing sees. The page joins with it through the same stack as the app ([editing together](collaboration.md#over-the-internet)), except that a browser has no UDP, so it always dials the host through n0's relays, with the guest's half of `p2p.rs` compiled to WebAssembly (`crates/collab-wasm`, loaded from `src/collab/webJoin.ts`).

The host's app does nothing new: a browser guest asks to be let in and shows in the share panel like anyone else. A browser has no agents, so the seat the host gives it goes unused.

## One build per version

Each copy applies the others' changes with its own engine, so a guest's engine has to be the sharer's. Each release's web build stays at its own address on Cloudflare Pages, in the project `writan`, a branch per version (`webAlias` in `src/collab/webLink.ts`). The app's link names its own version, so it opens the build that matches. `https://writan.pages.dev` is the latest stable release's build. Opened without a code, it says to open the link you were sent.

`.github/workflows/web.yml` builds and publishes it; its header lists the secrets it needs. A link from a copy you built yourself names a version that may not have a build.

## Building and testing

`npm run build:web` also builds `crates/collab-wasm`, which needs a C compiler that targets WebAssembly (`scripts/engine.mjs` says which). The rest of the app builds without it. `tests/stress/ui/web-guest.mjs` and `web-p2p.mjs` test the web build; they need the relay running, so CI doesn't run them, and each says at the top how to run it.

## Known gaps

- When the connection drops, the page says so and offers a copy. It doesn't reconnect.
- Pages keeps every nightly's build. Nothing removes old ones yet.
- Safari and Firefox haven't been tried. Chromium has.

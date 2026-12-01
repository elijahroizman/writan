# The web build

Someone you share a document with can edit it in their browser, with nothing to install. The Share panel's **Copy link** gives a link such as `https://v1-0-1-n202611300930.writan.pages.dev/#482913`. Opening it asks for a name and about usage data, then joins the document the way the app's Join does. Opened without a code, the page takes the six digits too. This page is about how that works.

## What it is

The same frontend as the app, built with `VITE_WEB=1` (`npm run build:web`, into `dist-web/`). `isWeb` in `src/lib/platform.ts` says which build is running. `main.tsx` renders `src/web/WebApp.tsx` in place of `App`. It has the editors (`components/EditorSlot.tsx`), the engine in WebAssembly, the share button, the document's chat and the people in it. It doesn't have tabs, Home, Settings, new files, plugins, version history or AI agents. One link is one document, and each browser tab joins its own. The bar at the top has **Download a copy** and **Download Writan**, which opens the GitHub releases page.

The onboarding asks for a name and whether to send anonymous usage data, and keeps both in cookies (`src/web/cookies.ts`): `writan_name`, `writan_analytics` and the analytics id `writan_aid`. On `writan.pages.dev` and its subdomains the cookies are set for `writan.pages.dev`, so every version's build shares them and nobody is asked twice. The web build's analytics are its own: every event carries `$lib: "writan-web"` and `surface: "web"`, and the page posts to PostHog itself ([analytics](analytics.md#the-web-build)).

## Joining

The link's hash is the code the person sharing sees. The page joins with it through the same stack as the app ([editing together](collaboration.md#over-the-internet)):

1. `findInvite` asks the code directory (`GET /rooms/<code>` on `worker/writan-join`, which answers Writan's web origins with CORS) for the host's iroh address, the session and the code's key.
2. `connectP2p` hands those to `crates/collab-wasm`: the guest's half of `src-tauri/src/collab/p2p.rs`, compiled to WebAssembly. It runs an iroh endpoint in the page, dials the host through n0's relays (a browser has no UDP, so it never connects directly), sends the key and the name, and waits for **Let in**. From then on it carries the relay's messages in the same frames as the app.
3. `session.ts` follows the document as it does for any guest.

The host's app does nothing new for the first join: a browser guest asks to be let in and shows in the share panel like anyone else. A browser has no agents, so the seat the host gives it is instead its way back in: after a connection drop the page connects again with the same client id and `resume` in its `Join`, which needs no new approval. The relay treats the same client id as a replacement and answers with the snapshot and whole log. `session.ts` applies only what this copy hasn't seen, sends again the changes the relay never took, then sends what was typed while offline.

`webJoin.ts` holds the page's side. Other builds alias `virtual:collab-wasm` to a stub (`vite.config.ts`), so only the web build needs the wasm.

## One build per version

Each copy applies the others' changes with its own engine, so a guest's engine has to be the sharer's. Each release's web build stays at its own address on Cloudflare Pages, in the project `writan`: a branch per version, whose address is `v` and the version with `-nightly.` shortened to `-n` and every other mark a hyphen (`webAlias` in `src/collab/webLink.ts`). Pages cuts a branch's address to 28 characters, hence the short form. The app's link names its own version, so it opens the build that matches. `https://writan.pages.dev` is the latest stable release's build. Opened without a code, it offers to type one.

`.github/workflows/web.yml` builds and publishes (`scripts/deploy-web.mjs`). The Nightly workflow runs it for each nightly and the Release workflow for each stable release, which also publishes to `writan.pages.dev`. It needs the repository secrets `CLOUDFLARE_API_TOKEN` (Account › Cloudflare Pages › Edit) and `CLOUDFLARE_ACCOUNT_ID`. Without them it fails, and the release waits, since the nightly's and stable release's publishing jobs need it. A link from a copy you built yourself names a version that may not have a build.

## Building it

`node scripts/engine.mjs --web` builds `crates/collab-wasm`, its own Cargo workspace, into `src/collab/wasm/`. iroh's crypto library has C code, so this needs a C compiler that targets WebAssembly: clang on Linux, which CI and the release runners have. Apple's clang can't; on a Mac, use Homebrew's llvm (`CC_wasm32_unknown_unknown=$(brew --prefix llvm)/bin/clang`). `npm run build:web` runs it, then the type check and the Vite build. The rest of the app builds without it.

## Testing

- `tests/stress/ui/web-guest.mjs` joins the app's browser build from the web build through the standalone relay, with a `#ws://…` invite in place of a code. It covers the landing page's code field, the onboarding, the cookies, editing all three kinds both ways, a drop and reconnect with edits meanwhile, the page when sharing stops, and analytics.
- `tests/stress/ui/web-p2p.mjs` joins with a real code, over the internet: the standalone relay with `--p2p` shares each session in the code directory as the app does and lets everyone in after a second, and the web page dials it through n0's relays. It also drops and reconnects that connection with edits meanwhile. It needs the internet.

Both say at the top how to run them. CI runs `npm run build:web` on pull requests that touch the frontend; neither test runs there, since both need the relay running.

## Known gaps

- Pages keeps every nightly's build. Nothing removes old ones yet.
- Safari and Firefox haven't been tried. Chromium has.

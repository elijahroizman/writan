# Usage analytics

Anonymous events go to PostHog. What may be sent is in `src/lib/analytics/events.ts`, when it's sent in `src/state/analytics.ts`, and the app posts it from Rust (`src-tauri/src/analytics.rs`), so the page's content security policy stays closed to outside hosts. What we promise people is in [PRIVACY.md](../../PRIVACY.md).

## Rules and adding an event

- **Never send** file names or paths, document text or titles, web addresses, search terms, prompts to agents, people's names, error messages or stacks, or a location.
- **Add the event to `Events`** with numbers, booleans or a short list of strings. Never widen a property to `string`: that type is what stops a call from sending something private.
- **Call `track()` in the shared store action**, not in a button's `onClick`, so that menus, shortcuts and the command palette count too.
- **Count noisy or automatic actions once** per document or session.
- **Update PRIVACY.md** whenever `Events` or `Feature` changes.
- **[Rendering reports](render-reports.md) are something else.** They carry a document, with consent. Never loosen `Events` for them.

Nothing is sent by a build without a PostHog key, a dev build or Writan Dev. In Europe the setting starts off, and events wait in memory until the person turns it on.

## The web build

It posts to PostHog itself, and its choice and ID are cookies shared by every version's address (`src/web/cookies.ts`). Its events say `surface: "web"`, so web use is counted apart from the app's.

## PostHog project settings

Before the first release with a key, the maintainer sets these in the PostHog project:

- **Discard client IP data:** on. Without it PostHog stores the address behind every request.
- **GeoIP transformation:** off. Every event already asks for that. This covers one that ever doesn't.
- **Person profiles:** "Identified only" or "Never".
- **Session replay, autocapture, heatmaps and surveys:** off. Writan doesn't use PostHog's own library, so they'd collect nothing anyway.

Then add the Actions variable `POSTHOG_KEY`, the project API key, which starts with `phc_` and is meant to be public. `POSTHOG_HOST` is only for a project that isn't on PostHog's US cloud. For the EU it's `https://eu.i.posthog.com`.

# Usage analytics

Anonymous PostHog events live in `src/lib/analytics/`, `src/state/analytics.ts`, and `desktop/services/src/analytics.rs`. User-facing privacy commitments are in [PRIVACY.md](../../PRIVACY.md).

## The web build

See `src/web/cookies.ts`, `src/state/analytics.ts`, and `src/lib/analytics/events.ts` (`web_*` events, `$lib: "writan-web"`, `surface: "web"`).

## Rendering reports are not analytics

Consented [rendering reports](render-reports.md) are a separate path; never loosen analytics or `Events` to carry document content.

## Rules and adding an event

- Never send file names or paths, document text or titles, URLs, search terms, chat or agent prompts, person names, error messages or stacks, or location data. Add events to `Events` in `src/lib/analytics/events.ts` using numbers, booleans, or narrow string unions — never widen a property to bare `string`.
- Call `track()` at the shared store action rather than individual button `onClick` handlers so menus, command palette, and shortcuts all count.
- Count noisy or automatic actions once per document or session.
- Update [PRIVACY.md](../../PRIVACY.md) in plain words whenever `Events` or `Feature` changes.

## PostHog project settings

Before the first release with a key, the maintainer turns these on in the PostHog project:

- Project settings › "Discard client IP data". Without it PostHog stores the IP address of every request.
- Data pipeline › Transformations: turn off GeoIP. Every event sends `$geoip_disable: true` already; this covers an event that ever goes without it.
- Person profiles: "Identified only" or "Never". Every event sends `$process_person_profile: false`, so no person profiles get made either way.
- Turn off session replay, autocapture, heatmaps and surveys. Writan doesn't use PostHog's JavaScript library, so none of them could collect anything anyway.

Then add the Actions variables `POSTHOG_KEY` (the project API key, which starts with `phc_` and is meant to be public) and `POSTHOG_HOST` if the project isn't on PostHog's US cloud. The EU cloud is `https://eu.i.posthog.com`.

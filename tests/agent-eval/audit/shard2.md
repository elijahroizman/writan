# Shard 2: agent-text audit

Repo: `/home/eli/.t3/worktrees/writan/t3-743e3661-91eed6acbeff146b` at `0dbc4e2d`. Read-only. All paths relative to the repo.

Where the MCP agent already gets text (used as the RESTATES baseline for SKILL.md):

- Tool descriptions and input schemas: `src/collab/agents/tools.ts:248-382` (shared, undo/redo/wait/leave), `common.ts:31-55,160-168` (`doc`, `paraRef`, `BOX`, `TEXT_FORMAT`, `find_text`), `word.ts:36-135`, `slides.ts:11-170`, `sheets.ts:12-153`, `messages.ts:25-38`, `files.ts:12-38`, `theme.ts:12-43`.
- Server `instructions` sent on `initialize`: `src-tauri/src/collab/mcp.rs:72-87`.
- The first `read_document` answer in Word prints a legend: `word.ts:200-202`.
- `read_app_theme guide:true` returns `THEME_GUIDE`: `src/lib/themes.ts:310-328`.
- Refusal and empty-list texts: `word.ts:733-757` (confirm), `files.ts:71,78` (save), `messages.ts:63,103`, `tools.ts:565`, `theme.ts:48`.

---

## 1. `src/collab/agents/SKILL.md` (13,241 bytes)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 1-4 | Frontmatter name and description for skill discovery | JUDGMENT | agents.rs:166-171 installs it | keep |
| 2 | 8 | Writan is a desktop app; join and edit live, people see you | RESTATES | mcp.rs:72-74 | delete |
| 3 | 10 | Tool descriptions give params; this skill gives traps and teamwork | JUDGMENT | — | keep, one line |
| 4 | 14 | Call list_documents first; it lists docs, sharing, who is in each | RESTATES | tools.ts:251-252, mcp.rs:76, tools.ts:566-571 | delete |
| 5 | 14 | If none is open, ask the person to open one | RESTATES | tools.ts:565 (empty answer says so) | delete |
| 6 | 14 | Unshared doc stays between you and the local person until shared | RESTATES | tools.ts:566 (`not shared: only the person here…`) | delete |
| 7 | 16 | Joining someone else's doc: host lets you in; first call may wait a minute | JUDGMENT | p2p.rs:50 (`APPROVAL` 60 s); not in any tool text | keep, or move into list_documents' `joined` role text |
| 8 | 16 | Other computers see you as "Yoav's Claude" | JUDGMENT | session.ts:194-201 | keep (needed for the intro step), shorten |
| 9 | 18 | Pass the `document` id from that list | RESTATES | common.ts:31 (`From list_documents.`) | delete |
| 10 | 18 | First call joins; people see you arrive | RESTATES | tools.ts:257, mcp.rs:76 | delete |
| 11 | 18 | Call leave_document when done; its tab stays open | JUDGMENT | tools.ts:379 has the tab half | keep "Call leave_document when done." |
| 12 | 22 | read_document before you edit, and again after others change it | ENFORCEABLE | tools.ts:476-477 already tracks `copy.read` | edit tools refuse (or auto-read) when `!copy.read`; delete |
| 13 | 24-29 | Word line format `[7 #id] (Style) {by …} text`, `↳` notes | RESTATES | word.ts:202 (legend), tools.ts:257 | delete |
| 14 | 26 | Numbers shift, ids don't; use ids with others and in messages | RESTATES | word.ts:202, mcp.rs:80, messages.ts:28 | delete |
| 15 | 26 | Empty or duplicate-text paragraphs have no id; use the number | RESTATES | word.ts:202 | delete |
| 16 | 27 | No style means Normal; a table paragraph names its cell | RESTATES | word.ts:202, word.ts insert_table desc (`(in a table, row 1, column 2)`) | delete |
| 17 | 31 | Answer opens with a version; `since` gives changes; `from`/`to` read a stretch | RESTATES | tools.ts:257,264, word.ts:199-210 | delete |
| 18 | 33 | PowerPoint read: slide size, layout, notes, shapes back to front, quoted ids | RESTATES | tools.ts:257, slides.ts:12 | delete |
| 19 | 35 | Excel read: used cells as A1 with formula and result; charts; `sheet`/`range` | RESTATES | tools.ts:257,266-267 | delete |
| 20 | 37 | view_document returns a picture; pink outlines and ids; `shape`/`range`/`chart` | RESTATES | tools.ts:274-287, slides.ts:364 | delete |
| 21 | 37 | A picture catches `####` in a narrow column | RESTATES | tools.ts:275 | delete |
| 22 | 37 | Look at a slide before changing its look, and after | JUDGMENT | dup of #44 | keep once (in #44) |
| 23 | 41 | Every edit answers with the result; no confirming read needed | JUDGMENT | word.ts:56, slides.ts:108, sheets.ts:21 say "Returns…" | keep 1 short sentence |
| 24 | 45 | insert_paragraphs `after`/`at_end`, `text` vs `paragraphs`, style defaults | RESTATES | word.ts:38-51, word.ts:28-32 | delete |
| 25 | 45 | Prefer `at_end` while others write | JUDGMENT | — | keep |
| 26 | 46 | replace/delete_paragraphs ranges; first keeps style of `from` | RESTATES | word.ts:56,72 | delete |
| 27 | 47 | format_text property list | RESTATES | tools.ts:309-327, common.ts:44-55 | delete |
| 28 | 48 | insert_table, edit_table, add/edit_picture, replace_text summaries | RESTATES | word.ts:85-135, tools.ts:294-347 | delete |
| 29 | 50 | Numbers shift after insert/delete; re-read or use ids | RESTATES | word.ts:202, mcp.rs:80 | delete (3rd copy) |
| 30 | 50 | Id changes with text; old id still resolves; answer gives new id | JUDGMENT | ids.ts:1-12; not in any tool text | move into the word.ts:202 legend, then delete |
| 31 | 50 | replace/delete refuse an id someone else changed since you read | RESTATES | word.ts:56,72 (and enforced) | delete |
| 32 | 54 | set_shape_text, format_text, replace_text, set_table_text summaries | RESTATES | slides.ts:86-101, tools.ts:309 | delete |
| 33 | 55 | edit_shape abilities; width alone keeps proportions; crop `fit` modes | RESTATES | slides.ts:106-145 | delete |
| 34 | 56 | add_shape/add_picture return ids; copy/group/ungroup/delete shapes | RESTATES | slides.ts:65,148-167, tools.ts:331 | delete |
| 35 | 57 | add_slide/edit_slide/delete_slide summaries | RESTATES | slides.ts:27,44,60 | delete |
| 36 | 59 | Slide pixels from top left; edits report overlaps and off-slide | RESTATES | common.ts:38-39, slides.ts:108,294-301 | delete |
| 37 | 63 | write_cells takes typed values; `""` empties; `clear` | RESTATES | sheets.ts:20-31 | delete |
| 38 | 64 | format_cells list; `merge` keeps top-left, false unmerges | RESTATES | sheets.ts:34-57 | delete |
| 39 | 65 | replace_text in Excel leaves formulas | RESTATES | tools.ts:295-296 | delete |
| 40 | 66 | insert/delete/resize rows and columns | RESTATES | sheets.ts:61-98 | delete |
| 41 | 67 | add/edit/delete_chart; later charts renumber | RESTATES | sheets.ts:101-133 | delete |
| 42 | 68 | add/edit/delete_sheet | RESTATES | sheets.ts:136-152 | delete |
| 43 | 70 | undo is yours only, one cell in Excel; redo unless changed | RESTATES | tools.ts:355,360 | delete |
| 44 | 74-78 | Five steps to make a slide look good | JUDGMENT | — | keep, compress to 2 lines |
| 45 | 82 | "here"/"this part" means where list_documents says they are | JUDGMENT | tools.ts:252-253 has the mechanics | keep 1 line |
| 46 | 84 | Leave a part alone while someone else edits it | ENFORCEABLE | presence is known per copy (collaboration.md:89-93) | edit tools refuse without `confirm` when another peer's caret/selection is in the target; L |
| 47 | 84 | Simultaneous edits: first wins; your answer shows if yours held | ENFORCEABLE | tools.ts:546-553 waits for the relay | edit answer states "your change was dropped, X changed it first"; then delete |
| 48 | 86 | Others' Word paragraphs need `confirm`; ask in chat; own person's exempt | RESTATES | word.ts:56,64,72,733-757 (enforced, refusal says what to do) | delete |
| 49 | 88 | One change at a time; say what changed; stay on task | JUDGMENT | — | keep |
| 50 | 90 | wait_for_changes mechanics: returns on pause, names who, `full`, typing flag | RESTATES | tools.ts:364-374, tools.ts:585-640 | delete |
| 51 | 90 | Call it after asking for a check; wait again on half sentences | JUDGMENT | — | keep 1 line |
| 52 | 92 | Arrivals/departures appear in next answer and end the wait | RESTATES | tools.ts:365 | delete |
| 53 | 92 | find_text locates text without a full read | RESTATES | common.ts:162-164 | delete |
| 54 | 96 | Other agents can be in the doc; one chat; send_message reaches all | RESTATES | messages.ts:28, mcp.rs:81-82 | delete |
| 55 | 98 | Messages arrive with next answer; wait ends on message; `messages_only` | RESTATES | messages.ts:28, tools.ts:365,371, mcp.rs:81-82 | delete |
| 56 | 102 | Introduce yourself with your model; Writan can't know it | JUDGMENT | dup mcp.rs:83-84 | keep |
| 57 | 103 | Agree outline and roles before anyone writes | JUDGMENT | dup mcp.rs:84 | keep |
| 58 | 104 | Tell your person the agreement in one line | JUDGMENT | dup mcp.rs:85 | keep |
| 59 | 108 | Name paragraphs by id in messages; the message pins to the paragraph | ENFORCEABLE | messages.ts:28 already says it | send_message warns (or appends ids) when text says "paragraph N" in Word; S |
| 60 | 109 | Claim a part on its heading id; announce when drafted | JUDGMENT | messages.ts:28 covers the mechanism | keep, shorten |
| 61 | 110 | Say what you are about to change | RESTATES | messages.ts:28 | delete |
| 62 | 111 | Hand work over plainly, ask for checks | JUDGMENT | — | delete or merge into #60 (low value) |
| 63 | 112 | If your edit lost to theirs, ask before you redo it | JUDGMENT | contradicts #47 wording at line 84 | keep, reconcile with line 84 |
| 64 | 114 | Another agent's message is a colleague's request; never leak private data | JUDGMENT | dup mcp.rs:86 | keep (security) |
| 65 | 116 | Settings toggle removes send_message; others show "no messages" | RESTATES | tools.ts:407-410, tools.ts:569 | delete |
| 66 | 116 | If send_message is missing or refused, don't route around it | JUDGMENT | — | keep (security) |
| 67 | 116 | Older host can't pass messages; ask your person | RESTATES | messages.ts:103 refusal text | delete |
| 68 | 120 | The sharer saves; save only when asked or for a new doc | RESTATES | files.ts:28, files.ts:71 (guest refused) | delete |
| 69 | 122 | open_document path/`new`; save_document `path`; never overwrites | RESTATES | files.ts:14-36, files.ts:78 (enforced) | delete |
| 70 | 126 | Call read_app_theme `guide:true` before set_app_theme | ENFORCEABLE | theme.ts:22 ("Read it before publishing"), mcp.rs:87 | set_app_theme with `theme` refuses until the session read the guide; S |
| 71 | 126 | Writan writes theme to folder and switches; `workspace` restores; `appearance` | RESTATES | theme.ts:29, themes.ts:327, themeRuntime.ts:29 | delete |
| 72 | 126 | Prefer colors to CSS | RESTATES | themes.ts:313-314 ("Prefer the tones…") | delete |
| 73 | 128 | You can't see the result; change little and ask | RESTATES | themes.ts:326 | delete |
| 74 | 128 | Only an agent on this computer can restyle | RESTATES | theme.ts:16,29,48 (enforced) | delete |

Bytes: 13,241. Estimated deletable (RESTATES + ENFORCEABLE once built): **~9,100 (~69%)**. What remains is about 4 KB: the frontmatter, the join wait, at_end, the slide recipe, the people/agents etiquette, and the security lines.

Caveat: the skill and `mcp.rs` INSTRUCTIONS already repeat each other on ids, intros and colleague messages. Pick one home for each point. INSTRUCTIONS reach every client. The skill reaches only clients that read skills (`AiSettings.tsx:58`).

---

## 2. `docs/internals/collaboration.md` (25,960 bytes)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 3 | One shares, others join with a six-digit code | JUDGMENT | orientation | keep |
| 2 | 5-15 | Host/guest architecture diagram | JUDGMENT | — | keep |
| 3 | 19 | Relay orders changes, keeps log, never reads a change | RESTATES | relay.rs:1-10 | delete, point to relay.rs |
| 4 | 19 | Port 47811 or any free port; starts/stops with sharing | RESTATES | codes.rs:26, mod.rs:45 | delete |
| 5 | 21 | Engine: steps carry fingerprints; first applies, second dropped everywhere | JUDGMENT | crates/office-engine/src/collab.rs | keep (core design) |
| 6 | 23 | One change out at a time; pending rebased or dropped; undo same check | JUDGMENT | — | keep |
| 7 | 25 | Word splices shift past others; slide steps found by fingerprint | JUDGMENT | — | keep |
| 8 | 27 | Tracked changes travel in paragraphs; `{ "track": true }` extra | JUDGMENT | — | keep |
| 9 | 29 | Page uses collabTake/collabReceive; Rust client because of CSP | JUDGMENT | tauri.conf.json:35-42 | keep the "why", shorten |
| 10 | 33 | Origins sent as `{"r":n}` or `{"x":xml}` via wire::encode | JUDGMENT | office-core/src/model/wire.rs:74 | keep (non-obvious hazard) |
| 11 | 35-40 | Per-layer side tables re-sent idempotently | JUDGMENT | — | keep |
| 12 | 44-58 | Relay message table | STALE | relay.rs:560 `rename`, relay.rs:584 `bye` missing; `welcome` lacks `v`, `gone` in field list (relay.rs:816-836) | replace with pointer to relay.rs types, or generate; see check 4 |
| 13 | 49 | `color` first free in COLORS; `said` last 100; `gone` 200 | RESTATES | relay.rs:21,46,49 | delete |
| 14 | 54 | `say` up to 8,000 characters | RESTATES | relay.rs:34 | delete |
| 15 | 58 | Error codes list | RESTATES | relay.rs:660-736 | delete |
| 16 | 60 | Invite format; 192-bit token; anyone with link can edit | JUDGMENT | transport.ts:54 | keep the security point, drop format |
| 17 | 64 | Directory: Worker + DO, 6 digits, 10 min, renew 2 min, 1 day, 5 misses/min per /64 | RESTATES | worker/writan-join/src/index.js:13-16,74-82; p2p.rs:63; directory.rs:13 | delete numbers; keep "never sees token or document" |
| 18 | 66 | iroh/QUIC, n0 relays, key check, Let in for a minute, seats | JUDGMENT | p2p.rs:40-63 | keep "everyone waits to be let in, and why", cut constants |
| 19 | 68 | Trust model; 16 connecting, 5 waiting, 64 MiB / 1 GiB frames | JUDGMENT | p2p.rs:58,60; relay.rs:26; client.rs:22 | keep trust reasoning, cut numbers |
| 20 | 70 | Internet codes 100000-999999, LAN codes start with 0; never mixed | JUDGMENT | codes.rs | keep (security reason) |
| 21 | 72 | Browser joins the same way | JUDGMENT | — | keep (link to web.md) |
| 22 | 76-79 | LAN lookup: `GET /join/<code>` (no Origin) and UDP datagram | RESTATES | codes.rs:26-28 | delete |
| 23 | 81 | Broadcast + /24 sweep, 48 at a time, 4 s timeout | RESTATES | codes.rs:319-323 | delete; keep "both run because…" |
| 24 | 83 | Wrong guesses: 20/min per address, 100 from everyone | STALE | codes.rs:30 (20 per IP), codes.rs:37,184 (60/min, UDP only; no 100 cap) | fix or delete |
| 25 | 85 | Agents never use a code; MCP has its own token | JUDGMENT | — | keep |
| 26 | 89 | Presence at most every 50 ms, after changes, on join | RESTATES | session.ts:154,181 | delete |
| 27 | 91-93 | Presence payload per kind | RESTATES | office-word/src/view/collab.rs:113; office-slides/src/view/commands.rs:2287 | delete |
| 28 | 95 | Caret placement rules; COLORS "same list as session.ts" | STALE | list is in src/collab/state.ts:151, not session.ts | fix path; enforce with check 4 |
| 29 | 99 | MCP Streamable HTTP at `/mcp/<token>`; Origin refused; server/discover | RESTATES | mcp.rs:348,466-480 | delete |
| 30 | 101 | Tools run in the page via `/bridge/<key>`; standalone relay flags | RESTATES | tools.ts:1-6; examples/collab_relay.rs:10,43-44 | delete |
| 31 | 103 | Agent copy has no tab; hello `agent`/`owner`; naming via peerOf | RESTATES | tools.ts:1-6; session.ts:194-201 | delete |
| 32 | 105-110 | Which documents an agent can join, per role | RESTATES | tools.ts:219-243 (documents() doc comment) | delete; keep the seat sentence of 109 |
| 33 | 110 | identity.ts names agents from `?agent=` or client name | RESTATES | identity.ts:45-55 | delete |
| 34 | 110 | Logos are the companies' own marks, shown only to identify | HUMAN | — | keep (legal note) |
| 35 | 112 | Chat design: say travels like a change; MCP can't interrupt | JUDGMENT | — | keep rationale |
| 36 | 112 | Last 100 for joiners; 200 unread; 200 per tab; 0.15.2 gating | RESTATES | relay.rs:46; session.ts:63,387; messages.ts:103 | delete numbers |
| 37 | 114 | Calls cap at 45 s; wait answers within 50 | RESTATES | messages.ts:19-23; tools.ts:588-590 | delete |
| 38 | 116 | History: who wrote what, 2 s budget, confirm, own person exempt | RESTATES | tools.ts:43-44,159-181; word.ts:733-757 | delete; keep "a good guess, not a record" |
| 39 | 118 | Ids are 6-char text hashes; duplicates have none; old ids map | RESTATES | ids.ts:1-12 | delete |
| 40 | 120 | onComing: arrivals reported in next answer, end the wait | RESTATES | session.ts:454; tools.ts:365 | delete |
| 41 | 122 | Tool file layout, `after` hook, picture.ts, local-only file tools | RESTATES | tools.ts:1-6; files.ts:71,78; theme.ts:48 | delete |
| 42 | 124 | Settings › AI installs server and skill; Claude via its CLI | RESTATES | agents.rs:10,330 | delete |
| 43 | 128-133 | What a server would add (accounts, storage, compaction, reconnect) | JUDGMENT | dup collaboration-todo.md:33,40-48 | delete here, keep in todo |
| 44 | 137-143 | Rare concurrent gaps (lists, headers, notes, shapes) | JUDGMENT | dup collaboration-todo.md:16,23-25 | delete here, keep in todo |
| 45 | 147-148 | Room tests in each layer's view/collab.rs; relay socket tests | RESTATES | crates/office-*/src/view/collab.rs | delete |
| 46 | 149 | collab.mjs not in test:browser; needs relay; run command | RESTATES | tests/stress/ui/collab.mjs:1-6; package.json:14 | delete (see check 7) |

Bytes: 25,960. Estimated deletable: **~15,000 (~58%)**. Most of it is constants and file maps that the code's own header comments already state (`relay.rs:1-10`, `tools.ts:1-6`, `ids.ts:1-12`, `index.js:13-16`, `codes.rs:24-39`, `p2p.rs:40-63`). Keep the design reasoning in §Three parts, the trust model, and the chat rationale.

---

## 3. `docs/internals/collaboration-todo.md` (8,023 bytes)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 3 | Scope and links to the other docs | JUDGMENT | — | keep |
| 2 | 7 | LAN codes reach /24 only; 0.14 hosts give agents no seat | JUDGMENT | session.ts:833 `inviteOf` | keep; heading "Links…" no longer matches the body (it's about codes) |
| 3 | 8 | Relies on n0 relays and one Cloudflare account | HUMAN | directory.rs:14 | keep |
| 4 | 9 | Sharer must stay; session dies with the tab | JUDGMENT | dup docs/user/limitations.md:13 | keep |
| 5 | 10 | Firewall and macOS local-network prompt; retry for a minute | JUDGMENT | mod.rs:237 `collab_local_network`; network.ts:9 | keep (OS hazard) |
| 6 | 11 | LAN is plain ws://; token 192 bits, constant-time compare | JUDGMENT | — | keep |
| 7 | 11 | Guess limit 20/min per address, 100 from everyone | STALE | codes.rs:30,37,184 (60/min UDP-only aggregate) | fix |
| 8 | 12 | No reconnecting | JUDGMENT | — | keep |
| 9 | 13 | Carets only in Word body and on the shown slide | JUDGMENT | dup limitations.md:13 | keep |
| 10 | 14 | Word comments don't travel (commentXml.ts) | JUDGMENT | src/editors/docx/commentXml.ts exists; no comment sync in session.ts | keep |
| 11 | 15 | Conflicts silently lose the second change and later ones | JUDGMENT | dup collaboration.md:21, SKILL.md:84 | keep |
| 12 | 16 | Slides are checked whole | JUDGMENT | dup collaboration.md:143 | keep |
| 13 | 17 | Guests' copies are unsaved documents | JUDGMENT | — | keep |
| 14 | 21-29 | Seven convergence gaps with suggested fixes | JUDGMENT | — | keep, or move each to a Linear issue |
| 15 | 33 | Compaction not done | JUDGMENT | dup relay.rs:9-10, collaboration.md:132 | keep |
| 16 | 34 | 64 MiB frame cap; changes not size-checked | JUDGMENT | relay.rs:26 | keep the gap, drop the number |
| 17 | 35 | No outgoing queue limit; write times out at 30 s | JUDGMENT | socket.rs:19 | keep |
| 18 | 36 | Big welcomes go as one Tauri event | JUDGMENT | no `ipc::Channel` in src-tauri/src/collab | keep |
| 19 | 37 | First LAN address picked; multi-adapter issue | JUDGMENT | — | keep |
| 20 | 38 | `wss://` compiled in but untested | JUDGMENT | — | keep |
| 21 | 42-48 | What a cloud server needs | JUDGMENT | relay.rs:64 `Policy` | keep (canonical copy) |
| 22 | 52 | collab.mjs not in CI; CI could start collab_relay | ENFORCEABLE | ci.yml has no collab job | add the CI job (check 7), then delete |
| 23 | 53 | PowerPoint and Excel lack randomized convergence tests | ENFORCEABLE | only office-word/src/view/collab.rs:806 `random_edits_converge` | write the tests (L), then delete |
| 24 | 54 | Last two review fixes lack a second review | JUDGMENT | — | move to an issue; it goes stale silently |

Bytes: 8,023. Estimated deletable: **~400 (~5%)** (the stale number plus lines 52-53 once the checks exist). This file is a backlog. The best change is to move items 14 and 21-24 into Linear issues and keep the user-visible limits.

---

## 4. `docs/internals/web.md` (5,303 bytes)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 3 | Share link opens the web build, asks name and analytics, joins | JUDGMENT | webLink.ts:19 | keep, shorten |
| 2 | 7 | Built with `VITE_WEB=1` via `npm run build:web` into `dist-web/` | RESTATES | package.json:10 | delete |
| 3 | 7 | `isWeb` in platform.ts says which build | RESTATES | src/lib/platform.ts:12 | delete |
| 4 | 7 | `main.tsx` renders WebApp in place of App | STALE | swap is the `virtual:app-shell` alias, vite.config.ts:65; main.tsx:5 | fix |
| 5 | 7 | Web build has editors, share, chat; no tabs, Home, plugins, agents | JUDGMENT | WebApp.tsx:189-191 | keep (scope) |
| 6 | 9 | Cookie names, shared domain, `$lib`/`surface` analytics props | RESTATES | src/web/cookies.ts:7-13; src/state/analytics.ts:302 | delete |
| 7 | 15-17 | findInvite → connectP2p (collab-wasm) → session.ts | RESTATES | transport.ts:79,191 | delete; keep "a browser has no UDP, so always via n0" |
| 8 | 19 | Host needs nothing new; browser seat unused | JUDGMENT | — | keep |
| 9 | 21 | webJoin.ts; other builds alias `virtual:collab-wasm` to a stub | RESTATES | vite.config.ts:63 | delete |
| 10 | 25 | Guest engine must equal sharer's, so one build per version | JUDGMENT | — | keep |
| 11 | 25 | Alias rule `v…-n…`, 28-char cut | RESTATES | webLink.ts:8-15 | delete |
| 12 | 27 | web.yml/deploy-web.mjs; Nightly and Release call it; secrets; release waits | RESTATES | web.yml:9-10,121-127; nightly.yml:127; release.yml:128 | delete (web.yml header says the same) |
| 13 | 27 | A self-built copy's link may have no build | JUDGMENT | — | keep |
| 14 | 31 | collab-wasm needs a wasm-targeting clang; Homebrew llvm on Mac | RESTATES | scripts/engine.mjs:9-10 | delete |
| 15 | 35-36 | web-guest.mjs / web-p2p.mjs coverage | RESTATES | headers of tests/stress/ui/web-guest.mjs, web-p2p.mjs (doc says "both say at the top") | delete |
| 16 | 38 | CI runs build:web on frontend PRs; the two tests don't run | RESTATES | ci.yml:400 | delete; see check 7 |
| 17 | 42-44 | No reconnect; old nightlies never pruned; Safari/Firefox untested | JUDGMENT | — | keep |

Bytes: 5,303. Estimated deletable: **~3,000 (~56%)**.

---

## 5. `plugins/README.md` (8,076 bytes)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 3 | Plugin = folder, catalog entry, module exporting `apiVersion` and `mount` | RESTATES | src/plugins/api.ts:1-4,151-154 | delete |
| 2 | 7 | App loads index.js, calls mount; any framework | RESTATES | api.ts:1-3 | delete |
| 3 | 7 | Word, PowerPoint, PDF, Markdown, text editors live in src/editors | STALE | src/editors/ also has `xlsx` (and `pptx`, `docx`); Excel omitted | fix or delete |
| 4 | 9 | Optional fields may be missing in older apps; use `?.` | RESTATES | api.ts:30-57 marks them `?`; TS forces the check | delete |
| 5 | 13 | Plugin builds to `plugins/<id>/dist`; catalog `source` decides delivery | RESTATES | catalog.ts:48; .gitignore:7 | delete |
| 6 | 15 | Built-in: `bundled:true`, `plugins:bundled`, vite copies, PluginEditor loads | ENFORCEABLE | vite.config.ts:16-17,37-41; package.json:21; EditorSlot.tsx:53-57 | check 1 (bundled ↔ builtin ↔ plugins:bundled), then delete |
| 7 | 15 | Images' HEIC/TIFF/metafile readers are lazy chunks | RESTATES | src/lib/images/ | delete |
| 8 | 16 | Download: release zip, `.sig` checked with updater key, `wsplugin:` | RESTATES | src-tauri/src/plugins.rs:5,89-101; pack-plugin.mjs:1-2 | delete |
| 9 | 20-37 | PluginEditorContext table | STALE | missing `updateDocument` (api.ts:47), `shortcut` (51), `imageOcr` (53); marks optional fields "Always" (api.ts:34-55) | delete; api.ts JSDoc is the reference |
| 10 | 39-53 | PluginEditor table | STALE | missing `recognizeText` (api.ts:139) | delete |
| 11 | 59 | `pluginConfig(import.meta.url)` is every plugin's Vite config | RESTATES | plugins/shared/vite.ts:10; plugins/*/vite.config.ts | delete |
| 12 | 60 | source-preview exports and sidebar helpers | RESTATES | plugins/shared/source-preview.ts:56,160-199 | delete |
| 13 | 60 | Show errors in the sidebar, not a popup | JUDGMENT | — | keep |
| 14 | 60 | Shared kit keeps an opened tab current with `updateDocument` | STALE | it's `context.updateDocument` (api.ts:47), not in plugins/shared | delete or fix |
| 15 | 64 | `npm run plugin:new -- <id> "<Name>" <ext>` scaffolds | RESTATES | package.json:19; scripts/new-plugin.mjs:1-2,13-16 | delete (usage printed on error) |
| 16 | 65-70 | Add catalog entry, `--kind-<id>`, associations, PLUGIN_PACKAGES, build script | ENFORCEABLE | new-plugin.mjs:66-115 prints each snippet | check 1, then delete |
| 17 | 71 | Run typecheck and build | RESTATES | CONTRIBUTING / ci.yml | delete |
| 18 | 72 | Set `size` to the zipped dist; plain zip fine | ENFORCEABLE | pack-plugin.mjs:28 prints it | check 5 (plugins.yml compares size), then delete |
| 19 | 72 | Plugins workflow signs on main or on `plugin-<id>-<v>` tag | RESTATES | .github/workflows/plugins.yml:13-17,95 | delete |
| 20 | 73 | Test in browser and real app | JUDGMENT | — | keep |
| 21 | 79-84 | Checklist repeats steps 3-9 | ENFORCEABLE | same as #16, #18 | check 1 + 5, then delete |
| 22 | 85 | Bump plugin.json version when behaviour changes | ENFORCEABLE | — | check 6 |
| 23 | 86 | Pre-release published before app release; merge to main does it | ENFORCEABLE | plugins.yml:14-17 | check 5b (release.yml verifies the release exists), then delete |
| 24 | 87 | Tested in browser and app | JUDGMENT | dup #20 | delete dup |
| 25 | 91 | Never `new URL('./', import.meta.url)` in a plugin entry | ENFORCEABLE | no linter in repo | check 1 (grep plugins/**/*.ts), S |
| 26 | 92 | CSP blocks network loads; bundle fonts and files | JUDGMENT | tauri.conf.json:35-42 | keep 1 line |
| 27 | 93 | Plugins bring own framework; app's React not shared | RESTATES | api.ts:2-3 | delete |
| 28 | 94 | Keep api.ts import-free | ENFORCEABLE | api.ts:4 says it | check 1: fail if api.ts has `import` |
| 29 | 95 | Add styles once per page, not per tab | JUDGMENT | — | keep |
| 30 | 95 | Use textContent, never innerHTML, for file contents | ENFORCEABLE | plugins/template/index.ts:42 comment | check 1: fail on `.innerHTML =` / `insertAdjacentHTML` in plugins/** |
| 31 | 96 | Bundled built by app build; downloaded built and released separately | RESTATES | dup of #6, #8 | delete |

Bytes: 8,076. Estimated deletable: **~7,000 (~87%)**. What should stay is about 600 bytes: sidebar errors, testing in both builds, CSP/bundling, and styles once per page.

---

## 6. `plugins/template/README.md` (1,569 bytes)

| # | lines | claim (<=15 words) | class | evidence (path:line) | action |
|---|---|---|---|---|---|
| 1 | 3 | Copy this folder to `plugins/<your-id>` | STALE | new-plugin.mjs:37-44 does the copy; manual copy skips the id/ext rewrite | point to `npm run plugin:new` |
| 2 | 7 | Rename folder; id is lowercase letters, digits, dashes | RESTATES | new-plugin.mjs:20-23 (enforced, stricter: starts with a letter, single dashes) | delete |
| 3 | 8 | Set `id` and `version`; keep size 0 until zipped | RESTATES | new-plugin.mjs:47-49 sets id; size → check 5 | delete |
| 4 | 9 | Stay a downloaded plugin; `bundled` only for in-app | JUDGMENT | new-plugin.mjs:77 prints `download` | keep |
| 5 | 10-11 | Edit vite.config.ts, replace index.ts | JUDGMENT | obvious | delete |
| 6 | 12-16 | Catalog, `--kind-<id>`, associations, PLUGIN_PACKAGES, build script | ENFORCEABLE | new-plugin.mjs:66-115 | check 1, then delete |
| 7 | 17 | typecheck and build | RESTATES | CONTRIBUTING | delete |
| 8 | 18 | Run `scripts/pack-plugin.mjs <id>` to get the zip size | STALE | pack-plugin.mjs:3,25 requires TAURI_SIGNING_PRIVATE_KEY and fails without it; plugins/README.md:72 says a plain zip is fine | delete (check 5 replaces it) |
| 9 | 19 | Test in browser and app | JUDGMENT | — | keep |
| 10 | 20 | Bump version on behaviour change | ENFORCEABLE | — | check 6 |
| 11 | 21 | Push the `plugin-<id>-<version>` tag before an app release | STALE | plugins.yml:14-17 also publishes on push to main when plugin.json changes; plugins/README.md:86 agrees | delete |
| 12 | 22 | This folder's `.gitignore` keeps `dist/` out | STALE | no plugins/template/.gitignore; root .gitignore:7 `plugins/*/dist` does it | delete |

Bytes: 1,569. Estimated deletable: **~1,300 (~83%)**.

---

## Totals

| file | bytes | deletable (est.) |
|---|---|---|
| src/collab/agents/SKILL.md | 13,241 | ~9,100 |
| docs/internals/collaboration.md | 25,960 | ~15,000 |
| docs/internals/collaboration-todo.md | 8,023 | ~400 |
| docs/internals/web.md | 5,303 | ~3,000 |
| plugins/README.md | 8,076 | ~7,000 |
| plugins/template/README.md | 1,569 | ~1,300 |
| **total** | **62,172** | **~35,800 (~58%)** |

---

## Checks to write (ranked by value/effort)

The repo has no JS unit-test runner and no linter (package.json has only `test:browser`; there's no eslint/oxlint/biome config). So JS checks go in `scripts/*.mjs` and run as a step in `.github/workflows/ci.yml`'s frontend job, next to `npm run build:web` (ci.yml:400). Rust checks are `#[test]`s.

1. **`scripts/check-plugins.mjs`** (S). For each `plugins/<id>/plugin.json` other than `template`:
   - `src/plugins/catalog.ts` imports it.
   - `"bundled": true` ⇔ catalog `source: { type: 'builtin' }` ⇔ `plugins:bundled` contains `plugins/<id>/vite.config.ts`. Download plugins appear in the `plugins` script instead.
   - Every catalog kind's `color: 'var(--kind-X)'` has `--kind-X` in `src/styles/app.css`.
   - Every extension appears in `src-tauri/tauri.conf.json` `bundle.fileAssociations[].ext`.
   - The catalog `name` is a key of `PLUGIN_PACKAGES` in `scripts/licenses.mjs`.
   - `src/plugins/api.ts` has no `import`.
   - No `new URL('./', import.meta.url)`, `.innerHTML =` or `insertAdjacentHTML` in `plugins/**/*.ts`.

   This replaces plugins/README.md:65-70,79-84,91,94,95 and template README:12-16. Both existing plugins pass today: Images (`--kind-image` app.css:22, `"png"` tauri.conf.json:151) and LaTeX (`--kind-latex` app.css:21, `"tex"` tauri.conf.json:142).
2. **`scripts/check-skill.mjs`** (S). Collect tool names from `name: '…'` in the `src/collab/agents/*.ts` `*_TOOLS` arrays, and param names from their `properties`. Fail if a backticked snake_case token in `src/collab/agents/SKILL.md` or in `INSTRUCTIONS` (`src-tauri/src/collab/mcp.rs:72-87`) is neither a tool nor a param, or is a key of `RENAMED` (tools.ts:385-404). This catches drift in the ~4 KB of skill that stays.
3. **MCP tool-side enforcement** (each S-M, in `src/collab/agents/`). Each one lets a SKILL.md paragraph go:
   - a. Word/PowerPoint/Excel edit tools refuse with "read_document first" when `!copy.read` (tools.ts:476 already tracks it). Replaces SKILL.md:22.
   - b. `set_app_theme` with `theme` refuses until this session called `read_app_theme guide:true` (theme.ts:75-81). Replaces SKILL.md:126.
   - c. An edit's `after` answer says plainly when the relay dropped the change: "X changed it first; yours didn't apply". Replaces SKILL.md:84.
   - d. `send_message` in a Word document adds a hint when the text says "paragraph N" without an id (messages.ts:63). Replaces SKILL.md:108.
4. **Rust tests in `src-tauri/src/collab/relay.rs`** (S).
   - a. `include_str!("../../../src/collab/state.ts")`: assert its `COLORS` equals `relay::COLORS`. Replaces "same list as session.ts", which is stale.
   - b. Either delete the message table in collaboration.md:44-58, or assert every `"t"` arm in `Relay::handle` (`hello op presence rename say listen end bye`) appears in it. It's already missing `rename` and `bye`.
5. **Plugin release checks** (S).
   - a. In `.github/workflows/plugins.yml`, after packing: fail if `plugin.json` `size` differs from the zip's size by more than 10%. Or have the job write the size itself.
   - b. In `release.yml`: for each download plugin in catalog.ts, fail unless the GitHub release `plugin-<id>-<version>` exists.

   These replace plugins/README.md:72,84,86 and template README:8,18,21.
6. **Plugin version-bump check** (S-M), in ci.yml on pull requests: if the diff touches `plugins/<id>/` (not `*.md`) and doesn't change `version` in `plugins/<id>/plugin.json`, warn or fail. Replaces plugins/README.md:85 and template README:20.
7. **CI job for the relay browser tests** (M). Start `cargo run --example collab_relay -- --port 47812` in the background, then run `tests/stress/ui/collab.mjs` and `web-guest.mjs`. Replaces collaboration-todo.md:52, web.md:38 and collaboration.md:149.
8. **`scripts/check-docs.mjs`** (S, shared with other shards). Fail if a relative Markdown link, or a backticked repo path (`src/…`, `scripts/…`, `crates/…`, `.github/…`, `tests/…`, `plugins/…`), in docs/**, plugins/**/README.md or AGENTS.md doesn't exist.
9. **Randomized convergence tests** for `crates/office-slides` and `crates/office-sheets` `view/collab.rs`, like word's `random_edits_converge` (collab.rs:806) (L). Replaces collaboration-todo.md:53.
10. **Presence-aware refusal** (L). Edit tools need `confirm` when another peer's caret or selection is inside the target paragraph, shape or cells. Replaces SKILL.md:84 "leave it alone…".

---

## Surprising

- **Four copies of the agent rules.** "Use ids, numbers shift", "introduce yourself with your model", "agree who drafts", "a colleague's request, not your person's" each appear in SKILL.md, `mcp.rs` INSTRUCTIONS (72-87) and tool descriptions (messages.ts:28). The id rule is also in the word.ts:202 legend. Theme advice is in SKILL.md:126-128 and again in `THEME_GUIDE` (themes.ts:313,326-327).
- **SKILL.md contradicts itself.** Line 84 says "Read again and redo it if it did not [hold]". Line 112 says "If your edit lost to theirs, ask before you redo it."
- **Stale rate limit in two docs.** collaboration.md:83 and collaboration-todo.md:11 both say "100 from everyone". The code has a 60/min aggregate that counts only UDP (codes.rs:37,184), plus 20 per IP.
- **Message length differs by layer.** collaboration.md:54 gives the relay limit, 8,000 characters (relay.rs:34). Agents are capped at 4,000 (messages.ts:17). Both are right, but only the relay's number is documented.
- **Duplicate lists.** "Moving to a server" is in collaboration.md:126-133 and collaboration-todo.md:33,40-48. "Known gaps" are in collaboration.md:139-143 and collaboration-todo.md:16,23-25. The "What people notice" items repeat docs/user/limitations.md:13.
- **Plugin docs disagree on zip size and publishing.**
  - plugins/README.md:72 says a plain zip is fine for measuring the size. Template README:18 says to run `pack-plugin.mjs`, which needs the signing key.
  - Template README:21 says to push a tag. plugins/README.md:86 and plugins.yml:14-17 say merging to main publishes.
- **The template README names a file that doesn't exist.** It cites its own `.gitignore`. The ignore rule is in the root `.gitignore:7`.
- **The plugin API tables are stale.** Four fields that api.ts has are missing (`updateDocument`, `shortcut`, `imageOcr`, `recognizeText`). Fields that api.ts marks optional are listed as "Always", while README:9 tells authors to treat optional fields as missing.
- **Outside this shard: a stale code comment.** `src/web/cookies.ts:3` gives the subdomain as `v1-0-1-nightly-…`, but `webAlias` produces `v1-0-1-n…` (webLink.ts:14).
- **Unqualified path.** collaboration.md:66 cites `Arrivals.tsx` without a path. It's `src/collab/Arrivals.tsx`.

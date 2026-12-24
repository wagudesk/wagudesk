# Replacing IronClaw: inventory and sketch

> **History.** Design document for replacing IronClaw (December 2026).
> It is done: wgd-agent (`agent/`) replaced IronClaw on 2026-12-10. The
> current state is in `docs/PROJECT.md`; what remains is in `TODO.md`.

Why: IronClaw is unlikely to be maintained. We replace it with
our own agent server in Rust, inspired by goose's stack
(`rmcp`, `agent-client-protocol`, axum, tokio, reqwest, schemars,
opentelemetry).

## 1. What IronClaw does for us today

For each item: what we use, and what it costs us.

| # | Function | What we use | What it costs today |
|---|---|---|---|
| 1 | Agent loop | LLM via OpenRouter (provider `openrouter`, `reasoning_details` kept), model = per-team preset `@preset/wagudesk-team-<id>`, tool calls, streaming | impossible to add fields to the request body (hence the presets); **no images** in the OpenRouter adapter |
| 2 | MCP client | "hosted" MCP servers: mcp-site, git, vm, compta, mail, dns, llm, each with one bearer per user, registered through the API (`register-hosted-mcp`, `install`, `setup`) | **public https required**, private IPs hard-refused: every tool call goes out through the public IP and comes back through the host's Caddy (hairpin), although the servers are on the same docker network; `connect-mcp` must connect *as* each user |
| 3 | Multi-user | `admin`/`member` accounts, one API token per user (`POST /admin/users`), chat threads per user | no isolation between companies within an instance: one instance per team; tokens to keep in sync (`sync-users`, gopass, `users.caddy`) |
| 4 | Storage | Postgres + pgvector (threads, messages, accounts, secrets), TLS required and verified | a `pki` container just for that; the "resource governor" is a singleton: never two processes |
| 5 | WebUI | chat (threads, timeline, SSE events), attachments, settings | patched by the gateway with text replacements in the minified JS: the brand, the title, the TEE panel, **an SSE bug** (reconnect up to 30 s, upstream PR not merged); everything breaks silently at the next version |
| 6 | Added scripts | `boot.js` (token), `vm.js` (mcp-vm's code tab), `brand/ui.js` (brand, credit badge) | injected into `<head>` by the gateway; they depend on IronClaw's DOM |
| 7 | Persona | `SYSTEM.md` rendered by `wgd persona` and installed in IronClaw | — |
| 8 | Attachments | file in the `home` volume, and the message says "read it there" | `read_file` fails on images: we go through mcp-site's `image_read` tool |
| 9 | Tool approval | `auto_approve_tools: true` everywhere | the "publish?" confirmation is done by the persona, not by the interface |
| 10 | Not used | shared projects (hidden), skills, routines, `thread-scrape` | — |

Sign-in is not on the list: it is already ours. wgd-auth
handles sign-in, and the gateway injects the user's IronClaw
token.

## 2. What we gain by rebuilding it

- **MCP servers called directly on the internal network**: no more hairpin, no more
  required public https. No more need for `connect-mcp` as
  each user: the agent server knows who is talking (the gateway tells
  it) and passes the identity to the MCP servers.
- **No more IronClaw tokens**: the identity comes from the gateway
  (signed `X-Wgd-User`, as for mcp-vm). `sync-users` shrinks to the
  list of members.
- **Native images**: multimodal content sent as is to OpenRouter.
- **Free fields in the request** (`provider`, `reasoning`…): the
  presets become optional.
- **Tool approvals in the interface**: a « Publier » (Publish) button and
  not a promise from the model.
- **OpenTelemetry traces**: one trace per message, with one span per
  LLM call and per tool call.
- **An interface of our own**: no more patches on minified JS; the brand,
  the credit badge, the code tab and the link to the team page
  are planned from the start.

## 3. `wgd-agent`: the server (`agent/`)

One container per team, in place of `ironclaw` (same address `.12`).
Starting point: the spec `docs/AGENT-SPEC.md` (oi-kit, one process per
team, the `gate` as a convenience and the authority in the MCP servers). But **we
do better** than IronClaw's contract (recorded in `docs/webchat-v2.md`, since deleted: see the git history) instead of
copying it.

- **Engine**: oi-kit (`oi-kit-agent`, `oi-kit-providers`,
  `oi-kit-provider-types`, pinned version `=0.1.0-alpha.16`). It is a
  state machine made of operations (inference, tools…) whose effects
  are persisted, and which resumes from the saved state.
- **LLM**: oi-kit's `openrouter` provider, streaming. The
  free parameters (`provider`, `reasoning`) go through
  `configured_parameters`: the presets become optional.
- **HTTP**: axum.
- **Storage**: the stack's Postgres, schema `wgd_agent` (next to
  IronClaw during the switch-over, and in the `pg_dump` backups).
  Each message is stored as oi-kit produces it (JSON), in order;
  the conversation is replayed by merging them.
- **Identity**: the gateway only. It sends `X-Wgd-User` (the login)
  and `X-Wgd-Gateway-Key` (the stack's shared secret). The members
  come from a file written by `wgd` (`login, email, name, role`).
  **No more per-user tokens.**
- **Persona**: the `SYSTEM.md` rendered by `wgd persona`, re-read if it changes.
- **Tools** (lot 2, `tools.rs`): the stack's mcp-* servers, called directly on the
  internal network (`http://mcp-site:8000/mcp`…), through oi-kit's MCP
  client (`ExtensionManager`, one set of connections per member). Each
  call carries the bearer of the member who is talking: the servers know who
  is calling, as today, without changing anything on their side. Tools
  are named `<server>__<tool>`.
  - Files written by `wgd`: `AGENT_MEMBERS` gains `bearer`;
    `AGENT_TOOLS` lists the servers and the confirmation rules.
  - **Confirmation (`gate`)**: the rule `proposal_publish` makes the call
    wait; `mail_send+code` only the call that carries a `code`
    (the second of the two-step tools). Default list: publish,
    accounting that cannot be undone, and the confirmation of mail, DNS and LLM.
    The request is a message in the conversation: it survives a
    restart. The servers keep the authority (roles, codes).
  - **Images**: sent to the model if `LLM_VISION=1` (a preset hides the
    model: `wgd` knows it, oi-kit does not). Otherwise, with `AGENT_ATTACH_DIR`
    (the volume where mcp-site reads attachments), the image is stored there
    and a note only the model sees tells it to call `image_read`
    (the image model from `[llm]`), as with IronClaw.
- **Telemetry**: `tracing`; oi-kit already opens `gen_ai.*` spans
  (OpenTelemetry in lot 3).

## 4. The API (`/api/v1`)

| Method | Path | Role |
|---|---|---|
| GET | `/health` | 200 `ok` |
| GET | `/api/v1/me` | `{login, name, email, role, assistant, images}` (`images`: the model sees images, LLM_VISION) |
| GET | `/api/v1/threads` | my threads, most recent first: `[{id, title, updated_at, running, shared, follow}]`, then those shared with me (`shared_by`, `shared_by_name`, `role`) (docs/BACKLOG.md 09) |
| PUT | `/api/v1/threads/{id}` | creates the thread `{id}` (UUID chosen by the client); idempotent |
| GET | `/api/v1/threads/{id}` | `{thread, origin, messages, gates, running, partial, access, via, thread_owner, shares, follow, names, gates_for, actor}` (`gates`: pending confirmations; `gates_for`: who must answer them; `access`: owner, write, read, team; `via` for a guest: share, task (a run of a shared task), parent (the sub-agent of a shared thread, read-only); `origin` of a run: `{scope, of, path, trigger}`, `of`: another member's personal task; each message has its `author`); 404 for anyone without access |
| DELETE | `/api/v1/threads/{id}` | deletes the thread (its creator only: 403 for a guest) |
| GET | `/api/v1/threads/{id}/shares` | the sharing (docs/BACKLOG.md 09, agent/src/share.rs): `{owner, owner_name, role, via, follow, shares: [{login, name, role, shared_by, at}], members, manage, task}` (`task`: the task the thread is a run of, `{scope, of, path}`); a conversation or a task run can be shared, not a sub-agent (it is read with its parent) |
| PUT | `/api/v1/threads/{id}/shares/{login}` | `{role: read\|write, acknowledged}`: invites (or changes the right); the creator only; a new invitation requires `acknowledged: true` (the page's warning), otherwise 422 |
| DELETE | `/api/v1/threads/{id}/shares/{login}` | removes the invitation (the creator, or the guest herself): the thread, its sub-agents, its results, its search, its notifications go away for her (unless a share of the task still gives them to her); 422 to leave a thread opened through its task (you leave the task) |
| PUT | `/api/v1/threads/{id}/follow` | `{login\|null}`: who handles the follow-up (the creator or a guest); the creator only |
| POST | `/api/v1/threads/{id}/messages` | `{id, text, images?: [{mime, data}], files?: [{id, name, mime}]}` (client UUID; images in base64, png/jpeg/webp/gif, 4 at most, 5 MB each) → 202 `{run: true}`; idempotent on `id`; 409 if a run is already going. Writing while a confirmation is waiting refuses it (the model knows) |
| POST | `/api/v1/threads/{id}/gates/{call}` | `{allow: true\|false}`: the answer to a confirmation → 202, the run resumes; 404 if nothing is waiting for that call |
| GET | `/api/v1/threads/{id}/messages/{mid}/images/{n}` | the message's `n`-th image |
| POST | `/api/v1/threads/{id}/files?name=…` | attaches a file to the thread (raw body, 20 MB at most) → `{file: {id, name, mime, size, author}}`; the creator and a participating guest (kept in the thread's folder, with its author); 403 when read-only |
| GET | `/api/v1/threads/{id}/files` | the thread's files `{files: [{id, name, mime, size, at, author}]}`; the creator and their guests |
| GET | `/api/v1/threads/{id}/files/{file}` | a file of the thread or one the assistant handed over (`vm_get`), as a download; the thread's owner and their guests (docs/PROJECT.md §11c) |
| GET | `/api/v1/schedules/task?scope=…&path=…&of=…` | the page of a scheduled task; `of`: another member's personal task, shared with me (otherwise 404); `sharing: {manage, shares, members, mine, owner_name}`, `history` (I see its runs) |
| PUT | `/api/v1/schedules/shares` | `{scope, path, login, role: read\|write, acknowledged}`: shares a task (its page, its instructions, all its runs that ran on behalf of this person, past and future); only the person on whose behalf it runs (403 otherwise, even for an admin); new invitation: `acknowledged: true`, otherwise 422 |
| DELETE | `/api/v1/schedules/shares` | `{scope, path, login, of?}`: removes the invitation (the person who made it) or leaves it (the guest herself, `of` for another member's personal task): its runs, their sub-agents, its search, its notifications go away for her |
| POST | `/api/v1/threads/{id}/cancel` | stops the current run |
| GET | `/api/v1/threads/{id}/events` | the thread's SSE stream (below) |
| GET | `/api/v1/search?q=…&limit=…` | full-text search in the text of my messages and of threads shared with me (docs/BACKLOG.md 08, 09): `{results: [{thread, title, kind, message, role, at, snippet: [{text, hit}], shared_by}], names}`, best first; 422 without a word |
| GET | `/api/v1/journal` | the log of sensitive actions (agent/src/journal.rs, BACKLOG 10), most recent first: `{entries: [{id, at, kind, tool, action, target, reference, requester, approver, asked, origin, state, detail, decided_at, ended_at, thread, thread_title}], more, admin, people, names}`; filters `kind` (site, mail, dns, compta, llm, web, github), `state` (refused, executed, failed, unknown, approved, running, or `pending`), `person`, `from`, `to`, `before` (RFC 3339), `limit` (100 at most). An admin reads the team's log, a member the actions that concern them (requested or approved by them, done in their threads, in a thread shared with them while it is, or by a team task they are responsible for: its `owner:`); `thread` only for whoever can open the thread (owner, guests while shared) |
| GET | `/api/v1/journal.csv` | the same log as a CSV file (`Content-Disposition: attachment`), same filters (except `limit`) and same reading rules, the 10,000 most recent: UTF-8 with BOM, `;`, French headers (Date, Action, Type, Cible, Référence, Demandé par, Origine, Approuvé ou refusé par, Confirmation demandée, État, Détail, Décidé le, Terminé le, Conversation), dates in the team's time zone; every cell in quotes, a cell starting with `=` `+` `-` `@` (or tab, carriage return) prefixed with an apostrophe (no formula in a spreadsheet) |
| GET | `/api/v1/connectors` | the catalogue's connectors (agent/src/connectors.rs, BACKLOG 11): `{connectors: [{id, name, publisher, description, host, access, permissions, data, tools: [{name, description, listed}], dropped, credential: null\|{label, help, set}, state: on\|off\|down, detail, checked_at, down_since, enabled_by, enabled_by_name, enabled_at}], editable}`; reserved for the team's admins (403 for a member, decided on 2026-12-13; their assistant still uses the active connectors), `editable` always true. Never the credential itself |
| PUT | `/api/v1/connectors/{id}` | `{credential?, acknowledged}`: an admin turns it on (new activation: `acknowledged: true`, the page showed what it reads and sends) or changes its credential; the server is reached first (with the credential): 422 if it does not answer, refuses the credential or offers no approved tool (nothing is changed); 403 for a member, 404 outside the catalogue |
| DELETE | `/api/v1/connectors/{id}` | an admin turns it off: no more calls from now on, credential erased |
| POST | `/api/v1/connectors/{id}/check` | an admin checks it (lists its tools again): « en panne » (down) or active again; 409 if it is off |
| GET | `/api/v1/github` | pull requests (agent/src/github.rs, BACKLOG 13): `{configured, editable, repos: [{name, github, base, protected, description, allowed, changed, added_by, added_at}]}`: the team's repositories that are on GitHub (mcp-git `/internal/repos`) and those an admin has allowed; `configured: false` without a GitHub token on the server (`me.github` too) |
| PUT, DELETE | `/api/v1/github/repos/{name}` | an admin allows (with their current GitHub name) or removes a repository; 403 for a member, 404 for a repository that is not on GitHub; answers like `GET /api/v1/github` |
| GET | `/api/v1/github/pr?repo=…&branch=…` | the confirmation preview and the card: `{repo, github, base, head, files: [{status, path}], files_total, commits: [{commit, subject}], pr: null \| {number, url, title, draft, state (open, closed, merged), base, head, head_sha, synced, checks: {state, label, items: [{name, state, label, url}]}}}`; states `pending` (waiting), `running` (in progress), `success` (passed), `failure` (failed), `none` (no tests); 422 with the reason in French (repository not allowed or pointing elsewhere, main or protected branch, unknown branch) |

A **message**:

```json
{"id":"…","role":"user|assistant","created":1765338970,
 "parts":[{"type":"text","text":"…"},{"type":"thinking","text":"…"},
          {"type":"image","mime":"image/png","n":0},
          {"type":"tool_call","id":"…","name":"site__site_read","args":{}},
          {"type":"tool_result","id":"…","ok":true,"text":"…"},
          {"type":"gate","id":"<call>","name":"site__proposal_publish","args":{},"answer":null},
          {"type":"error","text":"…"}]}
```

A tool is read in three steps, all in messages:

1. the `tool_call` in the assistant's message;
2. the `gate`, if any, with `answer` at `null`, then `"allow"` or `"deny"`;
3. the `tool_result` with the same `id`, in a `user` message: this is
   oi-kit's format, to be shown under the call.

The **stream** is designed to be easy to resume:

- **Reconnect**: the client re-reads `GET /threads/{id}` then reopens the
  stream. No cursor to keep.
- **On open**: if a run is going, a `partial` event gives the
  current message, with all the text received so far.

The events:

| Event | Data | When |
|---|---|---|
| `run` | `{status: "running"\|"done"\|"waiting"\|"failed"\|"cancelled", error?, gates?}` | start and end of a run; `waiting`: a confirmation is waiting (`gates`) |
| `delta` | `{message_id, parts}` | pieces of the current message, word by word |
| `message` | a complete message | when it is saved |
| `gate` | `{id, answer}` | a confirmation has just been answered |
| `partial` | a message in progress | when the stream opens |
| `ping` | — | every 15 s |

Later:

- attachments other than images (lot 3);
- `PUT /api/v1/admin/members` if we prefer `wgd` to push the members
  rather than write the file.

## 5. Lots

1. **The pipe** (done, `tests/agent.mjs` 33/33):
   - health, identity through the gateway, members, threads;
   - a message, and its answer streamed over SSE from OpenRouter;
   - persona, Postgres storage;
   - no tools.
2. **The tools** (done, `tests/agent.mjs` 68/68 with a fake MCP server;
   tried locally on wagulu's real mcp-* servers):
   - the mcp-* servers called directly, with the member's bearer;
   - calls and results in the messages;
   - persisted `gate` (resumes after a restart), refusal, or refusal by
     writing something else;
   - images sent by the user.

   Remaining: the persona must no longer ask "do you confirm?" in the
   text for what the `gate` already asks.
3. **The code workspace inside the agent** (done, `tests/agent.mjs` 82/82):
   what was mcp-vm lives in `src/vm/` (docs/PROJECT.md §11c).
   - The vm_* tools remain an MCP server (`/mcp/vm`), called locally
     by the agent's client with the member's bearer (the `code`
     server).
   - The bridge to the page, the VM's network (WISP) and the frame's
     files are under `/v2/vm/`, behind the gateway's sign-in.
   - The Terminal drawer is in `ui/`.
   - One container fewer; IronClaw's interface loses its Terminal.
4. **The comfort**: OpenTelemetry, attachments, memory, then the
   switch-over (`/` goes to the agent, IronClaw leaves).

The interface (`ui/`, see `ui/README.md`) speaks `/api/v1`: threads, stream,
tools, confirmations, images, and the code workspace's Terminal.

### Side by side: `/v2/`

wgd-auth knows one origin per team. So the agent lives on the same
host as the chat, under `/v2/`, and IronClaw keeps the rest. Tried on
wagulu's local stack: page, threads, tools, image through `image_read`,
credit badge.

- **Image** (`agent` shard of `build/Dockerfile`, generated from `stack/shards.toml`):
  - the interface is built with `UI_BASE=/v2` (context `uisrc` =
    `ui/`) and served by the agent itself (`AGENT_UI_DIR`, falling back to
    `index.html`);
  - `/_app/immutable` is cached long, the rest `no-cache`;
  - the page's CSP is in a meta tag (hashes of SvelteKit's
    script).
- **Compose** (service `agent`): the stack's Postgres (schema
  `wgd_agent`), the persona, `AGENT_DIR` read-only, and the
  `home` volume (sub-path `workspace`) mounted at `/attach` for the images
  that mcp-site reads.
- **Gateway**: `handle_path /v2/*`, behind the same sign-in.
  - It adds `X-Wgd-User` and `X-Wgd-Gateway-Key`, replacing those
    from the browser.
  - It removes `Authorization` and `Cookie`.
  - It answers 404 if `AGENT` is not `on`.
- **`wgd`** (`cp/src/agent.rs`):
  - the `agent` module of `customer.toml` (on by default);
  - the gateway key in gopass, `<id>/agent-gateway-key`;
  - two files in `customers/<id>/agent/`: `members.json` (with
    the bearers from `wgd connect-mcp`) and `tools.json` (the modules'
    mcp-* servers). `up` and `connect-mcp` rewrite them, `deploy` pushes them.

## 6. Open questions

- **IronClaw history**: take it over (reading their Postgres) or
  start afresh?
- **The switch-over**: once `/v2/` has proven itself, `/` goes to the
  agent. Team by team?

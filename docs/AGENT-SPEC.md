# Minimal spec: an agent server in place of IronClaw (based on oi-kit)

> **History.** Starting spec for wgd-agent, superseded by `docs/AGENT.md` and then by
> the code (`agent/`). IronClaw has been gone since 2026-12-10.

Goal: write the smallest server that replaces `ironclaw:3000` in the stack, without
touching `cp/`, `mcp/`, the workspace template, or `stack/gateway/Caddyfile`.

Starting decision: **one process per customer** (as today, one container per
customer). No multi-tenancy inside the process. That is what keeps the spec short.

---

## 1. What already exists and must be served as is

Taken from the code, not guessed.

### Called by the control plane (`cp/src/ironclaw.rs`, 155 lines)

| Method | Path | Body | Expected response |
|---|---|---|---|
| GET | `/api/health` | — | 200, body does not matter (probed by `locate()` and `wait_ready()`) |
| GET | `/api/webchat/v2/admin/users` | — | `{users: [{id, email, display_name, role}]}`, also serves as a token test |
| POST | `/api/webchat/v2/admin/users` | `{email, display_name, role}` | `{user, api_token}` — **the token is the key piece** |
| PUT | `/api/webchat/v2/admin/users/{id}` | `{role}` | 200 |
| POST | `/api/webchat/v2/extensions/register-hosted-mcp` | `{desired_id, desired_name, endpoint, auth_selection}` | 200 |
| POST | `/api/webchat/v2/extensions/install` | `{package_ref: {kind, id}}` | 200 |
| POST | `/api/webchat/v2/extensions/{id}/setup` | `{client_action_id, action, payload}` | 200 |

### Called by the browser (the UI, to be rewritten — but keeping the shapes avoids touching the gateway)

| Method | Path | Role |
|---|---|---|
| GET | `/api/webchat/v2/session` | `{user_id, features}` — who I am |
| POST | `/api/webchat/v2/threads` | `{client_action_id}` → `{thread_id}` |
| GET | `/api/webchat/v2/threads` | list of conversations |
| GET | `/api/webchat/v2/threads/{id}/timeline` | finalized + in-progress messages |
| POST | `/api/webchat/v2/channels/web-app/messages` | `{client_action_id, thread_id, content}` |
| GET | `/api/webchat/v2/settings/tools` | approval policy per tool |
| GET | `/assets/*`, `/` | the UI's static files |

`stack/gateway/Caddyfile` already routes everything else to us (`/__wgd/auth/*` →
wgd-auth, `/__wgd/vm/*` → mcp-vm, `/__wgd/credit` → mcp-site): **nothing to change
in the gateway** if the paths above stay the same.

---

## 2. The conversation turn (oi-kit state machine)

Operations, in order, each resumed from the persisted state:

```
receive        persists the user message (idempotent on client_action_id)
context        assembles the context (project context + memory + available tools)
inference      calls the provider (usage/cost/timing reported → usage table)
tool-call      runs the tool (remote MCP, HTTP) → result in the database
gate           ⬅ if the tool is marked "ask": pause, we stop here
resume         the user answered → injects the decision, back to inference
finalize       marks the assistant message as finalized, emits the event
```

`gate` is our home-made operation. The machine stops on it; the persisted state says
"waiting for a decision on tool_call X"; a process restart resumes
exactly there.

---

## 3. Where the gate lives (the security point)

Two levels, and they must not be confused:

1. **Authority: the MCP servers.** The `code` + `confirmed: true` of mcp-mail,
   mcp-dns, mcp-compta, site.publish stays where it is. It is server-side, on the tool's side,
   unaffected by what the model says. **Do not move this into the agent.**
2. **Convenience: the `gate` operation.** It decides nothing: it shows
   the preview, collects the yes, and passes on the decision. If it is bypassed or
   buggy, the worst case is a useless round trip — not a deleted MX record.

Consequence: the spec does not need a subtle permission system. One
boolean per tool (`ask` / `auto`) is enough, like `settings/tools` today.

---

## 4. Data model (Postgres, already in the stack)

```sql
users      (id, email, display_name, role, token_hash, created_at)
threads    (id, user_id, title, created_at, updated_at)
messages   (id, thread_id, kind, status, content, usage, created_at)
             -- kind: user | assistant | tool ; status: draft | finalized
decisions  (id, thread_id, tool_call_id, payload, answer, created_at)
             -- the row that makes the gate resumable after a restart
usage      (id, user_id, thread_id, message_id, tokens_in, tokens_out, cost, ms)
pending    (client_action_id PRIMARY KEY, response) -- idempotency, TTL 24 h
```

`token_hash`: the clear token is shown only once (at `POST /admin/users`); the
gateway receives it through `wgd sync-users` → `users.caddy`. Same model as today
(`login -> token`), so `stack/gateway` does not change.

---

## 5. Streaming

`POST /channels/web-app/messages` answers immediately (`202` + id), and the
events go out on a separate stream: `GET /threads/{id}/events` (SSE).

Event types, aligned with what the gateway and the client already expect:
`message_started`, `delta`, `tool_started`, `tool_finished`, `gate_requested`,
`gate_resolved`, `message_finalized`, `usage`.

`usage` carries the tokens/cost per message: oi-kit already reports them
(`message_usage`); this is what feeds `/__wgd/credit`.

---

## 6. What we write, what we borrow

| Building block | Source |
|---|---|
| Loop, state machine, operations, providers, usage | `oi-kit-agent`, `oi-kit-providers`, `oi-kit-context-management` (crates.io, 0.1.0-alpha.16) |
| MCP client | `rmcp` |
| HTTP, SSE | `axum` |
| Postgres | `sqlx` |
| Admin routes + extensions | to write (~250 lines) |
| `gate`, `credit-check`, `publish` | to write (3 operations, ~150 lines) |
| Chat UI | to write — **the real chunk** |

Server estimate: **600 to 900 lines of Rust**. Not the expensive part.

---

## 7. Order of implementation

**Lot 1 — the pipe (2-3 days).** `/api/health`, `/admin/users` (create/list/put),
`/session`, a thread, a message, an answer over SSE. No tools. At the end,
`wgd up` works and we talk to the model through the gateway.

**Lot 2 — the tools (3-5 days).** `rmcp` to mcp-site and mcp-mail, the
`gate` with the decision persisted, `tool_started`/`tool_finished` in the
timeline. At the end, an "add this article" works end to end.

**Lot 3 — the comfort (variable).** `settings/tools`, extension management,
per-team credit counting, resuming after a restart.

Lots 1 and 2 are enough to decide whether the switch-over is realistic.

---

## 8. What this spec does not cover

- **The UI.** It is the heaviest item: chat, previews, approval buttons,
  admin screen. Today it is IronClaw's, dressed up by `ui.js` (131
  injected lines). On switch-over day, it has to be written.
- **Long-term memory** (provided by IronClaw today): to be reinvented.
- **Scheduled routines and delivery channels**: to be reinvented.
- **Skills** (`SKILL.md`): to be reinvented.
- **Auth**: `wgd-auth` + the gateway stay as they are, but the
  `wgk_… → token` substitution must be carried over identically.

---

## 9. Risks

1. **Alpha.** `0.1.0-alpha.16`, non-standard API prefixed `_unstable`. Pin,
   vendor, and a regression test that runs on lots 1 and 2.
2. **No server provided.** oi-kit is a library: the whole HTTP surface
   is ours. That is the price of freedom, and it is costed above.
3. **The real cost is the UI**, not the engine. Until that is accepted, the
   switch-over looks cheap and is not.
4. **Nothing is urgent.** As long as IronClaw works and the credentials
   stay in the MCP servers, there is no security window closing.

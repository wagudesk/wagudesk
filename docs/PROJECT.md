# wagudesk — project documentation

State: 2026-12-10, `main` (IronClaw replaced by our own agent, wgd-agent;
production still runs the IronClaw-era stacks until each team's next
`wgd deploy`, §16).
Repo: `github.com/wagudesk/wagudesk` (private). Companion docs:
[deploy.md](deploy.md) (server procedure),
[CONTROL-PLANE.md](CONTROL-PLANE.md) (server control plane, proposal),
[AGENT.md](AGENT.md) and [AGENT-SPEC.md](AGENT-SPEC.md) (wgd-agent's
design, historical).

## Contents

1. [What and why](#1-what-and-why)
2. [Architecture](#2-architecture)
3. [Repository layout](#3-repository-layout)
4. [The customer stack](#4-the-customer-stack)
5. [Networking](#5-networking)
6. [Authentication and identity](#6-authentication-and-identity)
7. [Secrets](#7-secrets)
8. [The control plane: `wgd`](#8-the-control-plane-wgd)
9. [The customer workspace](#9-the-customer-workspace)
10. [The site theme (Hugo "atelier")](#10-the-site-theme-hugo-atelier)
11. [mcp-site](#11-mcp-site)
11a. [mcp-git (the code repositories)](#11a-mcp-git-the-code-repositories)
11b. [The assistant's persona (Wagu)](#11b-the-assistants-persona-wagu)
11c. [Code workspace](#11c-code-workspace-agentsrcvm-module-code)
11d. [Accounting](#11d-accounting-mcpcompta-module-compta)
11e. [Mail](#11e-mail-mcpmail-module-mail)
11f. [DNS](#11f-dns-mcpdns-module-dns)
    11g. [LLM credit and model](#11g-llm-credit-and-model-mcpllm-stackllm)
12. [IronClaw: what we learned (history)](#12-ironclaw-what-we-learned-history)
13. [Tests](#13-tests)
14. [Runbooks](#14-runbooks)
15. [First customer: La Goutte d'Or](#15-first-customer-la-goutte-dor)
16. [Status, known issues, next steps](#16-status-known-issues-next-steps)
17. [Decision log](#17-decision-log)

---

## 1. What and why

Small companies (a few users each, isolated from each other) get a chat
assistant that runs their web presence: "add this ring to my shop", a live
preview of the change, publication after a yes; later mail, accounting,
DNS.

- **Agent**: our own **wgd-agent** (`agent/`, Rust, axum, the oi-kit
  engine), one per team, with its own chat page (`ui/`, SvelteKit, served
  by the agent). It replaced [IronClaw](https://github.com/nearai/ironclaw)
  1.4.1 on 2026-12-10 (§12, §17).
- **LLM**: OpenRouter, one key per customer (organization) with a monthly
  spending limit (10 USD by default); model = OpenRouter preset
  `@preset/wagudesk-deepseek` (`deepseek/deepseek-v4.1-flash-1017`, provider
  only `inceptron/fp4`, no fallbacks, reasoning on); on the server, one
  preset per team (§11g). oi-kit's `openrouter` provider, streaming. §8
  `wgd llm`.
- **Customer capabilities** come from our own **MCP servers** (Rust), which
  hold the company's credentials and expose narrow tools. The agent never
  sees a customer credential, only each member's MCP bearer.
- **Customer data** (site sources, settings, encrypted secrets) lives in one
  private git repo per customer: every change is a commit (history, audit,
  revert).

## 2. Architecture

```
                         Internet (prod: *.desk.wagu.lu -> 179.237.71.173)
                                     │
        ┌────────────────────────────┴─────────────────────────────┐
        │ public edge: host Caddy, 80/443, Let's Encrypt, prod only│
        │   <id>.desk.wagu.lu      -> www/live/current (the site)  │
        │   preview-<id>.…         -> www/preview/<token> (cookie) │
        │   chat-<id>.desk.wagu.lu -> gateway  172.30.<n>.10:80    │
        │   auth.desk.wagu.lu      -> wgd-auth 172.30.250.10:8000  │
        └───────────┬──────────────────────────────────────────────┘
   local: edge (host network, 127.0.0.1:<port>) ─┐
                    ▼                             ▼
  ┌─ stack wagudesk-<id> (network 172.30.<n>.0/24) ─────────────────────┐
  │ gateway (Caddy) .10: sign-in (wgd-auth, or basic auth locally)      │
  │        │  X-Wgd-User + X-Wgd-Gateway-Key                            │
  │        ▼                                                            │
  │ agent (wgd-agent :3000: chat page, /api/v1, code workspace, memory) │
  │   │  LLM ──► OpenRouter          │ http://mcp-<name>:8000/mcp       │
  │   ▼                              ▼ (the member's bearer)            │
  │ postgres (pgvector, TLS,     mcp-site .11, mcp-compta .14,          │
  │   database `ironclaw`)       mcp-git .15 (bare repos <-> GitHub),   │
  │                              mcp-mail .16, mcp-dns .17, mcp-llm .18 │
  │ pki (one-shot: CA + certs)                                          │
  └─────────────────────────────────────────────────────────────────────┘
  wgd-auth .250 and wgd-llm .251 on each stack's network (one per server,
  compose project wagudesk-auth: 172.30.250.10 / .11)

  control plane `wgd` (operator machine): GitHub org wagudesk, gopass,
  docker compose (local) / ssh + rsync (server)
```

One **stack per customer** (its own network, database, agent, MCP
servers, bearers). The MCP servers are reachable only inside the stack.

The same, as a diagram of the public names and the shared services
(two teams shown):

```mermaid
flowchart LR
  I(["Internet"]) --> E["Public edge (host Caddy)"]
  E -- "ID.domain, preview-ID" --> W["www/live, www/preview (static files)"]
  E -- "auth.domain" --> AU["wgd-auth .250"]
  E -- "auth.domain/stripe/events" --> LL["wgd-llm .251"]
  E -- "chat-ID.domain" --> G1
  E -- "chat-ID2.domain" --> G2
  subgraph S1["stack wagudesk-ID"]
    G1["gateway .10"] --> A1["agent"] --> M1["MCP servers"]
  end
  subgraph S2["stack wagudesk-ID2"]
    G2["gateway .10"] --> A2["agent"] --> M2["MCP servers"]
  end
  G1 & G2 -. "forward_auth /verify" .-> AU
  M1 & M2 -. "mcp-llm: credit, model" .-> LL
```

## 3. Repository layout

| Path | What |
|---|---|
| `wagudesk.toml` | control plane config (GitHub org, LLM, ports, gopass prefix, public domain, deploy target). No secrets: gopass paths only |
| `flake.nix` | devShell: Rust, Hugo, sops, age, gh, git, jq, curl, psql, rsync, openssh, docker-compose |
| `Cargo.toml`, `Cargo.lock` | the Rust workspace (cp, agent, stack/auth, stack/llm, mcp/*, lib/secrets): one lock, one `target/` |
| `lib/secrets/` | `wgd-secrets`: what looks like a secret (API keys, PEM, IBAN, passwords in key = value), shared by the agent's memory tools and mcp-git's personal repositories (docs/MEMORY.md M8) |
| `build/` | `Dockerfile` and its `.dockerignore`, GENERATED by `wgd images gen` from `stack/shards.toml` (which binary in which image) |
| `cp/` | `wgd`, the control plane CLI (Rust): `main.rs` commands, `remote.rs` server/SSH/edge, `agent.rs` wgd-agent's files, `auth.rs` wgd-auth, `llm.rs` OpenRouter/wgd-llm, `backup.rs`, `otel.rs`, `mail.rs`, `dns.rs`, `gh.rs` GitHub API, `team.rs` members and BYOK, `team_ops.rs` a team's operations, state, backups and deletion, `team_llm.rs` the team's own AI providers and `providers.rs` their presets (`endpoint_check.rs` the checks), `gh_sync.rs` members' access to the team repo, `gh_app.rs` the team's own GitHub (wagudesk's App), `serve.rs` wgd-cp API (`serve_ops.rs`: operations, state, backups, delete), `server.rs` server install, `shards.rs` stack/shards.toml → build/Dockerfile and stack/images.yml (`wgd images gen`), `release.rs` `wgd release` (wgd-cp, wgd-auth, the teams, checked; `--server`: the CI runner's release on the server), `ci.rs` `wgd ci` (the CI runner on the server), `util.rs` processes/gopass/files |
| `agent/` | `wgd-agent`, the team's agent server (Rust, axum, oi-kit, rmcp): API, runs, MCP client and gate (`tools.rs`), memory (`memory.rs`), code workspace (`src/vm/`, `vm-web/`) + Dockerfile (builds `ui/` too) |
| `ui/` | the chat page (SvelteKit, Svelte 5, static), served by the agent; `static/brand/` icons and manifest |
| `mcp/site/` | `mcp-site` MCP server (Rust, rmcp): proposals, previews, publication, the check of every workspace commit, `image_read` + Dockerfile (musl build; runtime alpine + Hugo 0.170) |
| `mcp/git/` | `mcp-git`: the code repositories (bare clones mirrored on GitHub), their tools, git over HTTP, internal API + Dockerfile (alpine + git, hooks) |
| `mcp/compta/` | `mcp-compta`: accounting, Dolibarr (§11d) |
| `mcp/mail/` | `mcp-mail`: the team's mailboxes, IMAP/SMTP (§11e) |
| `mcp/dns/` | `mcp-dns`: the team's DNS zones, Infomaniak API (§11f) |
| `mcp/llm/` | `mcp-llm`: the team's LLM credit and model (§11g) |
| `stack/compose.yml` | one customer's stack |
| `stack/persona/` | the assistant's persona: `base.md`, `capabilities*.md`, `invariants.md` (§11b) |
| `stack/skills/` | wagudesk's common skills, `<name>/SKILL.md`, read-only, for every team (in the agent's image, §11b) |
| `ui/auth/` | wgd-auth's pages (SvelteKit, the chat's Nord look: `ui/src/app.css`, `#lib/*`, `ui/static/brand`) |
| `stack/pki/init.sh` | one-shot CA + server certs (`postgres`, `mcp-site`) |
| `stack/gateway/` | login gateway: Caddyfile (stock `caddy:2-alpine`), `default/users.caddy` (no users) |
| `stack/auth/` | `wgd-auth`, the central sign-in, superadmin and team pages (§6, §11g) + its compose file |
| `stack/llm/` | `wgd-llm`, the central LLM credit service, Stripe (§11g) |
| `stack/backup/` | backup and restore scripts, tools image, systemd unit and timer (§8) |
| `stack/edge/Caddyfile` | local entry 127.0.0.1:$PORT -> gateway |
| `stack/edge-prod/compose.yml` | public edge as a container (`wagudesk-edge`), when the server has no Caddy of its own (`host_caddy` empty) |
| `template/workspace/` | customer workspace template (pushed to `wagudesk/workspace-template`) |
| `tests/` | integration tests (shell and Node, run in throwaway containers on a stack network or self-contained) |
| `docs/` | this file, deploy.md, CONTROL-PLANE.md (proposal), AGENT.md and AGENT-SPEC.md (wgd-agent's design, historical) |
| `README.md`, `TODO.md` | overview; to-do list (French) |
| `.data/` (gitignored) | local state: `customers/<id>/` (ws clone, customer.env, gateway/, mcp/, agent/, persona/, repos/, www/, work/, `deployed` marker), `staging/`, `template-sync/` |

GitHub org `wagudesk` (all private): `wagudesk` (this repo),
`workspace-template` (template repo), `ws-<customer>` (one per customer).

## 4. The customer stack

`stack/compose.yml`, project `wagudesk-<id>`, env from
`.data/customers/<id>/customer.env` (+ `LLM_API_KEY`: the customer's key, from gopass locally, `secrets.env`
on the server; `LLM_BASE_URL`, `LLM_MODEL`, `VISION_MODEL` from
`wagudesk.toml [llm]`, not from the portable env, so a change there reaches
every customer at its next `up`/`deploy`). All long-running services `restart:
unless-stopped`.

| Service | Image / build | Role | Address |
|---|---|---|---|
| `pki` | alpine 3.20 | one-shot: CA, `postgres` and `mcp-site` certs, `bundle.pem` (system roots + CA) in volume `pki`; CA key deleted after signing | — |
| `postgres` | `pgvector/pgvector:pg16` | the agent's storage (schema `wgd_agent`), TLS with the stack CA cert. Database and role are still **named `ironclaw`** on purpose (from before wgd-agent; renaming = a new volume and new dumps) | stack network |
| `agent` | `agent/` (+ `ui/`) | wgd-agent: the chat page, its API, the MCP client, the code workspace, the memory (`:3000`) | stack network (no fixed address) |
| `mcp-site` | `mcp/site` | site tools, bearer per user | `.11:8000` |
| `mcp-compta` | `mcp/compta` | accounting (§11d) | `.14:8000` |
| `mcp-git` | `mcp/git` | code repositories (§11a) | `.15:8000` |
| `mcp-mail` | `mcp/mail` | mail (§11e) | `.16:8000` |
| `mcp-dns` | `mcp/dns` | DNS (§11f) | `.17:8000` |
| `mcp-llm` | `mcp/llm` | LLM credit and model (§11g) | `.18:8000` |
| `gateway` | `caddy:2-alpine` + `stack/gateway/Caddyfile` | sign-in, then everything to the agent with the user's login (§6) | `.10:80` |
| `edge` | `caddy:2-alpine`, host network | local entry `127.0.0.1:$PORT` | host |

Volumes: `pg`, `attach` (chat images the agent saves for `image_read`, and the files users attach, §4;
read-only in mcp-site), `pki`. Bind mounts: the repositories (`REPOS_DIR`
-> `/repos` in mcp-git; the former workspace clone `WORKSPACE_DIR`
read-only as its seed), gateway dir (`/etc/caddy/customer`), MCP users dir
(`MCP_DIR` -> `/etc/wgd`), the agent's files (`AGENT_DIR` ->
`/etc/wgd-agent`) and persona (`PERSONA_DIR` -> `/etc/wgd/persona`).
Directories, not files, are mounted where wgd replaces files atomically.

```mermaid
flowchart LR
  ED["edge (local) / public edge"] --> GW["gateway .10"]
  GW -- "X-Wgd-User + gateway key" --> AG["agent :3000"]
  AG --> PG[("postgres (TLS)")]
  AG -- "member's bearer" --> MS["mcp-site .11, mcp-compta .14, mcp-git .15, mcp-mail .16, mcp-dns .17, mcp-llm .18"]
  VR["vm-runner (module runner)"] -- "WebSocket /vm/runner" --> AG
  PKI["pki (one-shot)"] -. "certs, volume pki" .-> PG
  PKI -. "certs" .-> MS
  AG --- AT[("volume attach")]
  AT -. "read-only (mcp-site)" .- MS
  MS --- RP[("bind: repos, MCP users dir")]
```

*Network `172.30.<n>.0/24`; the agent, Postgres and vm-runner by name
only. Of this stack, the edge reaches only the gateway.*

### Agent container (`agent/`)

The design and its API are in [AGENT.md](AGENT.md) (historical: written
before the switch; the code is the reference).

- **Image** (shard `agent` of `build/Dockerfile`, generated from
  `stack/shards.toml`; parts `chat-ui`, `skills`, `vm`): the chat page
  built with bun (`UI_BASE=""`: at the root; `AGENT_UI_DIR=/srv/ui`), the
  server (musl), the code workspace's files (§11c, `AGENT_VM_DIR=/srv/vm`),
  wagudesk's common skills (§11b, `stack/skills/`,
  `AGENT_SKILLS_DIR=/srv/skills`). Downloads sha256-pinned; built on
  the operator's machine (`wgd deploy`), shipped to the server.
- **Engine**: oi-kit (`oi-kit-agent`, `oi-kit-providers`, pinned
  `=0.1.0-alpha.16`): a state machine whose effects are saved; the
  `openrouter` provider, streaming. `LLM_BASE_URL`, `LLM_MODEL`,
  `LLM_API_KEY`, `LLM_VISION` (1: the model sees images), `LLM_OWN` (1:
  the team's own endpoint, `wgd byok set-endpoint`: no cost counted, tokens
  only; `GET /api/v1/me` gives `llm: {host, own}`, the chat shows « IA »
  and the host in the sidebar; [SELF-HOSTING.md](SELF-HOSTING.md)). A
  team on its own providers (`AGENT_LLM_PROVIDERS`, `AGENT_LLM_USAGE`,
  `LLM_KEY_<ID>`; `agent/src/providers.rs`): one client per provider, the
  usages routed (chat, tasks list, fallback, dictation, images), no cost
  counted, `me.llm` adds `team`, `provider`, `kind`, `model`
  ([developers/llm-providers.md](developers/llm-providers.md)).
- **Identity**: the gateway only. It sends `X-Wgd-User` (the login) and
  `X-Wgd-Gateway-Key` (`AGENT_GATEWAY_KEY`, ≥ 32 chars, gopass
  `<id>/agent-gateway-key`, made once by wgd). Members (login, email,
  name, role, MCP bearer) from `members.json` (`AGENT_MEMBERS`, written by
  `wgd sync-users` / `connect-mcp` / `up` / `deploy`, 0600, re-read when it
  changes). No per-user token.
- **Storage**: the stack's Postgres (`DATABASE_URL`, `sslmode=require`),
  schema `wgd_agent`: threads and messages as oi-kit produces them.
- **API errors**: every error under `/api/` is `{"error": "<French>"}`;
  axum's shape rejections (broken JSON 400, a missing or mistyped field
  422, not JSON 415, too big 413) are rewritten so by one layer
  (`agent/src/api_errors.rs`, issue #54), status kept.
- **API** (`/api/v1`): `me` (with `issues_repo`), threads, messages
  (idempotent client ids), the run's SSE stream (a message sent during a
  run waits for its next step), gates, cancel, images, files (vm_get's
  downloads too), `permissions` (GET for all, PUT for admins), `tasks`
  and `events` (below), `memory` (the page « Mémoire », §11b:
  `{me|team}/files`, `/file?path=`, `/log?path=`, `POST /revert {commit}`,
  `proposals`, `POST proposals/{login}/{accept|reject} {expect}`: the
  head shown, 409 if it moved), `journal` (the sensitive actions,
  below); `/health`.
  Unknown paths serve the chat page.
- **Tasks** (`tasks.rs`, docs/BACKGROUND.md lot 1): each run of a thread
  has its row in `wgd_agent.runs` (trigger, status, reason, calls, tokens,
  cost); the thread keeps its kind, last status and summary. A run with
  messages sent meanwhile stays one run (one row). `/api/v1/tasks` lists
  the member's (waiting first, with their gates); `/api/v1/events` (SSE,
  per member): `tasks` (the list), then `task` (status, current tool,
  counts) and `gate` (waiting for them); the page shows « Tâches » with a
  badge. At start, runs cut by a restart become `interrupted` and are
  resumed once (trigger `resume`, said in the thread; a call cut in flight
  gets an « interrompu » result). Limits: `AGENT_MAX_TURNS` (40),
  `AGENT_MAX_RUNS_BACKGROUND` (2 at once, others `queued`),
  `AGENT_MAX_RUNS_CHAT` (0: none); no price cap (D4).
- **Scheduled tasks** (`schedule.rs`, docs/BACKGROUND.md §5, MEMORY.md lot
  6): `tasks/<name>.md` in the team's memory (an admin's, or a member's
  proposal; `owner:` = on whose behalf it runs) or in a member's own
  (theirs). Header between `---` lines: `schedule` (cron, 5 fields, one
  minute only: at most hourly), `owner` (team), `title`, `enabled`,
  `max_turns` (1-200), `model` (one of the team's models, §11g); the body = the instructions. Checked on every
  memory write (a definition that does not run is refused). A loop every
  20 s reads them from the memory's snapshots and starts, for each
  matching minute of the team's time (`AGENT_TZ`, default
  Europe/Zurich), a thread of kind `scheduled` for the owner, once per
  (task, minute) (`wgd_agent.schedule_runs`; a minute missed while down is
  not caught up). The prompt lists them (« Tes tâches planifiées »: next
  run). `GET /api/v1/schedules`, `POST /api/v1/schedules/run` (« Lancer
  maintenant »: the owner, or an admin for the team's), `POST
  /api/v1/schedules/enabled` (one's own; the team's: an admin); the page
  « Tâches » shows them (« Planifiées »: the next and last runs in the
  team's time, or in the task's own zone, named, never the browser's,
  #43; an unknown task is 404 for every action). The runs of a team task: its
  owner and the admins see the last one (M4), the thread opens for the
  owner only. `scripts/` is kept, not run (needs the server VM, lot 4).
  The same loop deletes the threads of a login gone from the members for
  `AGENT_DEPARTED_DAYS` (30; `wgd_agent.departed`, M6).
- **Tools** (`tools.rs`, `AGENT_TOOLS` = `tools.json` from wgd): the
  stack's MCP servers by name (`http://mcp-<name>:8000/mcp`: site, git,
  and compta, mail, dns by module, llm with OpenRouter), each call with
  the speaking member's bearer; tools named `<server>__<tool>`. Its own
  servers `agent` (`/mcp/agent`, built-in tools, below), `code`
  (`/mcp/vm`, §11c) and `memory` (`/mcp/memory`, §11b; `/mcp/memory-ro`,
  the reads only, for future sub-agents: `Source::set_for(owner, false)`,
  which also keeps only mcp-git's reads and no code workspace),
  on loopback with the same bearer. **Gate**: some calls wait for the user's yes in the
  page; kept across a restart. The servers keep the authority (roles,
  two-call codes). Just before each call runs, its tool call id is
  recorded with the run's thread (`tools::Calls`, `Source::decorate`):
  the own servers learn which thread a call comes from (vm_get files its
  result there, the memory's commits name it).
- **Journal of sensitive actions** (`journal.rs`, docs/BACKLOG.md 10,
  table `wgd_agent.journal`, one row per (thread, tool call)): « who
  asked, who approved, what happened » for the site's publications,
  mail sends, DNS changes, accounting writes, the team's model and
  credit, and web requests other than GET. A call is journaled when it
  matches a rule of `DEFAULT_ASK` (the confirming call of the two-call
  tools) or `http_fetch+method!=GET`, whatever the team's rules: a call
  the team stopped asking for is journaled « sans confirmation ». The
  memory's changes are not (their own history). A mail draft
  (`mail_draft`) is journaled too (decided 2026-12-12): « Brouillon de
  mail », no gate (nothing is sent), « exécuté » once the server says
  `Draft saved in` (its first line only: the next ones are the
  message's preview), the same masking (recipients, subject, mailbox,
  never the body). The reminders' drafts of backlog 04 (`dunning.rs`,
  without the model) are journaled by the pass itself (`journal::start`
  / `end`, call id `relance:<invoice>:<reminder>`): « Brouillon de
  relance », requester the task's owner, origin « tâche planifiée »,
  reference the invoice; a draft maybe saved (`draft_unsure`) is
  « résultat inconnu ». Hooked at the central
  points, not per tool: the gate's answer (`api::gate`: refused, or
  approved by whom; `close_gates`: refused, the member wrote instead),
  the call itself (`Source::decorate`: running, then the outcome), the
  run's end (`Run::finish`) and the start (`journal::recover`): a call
  still running, or approved and never run, becomes « résultat
  inconnu ». Outcome (`journal::outcome`): an MCP error or `isError`:
  « échoué »; no answer (timeout, connection lost, cut): « résultat
  inconnu », never a success; an answer starting with the tool's known
  success words (`Sent from`, `Added:`, `published `, `draft invoice
  created`…): « exécuté »; one that says nothing was done (a stale
  code: `Not sent…`, the change shown again): « échoué »; any other
  answer: « résultat inconnu ». Kept: the requester (the thread's
  owner), the approver, the origin (conversation, scheduled task,
  sub-agent), the action, a target and a reference built from a short
  list of each tool's arguments (recipients and subject, never a mail's
  body, a code or a payload; a web request's host only), the result's
  first line; anything that looks like a secret (`wgd_secrets`) masked.
  Kept 365 days (the hourly purge), also after the thread is deleted or
  the member gone. `GET /api/v1/journal?kind=&state=&person=&from=&to=&before=&limit=`:
  an admin reads the team's; a member the actions that concern her
  (`journal::SEES`, decided 2026-12-12): those she asked for or approved;
  those done in her own threads (her conversations, her tasks' runs,
  their sub-agents; a participant's, in a thread she shared); those done
  in a thread shared with her, read or take part, the owner's and the
  other participants' (and in its sub-agents), only while it is shared
  (taken back, left, or she leaves the team: gone from her journal, hers
  stay); those done by a team scheduled task she is in charge of now
  (its `owner:` in the team's memory), in all its runs, also those run
  as a former owner. Never what another member did in her own private
  conversations or her own tasks (`me:`). The conversation is linked
  for who may open it (its owner, its invitees while shared). `GET
  /api/v1/journal.csv` (same filters but `limit`, same rules): the
  10 000 newest as a file, UTF-8 with a BOM, `;` (a French
  spreadsheet's), French headers, dates in the team's zone, every cell
  quoted, a cell starting with `=` `+` `-` `@` (or a tab, a CR) prefixed
  with `'` (no formula runs in a spreadsheet). Kept 365 days, unchanged. The requester is the member
  the run was for (a participant of a shared thread, below). The page:
  « Activité » › « Journal » (filters by type, state, person for admins,
  dates; kept in the address; the person filter also for a member who
  sees others' actions), « Exporter (CSV) » with the page's filters,
  linked from « Confirmations ».
- **Pull requests on GitHub** (`github.rs`, docs/BACKLOG.md 13, table
  `wgd_agent.github_repos`): a branch of one of the team's repositories
  that mcp-git mirrors on github.com becomes a **draft** pull request into
  the repository's default branch, after the user's yes; then its link
  and its checks. Repositories: mcp-git's `/internal/repos` (name, GitHub
  `owner/name` from the remote URL, default branch, protected ones),
  those on GitHub listed on the page « Pull requests » (`/github`, in the
  sidebar when set up); an admin authorises or withdraws each one (the
  GitHub name is kept: mcp-git pointing the repository elsewhere since
  makes it unauthorised again). Tools (built-in server `agent`):
  `github_pr_status(repo?, branch?)` (reads: the authorised repositories;
  a branch's pull request and checks; without one, what it would propose:
  base, files, commits) and `github_pr_open(repo, branch, title, body?)`
  (tools.rs ALWAYS_ASK: always asks; journaled « Ouverture d'une pull
  request », kind `github`). Rules: the head is never the default branch
  nor a protected one, and must exist in mcp-git; nothing is pushed by
  the agent (mcp-git mirrors the branches) and nothing is merged here
  (only a team that develops merges, below); opening again finds the one already open from that branch (GitHub
  `GET /repos/o/r/pulls?head=o:branch`), never a duplicate; GitHub
  refusing a draft (the repository's plan) is a refusal, never a ready
  pull request instead. The gate shows a preview from the server
  (`PrPreview.svelte`: repository, `head → base`, files, commits, the
  pull request already open), not the model's words; then a card
  (`PullRequest.svelte`: link, draft, checks, « Actualiser »). Checks: the
  head commit's check runs and commit statuses, each « en attente »
  (queued, requested, waiting), « en cours », « réussi » (success,
  neutral, skipped), « échoué » (failure, cancelled, timed out, action
  required, error); none at all: « aucun test » (GitHub's combined status
  says « pending » with no status: not taken as a test waiting); overall:
  one failure fails, else one running, else one waiting. API: `GET
  /api/v1/github` (repositories, authorised, `editable` for admins), `PUT`
  and `DELETE /api/v1/github/repos/{name}` (admins), `GET
  /api/v1/github/pr?repo&branch` (the preview and the card). The token:
  `AGENT_GITHUB_TOKEN_FILE` (compose: `/etc/wgd-agent/github.token`, the
  team's AGENT_DIR on the server: `customers/<id>/agent/github.token`);
  no file, or an empty one: no tools, no page, `me.github` false. The
  file is looked at on each use, not only at start: written later, the
  feature turns on without a restart; removed, it turns off. Read on each
  call (renewed in place), sent to GitHub only, masked in any error text,
  never in a tool's answer or the model's context; `AGENT_GITHUB_API`
  (default `https://api.github.com`; the tests' fake GitHub). Rights it
  needs on those repositories: Pull requests read and write, Checks read,
  Commit statuses read (Metadata read). **Who writes it**: wgd-cp, from
  wagudesk's GitHub App (`cp/src/gh_app.rs` `renew_agent`, with mcp-git's
  token: every 50 min, at deploy, on each change, `wgd github <id>
  token`): an installation token for the team's repositories on its own
  GitHub, with exactly those permissions, only when the installation has
  been granted them; otherwise no file and wgd-cp says which are missing
  (stderr, `wgd github <id> token`, the team page's `github_app.pr`).
  Teams on deploy keys (no App installation): no token, no pull
  requests. **What the operator must do on GitHub** (once): add Pull
  requests: Read and write, Checks: Read-only, Commit statuses: Read-only
  to the App's repository permissions; then each team's org or account
  accepts the new permissions on its installation (docs/CONTROL-PLANE.md
  §11).
- **wagudesk released from the chat** (`release_tool.rs`,
  docs/developers/self-development.md Lot 4): tools (built-in server
  `agent`) `wagudesk_release(commit)` and `wagudesk_release_status(commit?)`,
  listed only when `AGENT_DEVELOP=on` (customer.toml `[agent] develop`),
  the GitHub access is on (the token file above) and the member's e-mail
  is a wagudesk superadmin (`AGENT_SUPERADMINS`); each call checks the
  three again (a member who is not: refused; the page's API: 403).
  Repository: `AGENT_RELEASE_REPO` (default `wagudesk/wagudesk`).
  `wagudesk_release` always asks (tools.rs ALWAYS_ASK), is a parent's
  only (not a sub-agent's), and is journaled « Mise en production »
  (kind `github`, the commit as reference). Its gate shows the server's
  preview (`GET /api/v1/release/preview?commit`, `ReleasePreview.svelte`):
  the commit (short SHA, first line, author), whether it is on `main`
  (`GET /compare/<commit>...main`: ahead or identical), its checks (check
  runs and statuses; the workflow's own job `release` left out, so a failed
  release does not block the next; all green required, none at all is not
  green), the commit in production and the commits since (newest first,
  20 shown; « retour en arrière » when the commit is older), what is
  deployed. **The commit in production**: the input of the newest
  successful run of `release.yml`, read from its run name `release <sha>`
  (`display_title`); releases made with `wgd release` from the operator's
  machine are not seen (then: « inconnu »). At run time: on `main` and
  green checked again, then `POST
  /repos/{repo}/actions/workflows/release.yml/dispatches {ref: "main",
  inputs: {commit}}` (the token needs Actions: write: `cp/src/gh_app.rs`
  for teams with `[agent] develop`); the run is found by its name, created
  after the dispatch. The card (`ReleaseRun.svelte`, `GET
  /api/v1/release/run?commit`, « Actualiser »): en file d'attente, en
  cours (the step running), réussie, échouée or annulée (the step that
  failed), link to the run. The workflow and the release on the server:
  `wgd release --server` (§ wgd commands).
- **Merging a pull request from the chat** (`merge.rs`,
  docs/developers/self-development.md Lot 3): only for a team that
  develops, `customer.toml` `[agent] develop = true` (off by default, set
  by the operator only, not a module of the team page; wgd passes
  `AGENT_DEVELOP=on`, `me.develop`). Tool `github_pr_merge(repo, number,
  sha)` (built-in server `agent`, listed only with develop and the
  GitHub token, never a sub-agent's; tools.rs ALWAYS_ASK; journaled
  « Merge d'une pull request », kind `github`). `sha` is the full head
  commit `github_pr_status` gives (« Head commit: »): it is part of the
  call the person approves. The gate shows the server's preview
  (`MergePreview.svelte`, `GET /api/v1/github/merge?repo&number`:
  repository, title, `head → base`, files, commits, checks, the exact
  head commit, why it would be refused, the named `sha` compared with
  GitHub's head). Refused, after the yes too, unless: the member is an admin of the team
  and a wagudesk superadmin; the repository is authorised for pull requests; the
  pull request is open, into the default branch, from a branch of the
  same repository that is not protected; its head is still `sha`; every
  check run and commit status passed (none failing or pending; none at
  all refused); GitHub says it is mergeable. A draft is marked ready
  first (GraphQL `markPullRequestReadyForReview`; refused, nothing
  merged, if GitHub says no). Then a squash merge (`PUT
  /repos/o/r/pulls/<n>/merge` with `sha`) and the head branch deleted
  (`DELETE /repos/o/r/git/refs/heads/<branch>`; a refusal is said, the
  merge stays). A refusal's first line is French (the card, the
  journal), the detail for the model follows. The token: for a team that
  develops, wgd-cp requires and asks for Contents: write and Actions:
  write on top (`gh_app.rs` `DEVELOP_PERMISSIONS`; missing: no token,
  reported as above); other teams unchanged.
- **Interactive browser** (`browser.rs`, docs/BACKLOG.md 12, module
  `browser`): a browser **without JavaScript** inside wgd-agent (no
  Chromium): a page is fetched like `http_fetch` (the egress policy:
  public addresses only, redirects checked again, addresses pinned) with
  a cookie jar of its own, and read as text with numbered links (`[#n]`)
  and its forms. Only the sites of `AGENT_BROWSER_SITES` (customer.toml
  `[modules] browser = true` and `[browser] sites = ["portail.example.ch",
  "*.example.ch"]`, written by wgd; empty: off, no tools, no page,
  `me.browser` false), every redirect included. Its own MCP server
  `browser` (`/mcp/browser`, not for sub-agents): `browser_open(url? |
  link?, offset?)` (GET only; neither: the page again),
  `browser_handover(reason)` (the person gets the control, the assistant
  ends its answer), `browser_close()`. No tool sends a form. One session
  per member and conversation, in memory only (each team has its own
  wgd-agent: no cookie or file shared between teams); 20 sessions at
  most per team; deleted after 30 min without an action or 4 h after it
  opened (`AGENT_BROWSER_IDLE`, `AGENT_BROWSER_MAX`, seconds: tests), on
  « Fermer », or at a restart; the rule is shown in the page. While the
  person has the control, the assistant's browser calls are refused. The
  person (card « Navigateur » under the conversation's last browser call,
  `BrowserCard.svelte`, and its window) sees the page, takes or gives
  back the control (giving back sends « J'ai rendu la main… » to the
  assistant), follows links, opens an address, and sends a form after a
  « Envoyer ce formulaire à … ? » step (it lists what leaves: a radio or
  a box only when chosen; password masked; the server wants
  `confirmed`); a payment form (card number, CVC, IBAN) or a file upload
  is refused, and so is a sign-in form (a password field) whose action is
  plain `http://` (not this machine); another form to `http://` is sent
  with a warning in that step. What she types goes to the site only: never logged, kept,
  shown to the assistant (it never sees a field's value, nor a hidden
  one) or journaled; the sending is journaled (kind `web`, « Envoi d'un
  formulaire (navigateur) », target `POST <host>[ · connexion]`, asked and
  approved by her, the HTTP status). API: `GET`, `DELETE
  /api/v1/browser/{thread}` (my session there; the thread must be one I
  may open), `POST …/control {take}`, `POST …/open {url | link}` and `POST
  …/submit {form, values, button?, v?, confirmed}` (the person, with the
  control; `values`: name → value, a radio group's one value, or the
  list of the boxes checked for a group of check boxes; a name left out:
  the page's own state with `v: 2`, the window since #49; without `v`, an
  older window, a box left out is not checked). Each form says `plain` (its action is plain
  http).
- **Procedures in several steps** (`procedure.rs`, docs/BACKLOG.md 06,
  table `wgd_agent.procedures`: one row per thread of kind `procedure`,
  its status, step, input, invoice, message, digest, mcp-mail code, open
  confirmation and each step's history). One fixed procedure, « relance
  d'une facture »: check the overdue invoice (mcp-compta
  `compta_overdue_invoices` with its id), prepare the mail (the templates
  filled in with the exact figures, then mcp-mail's `mail_send` without
  code: its preview and code, nothing sent), ask the authorization (a
  gate on `mail__mail_send` with the exact arguments and the code, saved
  in the thread: the usual confirmation card, the usual `POST
  /api/v1/threads/{t}/gates/{call}`), send (the invoice read again just
  before; `sending` saved first), record (the journal of sensitive
  actions: « Envoi d'un mail », detail « procédure de relance, facture
  … »; the thread; a notification). Started by the built-in tool
  `procedure_start(invoice, mailbox, subject?, body?)` (server `agent`,
  not a sub-agent's): a new thread, owned by the member, each pass a run
  of `wgd_agent.runs` (pool « background »), never the model (no
  credit). The confirmation holds for one content: the digest of the
  message (mailbox, recipient, subject, text) and of the invoice's
  figures, plus mcp-mail's code; the message edited (`POST
  /api/v1/procedures/{t}/message` {subject, body}, its owner only, while
  it waits) or the invoice changed before the send: the old confirmation
  is closed (404 on its answer, « refusé » in the journal) and a new one
  asked. A refusal stops it, nothing sent. Paid meanwhile: stopped. A
  send without a sure answer (cut, timed out, not understood) is
  `uncertain`, said and never retried; a restart while sending: the
  same. A restart while it waits: it still waits; before the send: it
  starts again from the check. Writing in its thread: 409. `GET
  /api/v1/procedures/{t}` (who may open the thread): steps, status,
  message, `editable`. Page: the steps' card at the top of its thread
  (`Procedure.svelte`, « Modifier le message »), no composer; a link
  under the conversation that started it. **On per team**:
  customer.toml `[modules] procedures = true` (needs `mail` and
  `compta`); wgd-cp then writes `"procedures": true` in tools.json
  (AGENT_TOOLS); absent, the tool is not listed and refuses.
- **Telegram** (`telegram.rs`, docs/BACKLOG.md 07; tables
  `wgd_agent.telegram_links`: login, Telegram user, its conversation,
  `notify`, `full_text`; `telegram_codes`: one hashed code per login;
  `telegram_state`: the next update): a team's module, off by default
  (`customer.toml [modules] telegram`, then the bot's token: `wgd
  team-secret <id> set telegram` or the team page's « Secrets »; wgd
  gives `TELEGRAM_BOT_TOKEN` to compose only with the module on, compose
  passes it as `AGENT_TELEGRAM_TOKEN`; empty: no Telegram, `GET
  /api/v1/telegram` says `on: false`, `GET /api/v1/me` `telegram: false`
  and the Notifications page does not ask). **Long polling** (`getUpdates`),
  outgoing only: no route opened on the gateway (it signs every request
  in through wgd-auth), no public webhook; one agent per bot. The token is
  only in the URLs to Telegram, never logged nor shown to the model.
  Linking: the member makes a one-time code in Activité → Notifications →
  « Telegram » (10 min, hashed, `POST /api/v1/telegram/code`, with the
  `https://t.me/<bot>?start=<code>` link) and sends `/start <code>` to
  the bot; 5 wrong codes per Telegram account per 10 min; one account per
  member and the reverse. Unlinked (never, `DELETE /api/v1/telegram`,
  `/delier`, member gone): the bot says how to link, nothing else. Linked,
  private chats only: a message runs in her « Telegram » conversation
  with her rights; the answer comes back as a link, its text only with
  `full_text` (`PUT /api/v1/telegram {text}`, off by default); a gate is
  never answered from Telegram (the link to confirm in wagudesk; a
  message while it waits does not refuse it); `/taches` (states, titles,
  links), `/nouveau`, `/delier`. Notifications (notify.rs `tell`): as a
  push (title, state, link, never the outcome), `notify` on by default,
  `PUT /api/v1/telegram {notify}`. `AGENT_TELEGRAM_API` (default
  `https://api.telegram.org`; the tests' fake one), `AGENT_PUBLIC_URL`
  (the links; compose: `https://chat-<id>.<domain>`).
- **Accès API: personal tokens** (`tokens.rs`, docs/BACKLOG.md 19,
  GitHub #21; module `api`, customer.toml `[modules] api = true`, wgd
  sets `AGENT_API_TOKENS=on`; off by default: none made, none accepted,
  `me.api_tokens` false). A member drives **her own** conversations from
  a terminal, a script or an editor. Page « Accès API » (`/acces-api`):
  make a token (a name, 7, 30 or 90 days; 90 at most, 10 live per
  member), shown **once**; list (name, last 4 characters, made, expires,
  last used, state); revoke. API (signed in on the page only; a token
  never manages tokens): `GET /api/v1/tokens`, `POST /api/v1/tokens`
  `{name, days}` (201, the token), `DELETE /api/v1/tokens/{id}` (hers
  only). Table `wgd_agent.api_tokens`: id, login, name, **sha256** (never
  the token), hint, created, expires, last used (once a minute at most),
  revoked (by her, or `départ`). Token `wgdp_` + 64 hex (32 random bytes;
  `wgd_secrets` masks it). **Use**: `Authorization: Bearer wgdp_…` to
  `https://chat-<id>…/api/v1/…`; the gateway lets it through without the
  sign-in (`@api_token`: path `/api/v1/*` and that exact shape), adds its
  key, drops `X-Wgd-User`, `X-Wgd-Token` and cookies; the agent's layer
  (`tokens::guard`, on every route) checks the key, the module, the
  **scope**, then the hash (live, not expired), and the member still in
  `members.json` (gone: 403 and her tokens revoked, also every 30 s);
  then the request goes on as `X-Wgd-User: <her login>` (any claimed one
  replaced) through the page's own handlers: the same rights, the same
  404 for what she may not open. Scope (`tokens::SCOPE`): `GET /me`,
  `GET /threads`, `PUT|GET /threads/{id}`, `POST /threads/{id}/messages`,
  `GET /threads/{id}/events` (SSE), `POST /threads/{id}/gates/{call}`,
  `POST /threads/{id}/cancel`, `GET /tasks`, `GET /events`; anything
  else 403 (tokens, journal, connectors, permissions, memory, shares,
  files, deletion, search: the pages), **for an admin too**. Journal
  (kind `api`, origin `page`, no thread): « Création d'un jeton d'accès
  API », « Révocation… » (approver: who did it; « automatique » for a
  member gone); a confirmation given with a token is journaled as hers.
  Terminal client: `scripts/wgd-chat` (bash, curl, jq; `WGD_URL`,
  `WGD_TOKEN`; the token read by curl from a pipe, never on a command
  line): `me`, `threads`, `tasks`, `new`, `send [-t ID] TEXTE` (the
  answer as it comes: SSE, then what came before the stream opened),
  `show ID`, `follow ID`, `answer ID APPEL oui|non`, `stop ID`; exit 3
  when a confirmation waits. **Editors (IDE)**: what works already and
  what is missing, docs/BACKLOG.md 19 « Intégration IDE ».
- **Devices, MQTT** (`mqtt.rs`, docs/BACKLOG.md 23; table
  `wgd_agent.mqtt_log`: one line per minute, topic, task and outcome,
  with a count and a cut sample, 30 days): a team's module, off by
  default (`customer.toml [modules] mqtt` and `[mqtt] url =
  "mqtts://broker:8883"`, `username`, `topics = ["capteurs/porte",
  "capteurs/+/temp"]`, by hand; the password: `wgd team-secret <id> set
  mqtt` or the team page's « Secrets », gopass `<id>/mqtt-password`). wgd
  gives `AGENT_MQTT_URL`, `AGENT_MQTT_USERNAME`, `AGENT_MQTT_TOPICS`
  (customer.env) and `MQTT_PASSWORD` (secrets.env → `AGENT_MQTT_PASSWORD`)
  only with the module on; empty: no MQTT, `GET /api/v1/mqtt` says `on:
  false`. **Read only**: MQTT 3.1.1, CONNECT, SUBSCRIBE (QoS 0, a clean
  session), PINGREQ; no PUBLISH is ever built. `mqtt://` only to this
  machine or the stack's network, else `mqtts://` (TLS, the system's
  roots). A task listens with `event: mqtt:<topic>` (a topic or filter
  within the listed ones, checked at the write; no `schedule`/`at`),
  `action: notify` (default: no model, its body filled with {sujet},
  {message}, {heure} is the owner's notification) or `action:
  assistant` (a run with the owner's rights; the message, cut to 200
  characters, backticks neutralised, quoted between `<message-appareil>`
  tags as data never to obey), `payload: a|b` (the contents expected).
  Unexpected (topic not listed, binary, over 1 KiB, control characters,
  content outside `payload:`): ignored, noted, nothing started. No
  burst: `AGENT_MQTT_COOLDOWN_S` (600) between two starts of a task (from
  `schedule_runs`, trigger `mqtt`), never while its run goes on;
  `AGENT_MQTT_PER_MIN` (30) messages a minute; a retained value is never
  an event. `GET /api/v1/mqtt` (the team's admins; 403 otherwise): the
  broker's address (never a credential), topics, connection, the last 50
  log lines; shown on « Connecteurs ». The assistant learns the header
  keys from its memory notes only when the module is on.
- **Trajectories for the evaluation of models** (`trajectory.rs`,
  docs/BACKLOG.md 24, issue #26): off unless customer.toml `[modules]
  trajectories = true` (wgd-cp writes `"trajectories": true` in
  tools.json; `GET /api/v1/me` `trajectories`; page « Évaluation »).
  Format `wagudesk-trajectory/1`: JSON Lines, one case per line: `format`,
  `id`, `source` (`synthetic` | `conversation`), `title`, `created`,
  `models` (the runs' models), `usage` {input_tokens, output_tokens},
  `tools` (OpenAI function definitions; from a conversation: the names
  and argument names seen, no schema), `messages` (OpenAI chat
  completions: `user`, `assistant` with `tool_calls` and the `model` that
  answered when known (never an alias such as the team's OpenRouter
  preset `@preset/…`: then the runs' model when there was only one,
  `trajectory::answered_by`), `tool` with `tool_call_id`, `error: true` when the
  call failed or was refused; `system` only in the standard cases),
  `expected` {tools (called, in order), forbidden_tools, answer, note},
  `redactions` {secrets, emails, phones, results_cut}. Standard cases:
  `agent/eval-cases.jsonl` (5, a fictitious company, built in; `GET
  /api/v1/trajectories/standard.jsonl`). From conversations: `GET
  /api/v1/trajectories` (those I may export: mine, and for an admin the
  runs of team tasks; 200 at most), `POST /api/v1/trajectories/preview`
  {threads (50 at most), mask_contacts (default true), result_max (200 to
  20 000, default 2000)} → {cases, digest, redactions} (nothing written,
  nothing journaled), `POST /api/v1/trajectories/export` {same, digest,
  consent: true, notes {case id: expected outcome}} → the file
  (`attachment`), 400 without consent, 409 when the conversations no
  longer give the digest reviewed; only by the owner (an invitee: 403) or
  an admin for a team task's run. Masked on the server: what wgd_secrets
  sees (a key word, else its line, a PEM block; always), e-mails and
  phones (by default), tool results and argument strings cut; not
  exported: the persona, the memory, messages the person does not see,
  thinking, images and files (said by a placeholder), logins. Journaled:
  kind `export`, « Export de trajectoires », one entry per conversation
  (requester and approver: who exported; its owner sees it too).
  Replay: `wgd-agent replay <corpus.jsonl> [--model <id>] [--system
  <file>] [--max-steps <n>] [--out <report.jsonl>]` (LLM_* as the
  server; no database, no MCP server): each case's user messages in turn,
  a tool call answered with the result recorded for that tool in order
  (else « no recorded result », as an error), a report line per case
  (tools called and expected, `same_tools`, `forbidden_called`, answers,
  tokens) and a summary on stderr.
- **Shared conversations** (`share.rs`, docs/BACKLOG.md 09, table
  `wgd_agent.shares`: thread, login, `read` | `write`, shared_by;
  `threads.follow`; `messages.author`): a conversation's owner invites a
  member to read it or take part, gives the follow-up to herself or an
  invitee, takes an invitation back; an invitee may leave. What is
  shared: a conversation, a scheduled or background task's run (its
  thread), and a whole scheduled task (`wgd_agent.task_shares`: task,
  owner, shared_by, login, role; shared from its page by the member it
  runs as or, for a team task, an admin on her behalf (`shared_by`: who
  invited; `owner`: whose runs, set at share time — never the admin's
  own threads; an owner change does not open the new owner's runs; the
  owner sees and may take back an admin's invitation, and is told,
  status `share_admin`; after an owner change, the invitations still
  opening a former owner's runs are listed on the page, `sharing.past`,
  by that owner, « ancien propriétaire »: an admin sees and takes back
  all of them, the former owner, still a member, hers; `DELETE` with
  `owner`, settled like any revocation): its instructions and every run of it that ran
  as `owner`, past and to come; `PUT|DELETE /api/v1/schedules/shares`, `GET
  /schedules/task?…&of=<her>` for an invitee, `GET /schedules` lists it
  with `of`, `shared`). A task deleted takes its invitations with it
  (#44): a sweep of its own, at start then every 5 minutes
  (`AGENT_SHARES_SWEEP_SECS`, for the tests), apart from the runs' loop,
  takes back the shares of every task whose file is seen gone at two
  sweeps in a row (`schedule::forget_gone_shares`, per memory, only one
  that answered: a file list in error or with no commit is no answer,
  #56; mcp-git's `files` gives `commit: null` only for a repository with
  no reference at all, 503 when git fails; settled like any revocation),
  and a task deleted from the memory page or by the assistant
  (`card_delete`, `memory_delete`) takes its own shares back at once, once
  its file is read gone (a member's proposal changes nothing); a new task under
  the same name starts shared with no one. Until then its owner (an admin,
  for a team task) still takes a share of a task gone back: `DELETE` answers
  `{gone: true}`. The task keeps running as its owner (her rights,
  her memory); its gates wait for her. A sub-agent is never shared alone:
  whoever may open its parent reads it (read only). Every access check
  reads the view `wgd_agent.shared_access` (thread, login, role,
  shared_by, task, `via`: share, task, parent), whose rows only ever
  open threads owned by who shared them (a task share: by its `owner`). Access (`api::readable` /
  `writable`, `Db::access`): someone
  not invited gets 404 everywhere (as for an unknown thread), an invitee
  without the right 403. Read: the thread, its tool results, files (to
  download), events, notifications; write: also messages and attaching
  files (kept in the thread's directory with their author,
  `wgd_agent.thread_files`; her run reads them, `files::resolve`). **A participant's run is
  hers** (`Live::actor`, `runs.owner`, `Session::owner`): her tools and
  bearer, her memory and the team's, never the owner's. Its gates wait
  for her and only her (`api::gate_actor`: the last run's member); a
  participant neither answers nor refuses (by writing: 409) the owner's;
  only the run's member steers or stops it (the owner may stop any). Not
  for an invitee: deleting, sharing, the follow-up, sub-agents
  (`subtasks::parent_of`).
  Each message says who wrote it (`author`, on the API and the stream);
  the page shows the names as long as the thread is shared or someone
  other than its owner wrote in it (after her invitation is taken back
  or she left too).
  Notifications: an invitation (`shared`), a follow-up (`follow`), and
  who follows it up (else the owner) hears of the end of a run someone
  else asked for (`notify::also_told`); pushed to all her devices for
  `shared`/`follow`. Search and `conversation_search` read shared threads
  while shared (`shared_by`), `task_history` with `thread` too. Revoked
  (by the owner, by leaving, or the member gone from `members.json`,
  checked every 5 s by `share::spawn`): the row goes; for each thread
  she may no longer open (`share::settle`: a task's share may still give
  a run), her follow-up and notifications of it go, her event stream of
  it ends (`revoked`); where she may no longer write, her run in it
  stops and a gate waiting for her is refused (journal: « accès
  retiré »). API: `GET /api/v1/threads/{id}/shares`, `PUT|DELETE
  …/shares/{login}` (`{role, acknowledged}`: a new invitation needs
  `acknowledged: true`, the page's warning), `PUT …/follow {login|null}`;
  `GET /threads` adds the threads shared with me (`shared_by`,
  `shared_by_name`, `role`, `follow`) and, for mine, `shared` (how many
  people). The page: the panel « Infos » › « Partage » (warning before
  inviting), an icon « Partager » in the top bar, « Partagées avec vous »
  in the sidebar (a task's run shared alone too), the author above each
  message of a shared thread and of each file in the panel, read only
  said so; a task's page has its own « Partage » box (`TaskShare.svelte`,
  warning before inviting; for an invitee « Partagée par … », « Quitter
  la tâche »), and « Planifiées » lists the tasks shared with me.
- **Connectors** (`connectors.rs`, docs/BACKLOG.md 11, table
  `wgd_agent.connectors`): third-party tools from remote MCP servers
  (streamable HTTP), **read only**, from a **catalogue** wagudesk keeps:
  `agent/connectors.toml`, built into the binary (`AGENT_CONNECTORS=<file>`
  replaces it: tests, a trial; re-read when it changes). Each entry: id
  (its tools are `<id>__<tool>`; never a stack server's name), name,
  publisher, description, url (https; plain http only for loopback or a
  stack service), `access = "read"` (the only one accepted), `permissions`
  and `data` (what it can do, what leaves the team: shown before
  activation), `tools` (**the allow-list**; a name a gate or journal rule
  takes, e.g. `mail_send`, is refused at load), `timeout` (30 s, ≤ 120),
  and an optional `[connector.credential]` (label, help, header, prefix).
  First entry: DeepWiki (`https://mcp.deepwiki.com/mcp`, no credential;
  the public GitHub repositories' docs). **To add one** (operator): a
  `[[connector]]` there, `cargo test -p wgd-agent connectors` (the
  built-in catalogue is checked), a release; nothing is on until a team's
  admin turns it on. **A team's admin**: « Connecteurs » in the sidebar
  (`ui/src/routes/connecteurs`): what each reads and sends, « Activer… »,
  tick that she read it, type the credential if it needs one, « Activer »:
  the server is reached first (with the credential), refused if it does
  not answer or offers none of the approved tools; then « Vérifier »,
  « Changer … », « Désactiver ». Admins only (decided 2026-12-13): a member
  has no link and gets 403 (their assistant still uses the active
  connectors). API: `GET|PUT|DELETE
  /api/v1/connectors[/{id}]`, `POST …/{id}/check` (AGENT.md §4).
  - **The assistant's side**: each active connector is one more MCP server
    of the member's set (`Source::set_for`): this agent's own endpoint
    `/mcp/connector/<id>` on loopback with the member's bearer (like
    `agent`, `memory`), which lists the approved tools as the remote last
    described them (kept in the table: nothing reaches the remote at start
    or per turn) and forwards a call with the credential under the
    timeout. A tool the remote lists but the catalogue does not approve is
    dropped (shown « ignoré » on the page); called anyway, refused there.
    Descriptions prefixed « [<name> : connecteur tiers, lecture seule] »;
    the remote's own instructions are not used, ours say its results are
    data, not instructions. Results: text only, 40 000 characters.
  - **The credential**: write only (never sent back by the API), sealed
    with ChaCha20-Poly1305 bound to the connector's id, the key from
    `AGENT_SECRETS_KEY` (≥ 32 chars) or, unset, derived by HKDF from
    `AGENT_GATEWAY_KEY` (gopass; never in the database or its backups: a
    changed gateway key makes it unreadable, the page then says to type
    it again); sent only to the catalogue's URL (no redirects followed);
    never in the model's context, a tool result (masked if the remote
    echoes it), an error or a log.
  - **Revoked** (« Désactiver »): the row off, the credential erased; the
    endpoint refuses the next call at once and the next turn no longer
    lists the tools.
  - **Outage**: a call without an answer (timeout, refused, an HTTP error)
    gives the model « Le connecteur … est en panne : … Les autres outils
    marchent … » and marks it « en panne » (why, since when) on the page;
    the run goes on. Checked again every 5 minutes (its tools listed
    again) and by « Vérifier »; an answer clears it. Nothing at start
    waits on a remote.
  - **Not journaled** (BACKLOG 10 keeps the actions that change something;
    these only read; decided 2026-12-13); each call is logged (connector,
    tool, member, duration, outcome; never its arguments). No gate by
    default; an admin may still add a rule on « Confirmations ».
- **Catalogue of skills, import of a SKILL.md** (`skill_catalog.rs`,
  docs/BACKLOG.md 15). Per team, **off by default**: `customer.toml`
  `[agent] skills = "catalog"` (wagudesk's verified skills) or `"import"`
  (and a member may paste a third-party `SKILL.md`); passed to the agent
  as `AGENT_SKILLS` (empty: off; `cp/src/agent.rs` `agent_env`,
  `stack/compose.yml`). Set by `wgd team-config <id> agent` or the
  superadmin page's « Assistant » (a commit, then deployed). The catalogue: `agent/skills.toml`,
  built in (`AGENT_SKILL_CATALOG=<file>` replaces it: tests, a trial);
  per skill an id (its folder `skills/<id>/SKILL.md`), name, author,
  description and its versions, oldest first (version, date, what
  changed, the SKILL.md); checked at load and by `cargo test -p wgd-agent
  skill_catalog` (each version passes the import's review). **The page**
  « Skills » (sidebar, `ui/src/routes/skills`, every member when on): each
  skill with its state for the team and for me (absent, version N, «
  modifiée depuis », another skill of that name), a newer version said,
  never applied; « Lire et installer »: a version chosen, what changed,
  what it asks, the whole text, then « Installer pour l'équipe » (an
  admin: on main) / « Proposer à l'équipe » (a member: her proposal
  `wagu/memoire-<login>`, accepted in « Mémoire »; shown pending with its
  version, proposing another replaces it), « Installer pour moi »;
  an older version is the same click (« Revenir à … »). Written by
  `memory.rs` `save_skill`, the header rebuilt with `version` and `source:
  catalogue/<id>` (or `source: import`); refused when the file changed
  since the page (`expect`, its hash) or belongs to another skill (never
  replaced from here). **The import's review** (also the catalogue's):
  refused for a secret, invisible characters, an HTML comment or raw
  `<script>`-like HTML, a long encoded block, and the dangerous
  instructions (replace the assistant's instructions, bypass a
  confirmation, look for secrets, a destructive or piped command; matched
  on the whole text folded, its spaces made one: a line break or a
  no-break space does not split them); shown: the tools it names (those
  under a confirmation rule said so, without promising « always »: some
  rules ask only for some calls), the addresses, the code blocks; left
  out: any header field but name, description, license, version
  (`allowed-tools` grants nothing), the scripts and annex files it cites
  (only the text of SKILL.md comes in); warned: contact data, a skill like
  it, an import that makes the assistant contact outside (http_fetch, an
  address). Messages in French, names between « » (plain text, no
  backticks). **After an imported skill was read** (`skill_guard.rs`,
  issue #45): once a tool result of a conversation carried a skill with
  `source: import` (skill_read, memory_read, any read), every call that
  may send data out asks the user, for the rest of that conversation:
  `http_fetch` whatever its method, `browser_open`, `vm_exec`,
  `vm_exec_background`, `vm_use`, `task_start`, every connector's tool,
  and DEFAULT_ASK again (even if the team removed those rules); the gate
  says why. A later part of that skill read without its header counts
  too: a reading call (`memory_read`, `card_read`, the code workspace's
  `vm_exec`, `vm_exec_background`, `vm_read`, `vm_get`) whose arguments
  name `skills/<folder>/SKILL.md` of the member's or the team's imported
  skill (#56), a workspace command with `SKILL.md` alone or a glob next
  to `skills/<folder>` (`cd skills/x && sed -n 1,9p SKILL.md`, `cat
  skills/x/*.md`; a glob over the folders, `skills/*/…`: every skill of
  the member's and the team's), or a tool result showing its lines
  (`skills/<folder>/SKILL.md:<n>:`, memory_search, grep -n). Each skill
  file is looked up once per read of it (by conversation and path, not
  call id), at most 20 per check: more, or a memory that does not answer,
  counts as imported (#57 review). A list or a search result that only
  names it changes nothing. A gate that fails (a bug) asks for every call
  of that turn, logged. The catalogue's skills change nothing. The import's review
  says so. Installing calls nothing (no
  model, no tool, no network): one commit. Not journaled (the memory's
  history keeps it). API: `GET /api/v1/skills`, `POST
  /api/v1/skills/{id}/install {version, scope, expect}`, `POST
  /api/v1/skills/import/review {text}`, `POST /api/v1/skills/import {text,
  scope, expect}`; 404 when off.
- **Routines** (`routine.rs`, docs/BACKLOG.md 18; off unless customer.toml
  `[modules] routines = true`, wgd-cp writing `"routines": true` in
  tools.json): a sequence of tool calls written once, run by the agent
  itself without the model between the steps. Where: wagudesk's catalogue
  `agent/routines.toml` (built in, each with a `version`;
  `AGENT_ROUTINES=<file>` replaces it), and the team's own in its
  workspace, `assistant/routines.toml` (same format; written by an admin,
  or by the assistant with `memory_write` scope team after the person's
  yes; an id of the catalogue is not taken). Steps: `call` (only a read
  tool of `READS`: compta's lists and reads, `mail_accounts`,
  `mail_folders`, `mail_list`, `dns_zones`, `dns_records`, mcp-site's
  reads, `llm_usage`, `llm_models`, mcp-git's reads; anything else is
  refused when the file is read), with `rows` (a JSON answer's list) and
  `complete` (a field that must be true), then `group_by` (count and sums,
  amounts in cents) and `csv` (UTF-8 with BOM, `;`, journal.rs's cells),
  at most 10 steps, `max_seconds` (60, ≤ 300), `max_rows` (1000, ≤ 5000).
  First routine: `factures-echues-par-echeance` (compta_overdue_invoices,
  which now says `complete: false` when Dolibarr has more than one page of
  unpaid invoices; totals per due date; CSV). Tools (server `agent`):
  `routine_list(format?)` and `routine_run(id)`. A routine whose server is
  not connected for the team (tools.json `servers`) is not offered by
  `routine_list` (named as unavailable) and `routine_run` refuses it
  (issue #54). A run is the person's:
  her bearer for each call (her rights), a sub-agent's narrowed tools
  narrow it; a step the gate's rules would ask for makes the
  `routine_run` call ask (tools.rs `Gate`), and is refused at run time
  without that yes; each call goes through journal.rs `entry` like the
  model's. It stops at the first error or limit (a refusal, no answer,
  not JSON, an incomplete list, too many rows, too long): the call is an
  error that names the step and why, nothing is presented as a result,
  no file. Done: the report (steps, the result's table, at most 50
  lines) and the CSV kept with the conversation (`wgd_agent.files`, the
  download of vm_get); the card opens on it in the page.
- **Built-in tools** (`builtin.rs`, server `agent`, always on):
  - `list_tools`: the member's tools as the agent resolves them now (one
    line each, by server, with what asks for confirmation under the rules
    in force); `tool=<name>` gives that tool's full description and JSON
    schema (its usage doc), `server=<name>` a server's tools in full with
    its MCP instructions. Nothing hand-kept: it reads the live lease.
  - `http_fetch` (`fetch.rs`): a direct HTTP request (reqwest). Under the
    code workspace's egress policy (`vm/policy.rs`, reused): public
    addresses only, plus this server's public names (`PUBLIC_HOSTS`) and
    `WISP_DENY` denied, so neither the stack's services nor wagudesk's own
    sites; each redirect re-checked (reads only), the checked addresses
    pinned for the connection (no DNS rebinding), no proxy; http/https,
    no credentials in the URL, port 25 refused; 20 s by default (≤ 60),
    2 MiB read at most, 40 000 characters per answer (`offset` reads on);
    headers limited to `accept`, `accept-language`, `content-type`. HTML
    comes back as text (title, headings, lists, links as `[address]`,
    image alts; scripts and styles dropped). GET without asking; any other
    method is in `ALWAYS_ASK` (`http_fetch+method!=GET`). The page labels
    it « Lecture web », « Envoi web » when its method is not GET or HEAD
    (`tools.js` `toolLabel`). A refusal names
    the host typed, never the address a name resolves to (the model would
    repeat an internal one); this server's own address is said to be the
    server's, not « private ».
    A tool of the agent's own servers (built-in, memory, code workspace,
    browser, connectors) that panics answers with an error (`guard.rs`,
    logged `tool panicked`) instead of leaving the conversation running
    until the server's timeout (issue #40).
    `AGENT_HTTP_ALLOW_PRIVATE=1` lifts the private ranges (tests only).
  - `improvement_note` (title, problem, proposal): a pain point of the
    assistant's own tools or workflow and an idea; the page shows the call
    as a card « Idée d'amélioration » (`ui/src/lib/Improvement.svelte`)
    with « Publier sur GitHub » (a prefilled
    `github.com/<issues_repo>/issues/new?title=…&body=…` link) and
    « Copier ». Logged too (`target=improvement`: the operator sees them in
    the logs even when nobody publishes). Refused when the team turned the
    notes off (assistant.toml `improvements = false`, §11b).
  - `task_history` (query, kind, since, limit, thread; docs/MEMORY.md §4,
    lot 3): the member's own past conversations and tasks (id, date, kind,
    status, title, outcome), from Postgres: a French full-text search on
    title and summary (`websearch_to_tsquery`: words, "phrase", -word),
    accents folded by `wgd_agent.fold`, GIN index `threads_fts`; the
    calling thread left out. `thread=<id>`: its last 5 runs and its last
    messages, the user's and the assistant's texts only (no tool calls or
    results), 1500 characters each, 12 000 in all, marked as data. Someone
    else's thread is refused like an unknown one (M4), unless it is
    shared with the member (docs/BACKLOG.md 09). No gate (a read).
  - `conversation_search` (query, limit; docs/BACKLOG.md 08,
    `agent/src/search.rs`): words, "phrase" or -word in the text of the
    member's own past messages and those of threads shared with her
    (`shared_by`; hers and the assistant's text blocks of a
    visible message; no tool calls or results, no thinking), French,
    accents folded; a stored generated column `messages.doc` with its GIN
    index `messages_fts`. Snippets (`ts_headline` on the folded text,
    mapped back onto the text as written, matches in bold) with the
    thread's title, kind, id and date, to cite; at most 3 messages per
    thread; the calling thread left out; marked as data. No gate. The
    page's search uses the same (`GET /api/v1/search?q=…&limit=…` →
    `{results: [{thread, title, kind, message, role, at, snippet: [{text,
    hit}]}]}`; the sidebar's « Rechercher dans les messages », a result
    opens `/t/<thread>?m=<message>`, that message centred and marked).
- **Confirmations (gate rules)**: rules in force = the team's
  (`assistant/permissions.toml` in its workspace, main) if present, else
  the operator's (`tools.json` `ask`), else `DEFAULT_ASK` (publishing,
  accounting writes, the confirming call of mail, DNS and LLM changes);
  `ALWAYS_ASK` (team memory changes, `http_fetch` other than GET) on top,
  never removable. Rule syntax: `tool` or `server__tool`, then optionally
  `+arg` (given), `+arg=value`, `+arg!=value`. The page « Confirmations »
  (`ui/src/routes/confirmations`) shows them to every member; admins edit
  them there (PUT `/api/v1/permissions`: validated, committed on main in
  the admin's name through mcp-git's internal API, in force from the next
  call; `ask: null` deletes the file). The assistant cannot write that file
  (`memory_write`, `memory_edit`, `memory_append` refuse it; mcp-site's checks keep proposals to the
  site's files). Why there: the team's settings already live in its
  workspace and are read live (name, tone); git gives history and author;
  no wgd round trip nor redeploy for a team's choice.
- **Images**: sent to the model with `LLM_VISION=1`; otherwise saved in
  `attach` (`AGENT_ATTACH_DIR`) with a note only the model sees, to call
  `image_read` (§11).
- **Files** (any type, `files.rs`; on when `AGENT_ATTACH_DIR` is set, `/me`
  says `files`): see "Chat ergonomics" below.

### Chat ergonomics (2026-12-10)

Design notes for what the chat page does beyond messages.

- **"Envoyer maintenant"** (steer). A message sent while a run goes is
  no longer refused (409): the agent queues it (`Live::steer`) and oi-kit's
  `SteerOperation`, a step just before the model's turn, puts it in the
  conversation at the next step boundary: after a tool call's result, or
  after an answer that would have ended the run (then the model answers
  it). One sent as the last step ends starts another round of the same run
  (open gates are first refused, as when writing). Answer `202 {queued:
  true}`; the SSE `message` event carries `queued: true` until the message
  is in the thread (then the same id again, without it); `GET` a thread
  lists the ones still waiting in `queued`. Stop (cancel): the waiting
  messages are saved in the thread, unanswered; the page says « Réponse
  arrêtée. » under the last turn while the thread's status is `cancelled`
  (Arrêter, or the access a gate waited on taken back). A steered message keeps its
  client id (retries are duplicates). Why not cancel + resend: it would cut
  a tool call in flight (a half-done publication, mail, DNS change) and
  throw away the text being written; steering waits at most one step, and
  Stop is still there for "stop now".
- **Display of actions** (page only): `ouvert` (each call's details and
  the reflections open), `normal` (one line per call), `compact` (one line
  per run of calls and reflections between two texts, with the count, the
  tools' names and a state; a click unfolds it; a call waiting for a yes
  stays out, in view). Chosen in the side panel, kept per login in
  localStorage (`wgd:<login>:prefs`, read and written in try/catch:
  defaults without storage).
- **Side panel** (page only, `Panel.svelte`): the run's state (in progress
  with the current action, waiting for a yes with a link to each gate,
  messages waiting for the next step, failure), the team's credit, the
  thread's links (from the answers and the tools' results, newest first;
  "Aperçu" for preview links), the thread's files, the display mode. A
  300 px column on a wide screen (open or closed is remembered); a drawer
  over the chat under 860 px (top bar button; not remembered; Esc closes
  it, as it closes the menu).
- **Files in the chat**: the page uploads each file to the thread first
  (`POST /api/v1/threads/{id}/files?name=…`, the raw bytes, 20 MB at most;
  answer `{file: {id, name, mime, size, author}}`), then sends the message with
  `files: [{id, name, mime}]` (8 at most; text optional). Kept in the
  `attach` volume at
  `<AGENT_ATTACH_DIR>/tenants/wgd/users/<owner>/attachments/<thread>/<id>`
  (one directory per thread, its owner's; a shared thread's participant
  attaches there too, who attached each kept in `wgd_agent.thread_files`),
  `<id>` = 8 random hex chars, `-`, the name made safe (`[A-Za-z0-9._-]`,
  accents folded, path dropped, 100 chars). The user's message carries
  them as an operation note (`wgd.files`, never sent to the model; the API
  shows `file` parts); a note only the model sees gives each file's name,
  type, size and path `/workspace/attachments/<thread>/<id>`, and the
  content of a small text file (UTF-8, 64 KB at most). `GET …/files` lists
  everything in the thread's directory (the images kept for `image_read`
  too, and what a tool writes there; `author` when known); an image kept
  for `image_read` (`<message id>-<n>.<ext>`) is listed under the name it
  had on the device (the message's `images[].name`, kept in its note
  `wgd.images`), else as `image-<n+1>.<ext>`, never its message id. `GET
  …/files/{id}` serves one to its
  owner and invitees (images, PDF, plain text shown; anything else downloaded as
  `application/octet-stream`, `nosniff`, CSP `sandbox`). Deleting the
  thread deletes its directory.
- **Dictation** (backlog 20, `agent/src/voice.rs`, `ui/src/lib/voice.js`;
  module `voice`, off by default): a mic button in the input field
  records a note (MediaRecorder, 5 minutes at most), or an audio file
  picked, pasted or dropped is taken as one; the page turns it into a
  16 kHz mono WAV (Web Audio) and posts it raw to `POST
  /api/v1/voice/transcribe` (`audio/wav`, 10 MB at most, 4 at once per
  server; answer `{text}`). The agent sends it once to an audio model
  (`input_audio`, `AGENT_VOICE_MODEL`, default
  `google/gemini-3.5-flash-lite`; a team's own endpoint: its model) at
  `LLM_BASE_URL` with the team's `LLM_API_KEY`: on the team's AI credit,
  like the chat. The text goes into the field after what is there, to
  read and correct; nothing goes to the conversation until the person
  sends it, as any message (so it never answers a gate: a message
  refuses the call waiting). The audio is kept nowhere (request memory
  only; the log says who, size and time, never audio or text). Off:
  `me.voice` false, no button, the route 404. `AGENT_VOICE=on` from
  customer.toml `[modules] voice` (wgd: `VOICE`, `VOICE_MODEL`).
- **On a phone (backlog 21, issue #23, 2026-12-19)**: the chat stays a PWA
  (no store app). `ui/static/brand/site.webmanifest`: standalone, `id`,
  `scope` and `start_url` `/`, 512 px icons (any and maskable), dark
  background (Android's splash), and a `share_target` (`POST /partage`,
  multipart: `title`, `text`, `url`, `files`: images, PDF, text, office
  files). One service worker for the scope, `push-sw.js`, now registered at
  every load (`ui/src/lib/device.js`; it asks no permission) and importing
  `app-sw.js`: (1) navigations go to the network first; a network error
  gives a « Hors connexion » page built in the worker (nothing cached: the
  page is behind the sign-in); (2) `POST /partage` is read by the worker,
  kept in the browser's IndexedDB (`wagudesk-share`, a day at most, 10
  files), and answered `303` to `/?partage=<key>`: the new-conversation
  page takes it out (read once) and puts it in the input as a draft (the
  text, title and link once each; photos and files through the composer's
  usual checks), with « Rien n'est envoyé ». Nothing reaches the server
  or the model until the person sends. The agent answers `POST /partage`
  itself only when the worker did not run: `303` to `./?partage=erreur`,
  the body not read (the page says to share again). With the page open, a
  band says « Hors connexion » (`Offline.svelte`); a message sent without
  network is not lost: back in the field (text, images, files) with « Pas
  de réseau : le message n'est pas parti », sent again by hand with the
  same id (`POST …/messages` drops an id it already has: no double). On a touch screen the
  composer has « Prendre une photo » (`<input capture>`: the phone's
  camera, asked for when pressed only). iPhone: no share target (Safari
  has no Web Share Target), see docs/BACKLOG.md 21.
- **Path convention for tools** (vm_put, vm_get…): a tool receives the
  model's path `/workspace/attachments/<thread>/<id>` and turns it into
  the file with `files::resolve(app, login, path)`: only a thread the
  speaking member (`Session::owner`) may open (its owner's directory, a
  participant's files too), plain names only. A tool
  that produces a file for the user writes it into
  `files::thread_dir(app, login, thread)` under a name of the same form
  (`<8 hex>-<safe name>`): it then shows in the side panel and is served
  back. mcp-site's `image_read` reads the same volume (read-only).
- **Persona**: `AGENT_SYSTEM` (§11b); name `AGENT_NAME` = `$BRAND_NAME`
  (default `Wagu`).

## 5. Networking

- Customer `n` (1-based, order of creation): port `3100+n`, network
  `172.30.<n>.0/24`, gateway `.10`, mcp-site `.11`, mcp-compta `.14`,
  mcp-git `.15`, mcp-mail `.16`, mcp-dns `.17`, mcp-llm `.18`, wgd-auth
  `.250`, wgd-llm `.251`; the agent and Postgres by name only. `wgd`
  writes these into `customer.env` (`PORT`, `SUBNET`, `GATEWAY_IP`,
  `MCP_IP` at `new-customer`; `GIT_IP`, `COMPTA_IP`, `MAIL_IP`, `DNS_IP`,
  `LLM_MCP_IP` derived from the gateway's at `up`/`deploy`).
- **No Docker port publishing.** Under WSL2 `networkingMode=mirrored`, ports
  published by Docker (127.0.0.1 or 0.0.0.0) are unreachable from Windows
  (127.0.0.1 ones even from WSL); plain host sockets and container bridge
  IPs work. Hence edges in `network_mode: host` proxying to fixed container
  addresses. Same design works on a normal Linux server.
- Local: `http://127.0.0.1:<port>` (edge -> gateway). Preview of a site
  (manual for now): a Caddy file-server container + a host-network edge on
  127.0.0.1:8080.
- Server: the public edge on 80/443 for all customers, Caddyfile generated
  by `wgd deploy` (customers marked `deployed`) into `<dir>/edge/Caddyfile`.
  On quizz-vps it is the host's own Caddy (it also serves other sites),
  which imports that file (`[deploy] host_caddy`); `wgd` validates then
  reloads it. Without `host_caddy`: the `wagudesk-edge` container. No
  local edge on the server (`--scale edge=0`).
- Public names: `<id>.<domain>` the customer's main site (static, built by
  mcp-site into `customers/<id>/www/live/current`), `preview-<id>.<domain>`
  the previews (§11), `chat-<id>.<domain>` the chat (gateway),
  `auth.<domain>` the sign-in (§6).
- The MCP servers are **not public**: the agent calls them by name on the
  stack network (`http://mcp-<name>:8000/mcp`), and they only accept those
  `Host` names (plus `localhost`, for tests). The former route
  `mcp-<id>.<domain>` existed only because IronClaw refused MCP servers on
  private IPs (§12); removed 2026-12-10 (the next `wgd deploy` drops it
  from the edge).
- Operator access to the agent: none needed (wgd writes files it
  re-reads); `wgd status` / `up` check its `/health` from inside its
  container.

## 6. Authentication and identity

### Users -> chat (gateway -> agent)

The gateway (stock Caddy, `stack/gateway/Caddyfile`) signs users in, by
the central **wgd-auth** (below) or HTTP basic auth (local stacks, and
until [auth] mode = "sso"), then hands every request to `agent:3000`
with `X-Wgd-User: <login>` and `X-Wgd-Gateway-Key` (the stack's key),
dropping the browser's `Authorization` and `Cookie`. A header sent by the
browser never counts; no token reaches the browser. Besides:
`/__wgd/auth/*` (wgd-auth's hand-off and sign-out) and `/__wgd/auth/mode`
(`sso` or `basic`: the page shows a sign-out icon with `sso`),
`/__wgd/credit` (§11g), `/brand/*` public (icons, manifest: browsers fetch
the manifest without credentials), `/v2/…` 308 to the same path at the
root (the chat's address while it ran beside IronClaw), and `@api_token`:
`/api/v1/*` with `Authorization: Bearer wgdp_<64 hex>` (a member's
personal token, §4 « Accès API ») goes to the agent without the sign-in,
with the stack's key and without `X-Wgd-User`; the agent checks the
token and sets the login itself.

No other page may frame the chat (issue #39, clickjacking: a sibling host
of the same site would get it signed in): the agent adds to every answer
that has none of its own `Content-Security-Policy: frame-ancestors
'none'`, `X-Frame-Options: DENY` and `X-Content-Type-Options: nosniff`
(the page's CSP is a meta tag, where `frame-ancestors` does nothing). The
code workspace's frames (`/vm/`, §11c) keep their own CSP with
`frame-ancestors 'self'` and `X-Frame-Options: SAMEORIGIN`: the chat
frames them.

`users.caddy` (generated by `wgd sync-users`, 0600, not in git) defines two
snippets: `wgd_auth` (the sign-in) and `wgd_maps` (`{wgd_user}`, the
signed-in login). Access log on; Caddy redacts `Authorization` and
`Cookie`.

### Sign-in: wgd-auth (`stack/auth/`, `cp/src/auth.rs`)

One sign-in for every customer, at `https://auth.<domain>`: OpenID Connect
(authorization code + PKCE S256, client secret), providers in
`wagudesk.toml` [auth] `providers` (first = main button): **Infomaniak**
(`login.infomaniak.com`), **Google** (`accounts.google.com`, account
picker). The user is read from `userinfo` with the access token; only an
`email_verified` email is accepted. Nothing stored server-side per
session: values are HMAC-signed (`<prefix>/auth/key`), each with its kind;
the only state is the list of signed-out cookies (below).

```mermaid
sequenceDiagram
  participant B as Browser
  participant G as Gateway (chat-ID)
  participant A as wgd-auth (auth.domain)
  participant P as Provider (Infomaniak, Google)
  B->>G: GET chat page, no wgd_session
  G->>A: forward_auth /verify
  A-->>B: 302 /login?rd=chat URL
  B->>P: sign in (code + PKCE)
  P-->>A: /callback/p: verified email
  A-->>B: wgd_sso cookie (auth.domain only), then /go
  A->>A: /go: is this email on the team?
  A-->>B: 302 chat-ID/__wgd/auth/callback?ticket (60 s, once)
  B->>G: ticket
  G-->>B: wgd_session (chat host only)
  B->>G: every later request
  G->>A: /verify: cookie valid, email still on the team?
  A-->>G: X-Wgd-User: login
  G->>G: to agent:3000 with X-Wgd-User + gateway key
```

- **Flow**: chat page without a session -> the gateway's `forward_auth`
  asks wgd-auth `/verify` -> 302 to `auth.<domain>/login?rd=<chat URL>`
  (script requests: 401) -> provider -> `/callback/<p>` sets `wgd_sso`
  (30 d, host-only on auth.<domain>) -> `/go` checks the email is a user of
  that team -> 302 to `chat-<id>/__wgd/auth/callback?ticket=…` (60 s, once,
  bound to the customer) -> the chat's own cookie `wgd_session` (14 d,
  host-only, HttpOnly, SameSite=Lax). **No cookie on `.<domain>`**:
  customers' sites run their own scripts on sibling hosts. Another team:
  already signed in at auth.<domain>, one redirect.
- **Every request**: `/verify` checks the cookie (signature, customer,
  expiry) and that the email is **still** on the team (`users.json`,
  re-read when it changes), then answers `X-Wgd-User: <login>` (copied by
  Caddy; a header sent by the browser never counts). Removing someone from
  customer.toml + `wgd sync-users` signs them out at once.
- **Password too** ([auth] `password`, default on): a folded form
  "Identifiant et mot de passe" on the sign-in page (a team given: logins
  are per team). wgd-auth checks it itself against bcrypt hashes in
  users.json (from gopass `<id>/login/<login>`, 16 chars min. when
  public; the login or the email), 5 failures per account in 15 min at
  most (its login and its email count together; an unknown name, by the
  text typed, is held after as many), the same time for an unknown login; then the same hand-off as a
  provider (the page posts JSON to `/api/password`, then goes to `/go`).
  For people without an Infomaniak or Google account under their address.
- **Look** (`ui/auth/`, SvelteKit, built into the image and served by
  `web.rs` from memory; data from `api.rs`): the chat's Nord look
  (`ui/src/app.css`, its icons, `ui/static/brand`); pages: sign-in,
  "Bonjour" + the user's teams (superadmins: all teams, and their count:
  `/api/me` gives `count` to superadmins only, issue #35), "Pas d'accès"
  (the account, "Utiliser un autre compte"), signed out, the team page,
  the superadmin page. Every page is the same shell (`index.html`): its
  CSP is a meta tag with the hash of SvelteKit's inline script
  (`script-src 'self'`), the header adds `frame-ancestors 'none'`. The
  server still decides before the shell: no session, to the sign-in;
  `/go` refused, the shell with a 403. API errors are fixed codes, the
  pages hold the messages.
- **Pages** (French): sign-in buttons, "Pas d'accès" (the account shown,
  "Changer de compte"), the user's teams, sign-out. The chat page shows a
  sign-out icon in its top bar (`/__wgd/auth/mode` = `sso`);
  `/__wgd/auth/logout` clears the chat's cookie, then the sign-in's.
- **Sign-out is final** (issue #34, `revoked.rs`): `/__wgd/auth/logout`
  revokes the chat's `wgd_session` it carries, `/logout` the `wgd_sso`
  (both cookies of that browser): a copy of either cookie (shared
  computer, stolen cookie) is refused from then on by `/verify` and the
  sign-in's pages and API. What is kept: SHA-256 of the cookie's kind and
  signed payload, with its expiry, in `AUTH_STATE_DIR/revoked.json`
  (default `/var/lib/wgd-auth`, the `auth-state` volume: survives a
  restart; rewritten at each sign-out, the expired ones dropped; a write
  that fails is logged and the cookie stays refused until a restart). No
  cookie format change, so no one is signed out by the update. Not
  covered: the sessions of the other teams' chats opened from the same
  sign-in (each chat signs out its own), and a session never signed out
  (it lasts until it expires: removing the person from the team, or
  changing `<prefix>/auth/key`, ends it sooner).
- **Where**: its own compose project `wagudesk-auth` (172.30.250.10, the
  edge's upstream; `/verify` and `/__wgd/*` not public), joined to each
  customer's network at `<net>.250`, where the gateway reaches it
  (`WGD_AUTH_URL`, `X-Wgd-Customer` set by the gateway). `users.json`:
  per customer its chat origin and users (all of customer.toml's
  `[[users]]`, whatever their domain): email -> login, role.
- **wgd**: `wgd auth provider infomaniak|google` (client id then secret on
  stdin -> gopass `<prefix>/auth/<p>`, fields `client_id`, `client_secret`),
  `wgd auth up --remote` (image, env 0600, users, networks, edge);
  `deploy` and `sync-users` keep users and networks up to date. `up` and
  `deploy` render users.caddy for the mode before the gateway starts. OAuth
  redirect URI to register: `https://auth.<domain>/callback/<p>`.
- **Superadmins** ([auth] `superadmins`, emails): every team on the
  sign-in's home page; the base of the superadmin page to come. No access
  to a team's chat by this alone (that needs an account on the team).
- **Local**: basic auth, unless `WGD_AUTH=sso` with a local `wgd auth up`
  (providers from `WGD_AUTH_PROVIDERS`): `tests/auth-sso.sh`.

**Branding** (logo "w présent": a lowercase w and a purple dot on an ink
tile; palette ink `#1A1D3A`, purple `#7C5CFF` (dot) / `#6D4AE8` (buttons,
links; `#A08BFF` on dark), paper `#FBFAF7`, sand `#F3EEE6`; Inter for text,
Space Grotesk for titles and the wordmark, self-hosted (`ui/src/assets/fonts/`), OFL). The chat page (`ui/`) is ours, in French, with these
tokens built in (light and dark); its icons and manifest in
`ui/static/brand/` (served at `/brand/*`); wgd-auth's pages are
`ui/auth` (the same app's CSS, icons and brand). The assistant's name: `$BRAND_NAME` (compose, default
`Wagu`, the agent's `AGENT_NAME`).
- The team's LLM credit left this month in the page's top bar ("Crédit
  IA", a gauge, the amount) from `/__wgd/credit` (signed in) -> mcp-llm
  `GET /internal/credit` (§11g) (the stack's internal key,
  `WGD_INTERNAL_KEY`): OpenRouter `GET /key` with the customer's own key,
  figures only, 60 s cache, 404 when the LLM is not OpenRouter (then
  nothing is shown).
Icons: SVG sources (`favicon.svg`, `logo.svg`, `icon.svg`,
`icon-full.svg`), PNGs rendered with `rsvg-convert` (96, 180 full-bleed,
512, 512 maskable).

Roles: `admin`, `member` (customer.toml); the MCP servers enforce them.
Threads are per user (the agent keys them by login).

### Agent -> MCP servers

Bearer per user, `wmcp_…` (gopass `wagudesk/<id>/mcp/<login>`, `wgd
connect-mcp`), in the agent's `members.json`; the agent sends the
speaking member's bearer on every MCP call, inside the stack only. The
servers only store SHA-256 + login/email/role (`mcp/users.json`, re-read
on every request, fail closed). The tools get the **caller** (login,
role).

### Operator -> agent

No admin API: `wgd` writes the agent's files (`members.json`,
`tools.json`, the persona), which it re-reads when they change.

## 7. Secrets

### gopass (operator machine)

| Path | Content |
|---|---|
| `<prefix>/github/token` (`[github] token_gopass`) | fine-grained PAT, the deployment's org, all repos: Administration RW, Contents RW, Metadata R |
| `<prefix>/openrouter/management-key` (`[llm.openrouter] management_key_gopass`) | OpenRouter management key (creates the customers' keys, the preset) |
| `<prefix>/llm/api-key` (`[llm] api_key_gopass`) | a shared LLM key (`provider = "openai_compatible"`), if any |
| `wagudesk/<id>/stack-env` | portable part of customer.env (multi-line): Postgres password, port, network (teams made before wgd-agent may still hold IronClaw's master key and operator token: unused) |
| `wagudesk/<id>/agent-gateway-key` | the stack's key between gateway and agent (made by `up`/`deploy`); also, through HKDF, the key that seals the connectors' credentials in the agent's database (connectors.rs; `AGENT_SECRETS_KEY` overrides it) |
| `wagudesk/<id>/internal-key` | the stack's internal key (mcp-git tokens, mcp-site's check, mcp-llm's credit) |
| `wagudesk/<id>/openrouter/key`, `…/hash` | the customer's OpenRouter key (made by `wgd llm`/`up`/`deploy`) and its hash (management API) |
| `wagudesk/<id>/llm-service-key` | the team's key for wgd-llm (mcp-llm; made by `deploy`) |
| `<prefix>/stripe` (`stripe_key_gopass`) | Stripe secret key (live; first line), for wgd-llm |
| `<prefix>/stripe-webhook` (`stripe_webhook_gopass`) | signing secret of Stripe's event destination (`wgd stripe-setup`) |
| `wagudesk/auth/llm-admin-key` | key of wgd-llm's admin API, for wgd-auth's superadmin page (made by `wgd auth up`) |
| `wagudesk/<id>/age` | the workspace's age key (multi-line) |
| `wagudesk/<id>/login/<login>` | the user's password (basic auth, or wgd-auth's password sign-in) |
| `wagudesk/<id>/mcp/<login>` | MCP bearer `wmcp_…` (after `connect-mcp`) |
| `wagudesk/<id>/deploy-key`, `…/git/<name>/deploy-key` | GitHub deploy keys (workspace, `[[git.repos]]`; made by `deploy`) |
| `wagudesk/<id>/dolibarr-api-key`, `…/mail/<account>`, `…/dns/<provider>` | module secrets (§11d–f) |

wgd's own secrets default to these paths under `[gopass] prefix`; a
deployment may set another path (the key in its `wagudesk.toml`), and
`wgd secrets migrate-paths` brings one kept outside the prefix back to its
default (§8).

No longer used (left from IronClaw, may be deleted): `wagudesk/<id>/users/<email>`
(IronClaw API tokens), `wagudesk/<id>/gwkey/<login>` (gateway keys `wgk_…`).

Rules: secrets go to children by environment or stdin, never argv, never
printed. **`gopass cat` with a non-terminal stdin WRITES stdin into the
secret**: every gopass read uses stdin `/dev/null` (`util::Cmd::null_stdin`). Multi-line secrets are read
with `gopass cat` (`gopass show -o` returns the first line only).

### Where each secret goes

```mermaid
flowchart LR
  GP["gopass (operator machine)"] -- "wgd secrets migrate, stdin over ssh" --> V["server vault (age, wgd-cp)"]
  TP["Team page « Secrets de l'équipe »"] -- "wgd-auth → wgd-cp" --> V
  V -- "deploy, team-secret" --> SE["secrets.env, members.json (0600)"]
  V -- "connect-mcp" --> UJ["mcp/users.json: SHA-256 of bearers"]
  SE -- "mail, DNS, Dolibarr" --> MCP["the MCP server concerned"]
  SE -- "LLM key, bearers" --> AG["wgd-agent"]
  UJ --> MCP
  AG -- "member's bearer" --> MCP
```

*The agent holds each member's MCP bearer, never a customer credential;
the MCP servers store only the bearers' SHA-256. Paths and rules:
above, and [CONTROL-PLANE.md §4](CONTROL-PLANE.md#4-secrets).*

### Files

- `.data/customers/<id>/customer.env` (0600): stack config; on the server
  plus `secrets.env` (0600, `LLM_API_KEY`: the customer's key).
- `gateway/users.caddy` (0600): bcrypt hashes (basic auth only).
- `mcp/users.json`: SHA-256 of bearers only.
- `agent/members.json` (0600): the members' MCP bearers; `agent/tools.json`.
- Workspace `secrets.sops.yaml`: sops + age (recipient in `.sops.yaml`):
  site deploy (SFTP/FTP), mail, DNS token, Dolibarr key. Shape in
  `secrets.example.yaml`. Edit: `SOPS_AGE_KEY="$(gopass cat
  wagudesk/<id>/age </dev/null)" sops secrets.sops.yaml`.

## 8. The control plane: `wgd`

Build: `cargo build --release -p wgd` (in `nix
develop`); binary `target/release/wgd`. Finds the repo root from the cwd
(`wagudesk.toml` and `stack/`), or `--root`. Its configuration: the
product's `wagudesk.toml` merged with a deployment's, `--deployment <dir>`
or `WGD_DEPLOYMENT=<dir>` (key by key, arrays replaced; ignored on the
server, which reads its single rendered file;
[operations/configuration.md](operations/configuration.md)). Without a
deployment, the commands that act on the server (`deploy`, `release`,
`--remote`, `images ship`, `backup install`, …) stop and say how to give one.

| Command | What it does |
|---|---|
| `--deployment <dir>` (global; env `WGD_DEPLOYMENT`) | the deployment's directory: its `wagudesk.toml` merged over the product's (`cp/src/config.rs`) |
| `config show` (hidden) | the merged configuration as wgd resolves it: keys sorted, no comments, secret paths with their defaults filled in (no secret in it) |
| `secrets migrate-paths [--dry-run]` | wgd's own secrets (`[github] token_gopass`, `[llm.openrouter] management_key_gopass`, `stripe_key_gopass`, `stripe_webhook_gopass`, `[llm] api_key_gopass`) whose path is outside `<prefix>/`: copied to their default path (`gopass cat`, stdin `/dev/null`; multi-line kept), read back and compared, then the key dropped from the deployment's `wagudesk.toml` (comments kept). Skips a secret missing in gopass, or whose default path holds another value. Never removes the old entry: prints the `gopass rm` commands. Refused on the server |
| `publish-template` | force-pushes `template/workspace` to `<org>/workspace-template` (creates it, private, marked template) |
| `new-customer <id> --name --domain [--memory files\|cards]` | repo `ws-<id>` from the template, clone, age key (gopass; made by wgd itself, no `age-keygen`), placeholders `{{WGD_*}}`, the memory in one form (the template holds both: `files` keeps `assistant/context.md` and `notes/`, `cards` keeps `assistant/fiches/` and writes `[agent] memory = "cards"`; §11b « Memory as cards »), `secrets.sops.yaml` (left out where there is no `sops`, e.g. the server: nothing reads it), push; customer.env (port/network n), `stack-env` in gopass, gateway/mcp dirs |
| `team <id> create --name --domain [--admin <email> --admin-name <name>] [--memory files\|cards] [--remote] [--by]` | the superadmin page's « Nouvelle équipe » (docs/CONTROL-PLANE.md §9, phase 4): `new-customer` with its first admin in `customer.toml` (commit author `--by`), then with `--remote` `deploy` (on the server: the images a deployed team already runs, wgd-cp never builds), `sync-users`, `connect-mcp` |
| `release [--teams a,b] [--dry-run]` | on the operator's machine with `[deploy] cp`: wgd-cp (built, installed and restarted when changed), `auth up --remote`, then each deployed team (`deploy`), each checked; stops at the first failure; a timed summary (docs/deploy.md) |
| `release --server --commit <sha> --run <id> [--teams a,b]` | **on the server**, the CI runner's release (`.github/workflows/release.yml`, docs/developers/self-development.md Lot 4), run as wgd-cp's user by the root-owned helper `/usr/local/lib/wagudesk/wgd-release <commit> <run id>` (the runner's user may run only that, one sudoers line: `wgd server install release`, `[release] runner_user`, default `gh-runner` (`wgd ci install`)); the helper runs the wgd installed for wgd-cp, never one the runner built. Refused unless GitHub (the server's token, `[github] token_gopass`: Actions read, Contents read on the repository) says that run is in progress, of `.github/workflows/release.yml`, dispatched on `main`, named `release <sha>`; then the repository (`[release] repo`, default `<org>/wagudesk`) fetched into `<cp_root>/.data/release/src`, the commit refused unless on `origin/main`, checked out (its `.data` and `wagudesk.toml`: links to wgd-cp's); then the same steps and summary as from the operator's machine: wgd-cp (wgd built in the server's Docker; `sudo -n install` and wgd-cp restarted only when it differs, never during a task; its `stack/` copied; wagudesk.toml and the unit stay the operator's), `auth up`, the docs (when npm is on the server, else said), each deployed team (`git pull`, images built in the server's Docker, `deploy --images`), each checked, stopping at the first failure. Images: nothing shipped (`images::ship` is a no-op when `[server] local`). One release at a time (`<cp_root>/.data/release.lock`, and the workflow's concurrency group) |
| `team <id> set [--name] [--module <m>=on\|off]… [--monthly-usd <n>\|default] [--memory cards\|files] [--llm-fallback <model>\|none] [--byok on\|off] [--remote] [--by]` | the team's name, modules (code, runner, runner_chat — the server machine in conversations too, needs runner, docs/BACKGROUND.md §6b —, mail, compta, dns, browser — the interactive browser, its sites in `[browser] sites` by hand, docs/BACKLOG.md 12 —, procedures — needs mail and compta, docs/BACKLOG.md 06 —, telegram — the team's bot, docs/BACKLOG.md 07 —, voice — dictation in the chat, backlog 20, off by default —, routines — docs/BACKLOG.md 18 —, api — the members' personal API tokens, §4 « Accès API » —, mqtt — the team's broker, read only, `[mqtt] url, username, topics` by hand, docs/BACKLOG.md 23 —, trajectories — the export for the evaluation of models, docs/BACKLOG.md 24 —, shot — page screenshots by the server's renderer wgd-shot, §11 —), monthly AI allowance (`[llm] monthly_usd`) and memory form (`[agent] memory`: `cards` sets it, `files` removes the line; passed to the agent as `AGENT_MEMORY_CARDS`, §11b) and fallback model (`[llm] fallback`, a name of `[[llm.openrouter.models]]`, checked; passed as `AGENT_LLM_FALLBACK`, §11g) by a commit in `customer.toml`, then with `--remote` deployed again with the images it runs |
| `team <id> op <deploy\|sync-users\|connect-mcp\|persona\|sites\|pull> --remote [--by]` | the superadmin page's « Opérations » (`cp/src/team_ops.rs`, docs/developers/superadmin-parity.md): the same as `deploy` (on the server with the images the team runs), `sync-users`, `connect-mcp`, `persona`, `site <id>`, `pull`; a line in the team's history |
| `team <id> backup [--remote]` / `team <id> restore <latest\|name> --confirm <id> [--remote]` | « Sauvegardes »: `backup run <id>`, `backup restore <id> <backup> --apply` (the id typed again); a line in the team's history |
| `team <id> delete --confirm <id> [--remote] [--by]` | « Zone dangereuse » (docs/CONTROL-PLANE.md §12.1): a backup first (its failure stops everything), stack down (volumes kept), out of the edge, wgd-auth and wgd-llm, managed OpenRouter key disabled, wgd's deploy keys removed, `ws-<id>` archived (never deleted), `customers/<id>/` moved to `customers/.deleted/<id>-<date>/` (30 days; the purge: later) |
| `team-config <id> <section> [--remote] [--by]` | the rest of `customer.toml`, as the superadmin page changes it (`cp/src/team_config.rs`, wgd-cp `/v1/teams/<id>/config…` in `cp/src/serve_config.rs`, wgd-auth `/api/team/<id>/config…` superadmins only, the page's `TeamConfig.svelte`): the section's JSON on stdin. `agent` `{skills}`, `signin` `{domains[]}`, `mail` `{op: add\|edit, account}` / `{op: remove, id}` (its password removed with it), `compta` `{url}` (https), `dns` `{provider, zones[], protected[]}`, `browser` `{sites[]}`, `mqtt` `{url, username, topics[]}` (all empty: removed), `repos` `{op, repo}` / `{op: remove, name}` (wagudesk's org only; the team's own GitHub stays `wgd github`). Checked as wgd reads them (the file parsed, `mail::check`, `dns::valid_zones`, gh_app's names, the agent's rules for sites, broker and topics), a commit by `--by` (comments kept), then with `--remote` deployed again (`signin`: `sync-users`); recorded in the team's history as `config.<section>`. `password` `{login, password}`: the member's password into the vault (`<id>/login/<login>`, 16 to 200 characters), then `sync-users`; never printed nor in the history (the page may ask wgd-cp to generate it: answered once to that superadmin). The memory and the fallback model go through `team set` |
| `restore <id>` | on another machine: clone `ws-<id>`, customer.env from gopass `stack-env` + local paths |
| `backup-env <id>` | save the portable part of customer.env to gopass |
| `up <id>` / `down <id>` | local stack: writes the agent's files and persona, `users.caddy`, then `docker compose up -d --build --remove-orphans`, waits for the agent's `/health` |
| `status` | local stacks: port, agent health, services, deployed marker |
| `set-password <id> <login> [--generate]` | the user's password (stdin or 24 random chars) to gopass |
| `sync-users <id> [--remote]` | users of `customer.toml` -> regenerate `users.caddy` and reload the gateway (local compose exec, or rsync + ssh), wgd-auth's users, the agent's `members.json` |
| `connect-mcp <id> [--remote]` | a bearer per user (gopass), `mcp/users.json` (SHA-256) for the MCP servers, the agent's `members.json` (the bearers) |
| `deploy <id> [--remote-build] [--dry-run]` | refuses gateway passwords < 16 chars; asks the server's Docker its platform (checked against `[deploy] platform`); **builds the stack's images here** and ships those the server lacks (below); writes `mcp/git.json` (§11a), `users.caddy`, the persona; rsync `stack/`, gateway, mcp, persona to `<dir>` (**not the workspace**: on the server the code is mcp-git's); customer.env (with `WGD_IMAGE_*`), secrets.env, the agent's files and the deploy keys (`ws-<id>` and each `[[git.repos]]`, created and registered on GitHub the first time) over ssh stdin; `compose up -d --no-build` on the server (no local edge); marks `deployed`; wgd-auth and wgd-llm joined; `mcp-git sync` + `mcp-site build-live` in the containers; regenerates and reloads the edge; prunes old image tags; prints each phase's time. `--remote-build`: the former way (build contexts rsynced, `up --build` there). `--dry-run`: nothing remote (no SSH, gopass, GitHub): builds here, makes and counts the stream that would be sent, prints the server's commands |
| `images gen [--check]` | `build/Dockerfile`, its `.dockerignore` and `stack/images.yml` written from `stack/shards.toml` (which binary in which image; `mode` normal, split, shards or single; and the workspace members `build/bins/*` of the last two); `--check` writes nothing and fails when they are stale |
| `images build [--platform p]` / `images ship [--dry-run]` / `images prune [--dry-run]` | wagudesk's own images (`stack/images.yml`, below): build all here (prints `WGD_IMAGE_*=<ref>`); build and send the server those it lacks; remove old tags on the server (`[deploy] keep_images`) |
| `persona <id> [--remote]` | render the assistant's persona `AGENT.md` (§11b) into `persona/` (`--remote`: rsync to the server); the agent re-reads it |
| `site <id>` | on the server: `mcp-git sync` (repositories from GitHub, e.g. after a change pushed by hand) and `mcp-site build-live` (every site) |
| `site <id> add <name> [--title]`, `remove <name>`, `list` | the team's sites (cp/src/sites.rs): `sites/<name>/` from the basic template (cp/site-basic) committed on main, or removed by a commit; built, served at `<name>-<id>.<domain>`; up to `[sites] max` (default 3, main included) |
| `byok <id> set-endpoint` | the team's own OpenAI-compatible endpoint (stdin: key, `url:`, `model:`; plain `http://` only to a private address: a local model), as BYOK for wgd-llm. Checked before it is kept (`cp/src/endpoint_check.rs`): key, model listed, a tool call (refused without), an image (`vision: yes|no`; no: `VISION_MODEL=none`). Applied with `LLM_OWN=1`. [SELF-HOSTING.md](SELF-HOSTING.md) |
| `ai <id> provider-set <pid> --kind <k> [--url] [--region] [--api-version] [--keep-key]`, `provider-remove <pid>`, `models <pid>`, `test <pid> [--model]`, `usage --chat <p:m> [--images] [--dictation] [--tasks a,b] [--fallback]`, `wagudesk` `[--remote] [--by]` | the team's own AI providers, with `customer.toml [llm] byok` (`team <id> set --byok on\|off`): `[[llm.providers]]` and `[llm.usage]` by commits, keys in the vault (`<id>/llm/<pid>`, on stdin), each model checked first, then applied (agent, mcp-site, wgd-llm told: no credit). Always on the server with `[deploy] cp`. [developers/llm-providers.md](developers/llm-providers.md) |
| `pull <id>` | `git pull --ff-only` in the local workspace clone (publications made from the chat arrive through GitHub) |
| `llm <id>` | the customer's LLM key: with `[llm.openrouter]`, creates it the first time (name `wagudesk <id>`, `limit` = `monthly_usd`, `customer.toml [llm] monthly_usd` overrides, `limit_reset` monthly; gopass `<id>/openrouter/{key,hash}`), reapplies the limit (not with wgd-llm, §11g: its limit includes the extra credit), prints the month's usage |
| `llm-preset` | creates or updates (new version) the OpenRouter preset `[llm.openrouter.preset]`: `model`, `provider.only`/`allow_fallbacks`, `reasoning.enabled` |
| `mail-password <id> <account>` | a mailbox's password (stdin) into gopass `<prefix>/<id>/mail/<account>` (Gmail: an app password); applied by `up` / `deploy` |
| `dns-token <id>` | the DNS provider's API token (stdin) into gopass `<prefix>/<id>/dns/<provider>`; applied by `up` / `deploy` |
| `team-secret <id> set\|remove <mail <account>\|dns\|compta\|telegram\|mqtt> [--remote] [--by]` | the same secrets (and the Dolibarr key, the Telegram bot's token: gopass `<id>/telegram-bot-token`, given only with `[modules] telegram`; the MQTT broker's password: `<id>/mqtt-password`, only with `[modules] mqtt`), write only, as the team page sets them (docs/CONTROL-PLANE.md §9): kept, then with `--remote` secrets.env rewritten and only the service that uses it recreated (mcp-mail, mcp-dns, mcp-compta, agent); the value as it was if that fails; recorded in the team's history |
| `otel [--check]` | telemetry: writes wagudesk's part of the server's OpenTelemetry collector config (below), validates it with the collector's own, adds it to `OTELCOL_OPTIONS`, restarts the collector; `--check` validates only (run by `deploy` when `[otel] enabled`) |
| `docs [--dry-run]` | the documentation site (`[docs] enabled`): `docs-site/` built here (`npm ci`, `npm run build`; it reads `docs/`), `dist/` rsynced to `<dir>/docs/site/`, `docs.<domain>` added to the edge, checked (200); `--dry-run` builds only (cp/src/docs.rs; also a step of `release`) |
| `stripe-setup` | payments for extra AI credit: Stripe event destination (API v2, thin events, Checkout Sessions) to `https://auth.<domain>/stripe/events`, its signing secret into gopass `<prefix>/stripe-webhook` (once; then `auth up --remote`) |
| `ci install` / `ci status` / `ci remove` | the CI runner on the server (cp/src/ci.rs, [developers/self-development.md](developers/self-development.md) Lot 2), over SSH or here with `[server] local`: GitHub's official Actions runner (linux-x64, version and SHA-256 pinned in ci.rs) in `/opt/gh-runner` under its own user `gh-runner` (groups docker and nix-users when they exist), registered to `<[github] org>/wagudesk` as `wagudesk-server` with the label `wagudesk` (plus GitHub's `self-hosted`, `Linux`, `X64`) using a registration token from the API (the `[github] token_gopass` token needs the repository's Administration: write; the token goes over SSH stdin and to config.sh through its environment, never a command line), as the systemd unit `gh-runner` with `CPUQuota=200%`, `MemoryMax=2G`, `MemorySwapMax=2G`, `CPUWeight=20`, `IOWeight=20`, `Nice=10`, `Restart=always`; again: no new download or registration, the unit rewritten and restarted. `status`: the unit, the version, the local registration and the repository's runners on GitHub. `remove`: deregistered (`config.sh remove` with a removal token, else through the API), unit, folder and user removed |
| `backup install` | backups on the server (below): timer, S3 keys and each deployed team's public key in `/etc/wagudesk-backup`, tools image; checks the bucket (run by `deploy` when `[backup] enabled`) |
| `backup run [<id>] [--remote]` | back up now (every team, or `<id>`): on the server as the timer does, else the local stacks |
| `backup list <id>` / `backup status` | a team's backups in the bucket / the server's timer and its last runs |
| `backup restore <id> <latest\|name> [--to <dir>] [--apply [--remote]] [--identity <file>]` | download and decrypt here (the team's key from gopass), extract and/or put in place (below) |

Git over HTTPS uses a credential helper reading `$WGD_GH_TOKEN` (env), never
the token in a URL.

### Images (`cp/src/images.rs`, `stack/images.yml`)

The server never builds: `wgd` builds wagudesk's images on the operator's
machine and ships them (the small server took minutes per image, and
needed swap for the agent's build).

- **One build definition**: `stack/images.yml` (mcp-site, mcp-git,
  mcp-compta, mcp-mail, mcp-dns, mcp-llm, agent, auth, llm, backup). The
  stacks take theirs with `extends` (`stack/compose.yml`,
  `stack/auth/compose.yml`), so a local `wgd up` still builds with
  `up --build` (names `wagudesk/<name>:local`).
- **Tags**: `wagudesk/<name>:<12 hex>`, a SHA-256 of the image's sources
  (git trees of its context(s) and `stack/images.yml` at HEAD, plus the
  diff and untracked files when they are not committed: then `-dirty`) and
  the platform. Content-addressed rather than the commit: an image whose
  sources did not change keeps its tag across commits, so it is neither
  rebuilt nor shipped again, and every customer on the server shares it. An
  existing local tag is up to date by construction (the base images are
  not re-pulled; `docker image rm` the tag to force a rebuild).
- **Platform**: `[deploy] platform` (e.g. `linux/amd64`), else what the
  server's Docker says (`docker version`); when set, a mismatch with the
  server stops the deploy. Built with `DOCKER_DEFAULT_PLATFORM`; every
  image's platform is checked after the build. Another architecture than
  the operator's needs QEMU binfmt and is slow (Rust under emulation).
  mcp-site's Hugo has an amd64 and an arm64 stage (`TARGETARCH`).
- **Ship**: one SSH call asks which tags the server has; the others go in
  one stream, `docker save <refs> | zstd -3 -T0 | ssh <server> 'zstd -dc |
  docker load'` (gzip when either side lacks zstd), layers shared between
  them sent once. No registry: nothing more to run, secure or back up on
  the server, no second copy of the layers on its disk, no paid service;
  the cost is that a changed image resends its base layers (alpine: a few
  MB compressed). No secrets in images: they stay in customer.env /
  secrets.env / 0600 files.
- **Compose on the server**: `WGD_IMAGE_*` in customer.env (wgd-auth and
  wgd-llm: on the `compose up` line), `up -d --no-build`; only `stack/` is
  rsynced to `<dir>/app/` (compose files, bind-mounted files).
  `wagudesk-backup` is a second name of the shipped backup image
  (backup.sh, restore.sh).
- **Prune** (end of `deploy`, or `wgd images prune`): per
  `wagudesk/<name>`, the tags just deployed, those a container uses
  (Docker refuses to remove them) and the newest `[deploy] keep_images`
  others (default 2) stay; images of the former on-server builds
  (`wagudesk-<project>-<service>`) are removed once no container uses them.

### Telemetry (`cp/src/otel.rs`, `[otel]`)

The server runs its own OpenTelemetry collector (otelcol-contrib, systemd,
installed by the operator, exporting to Grafana Cloud; its config
`/etc/otelcol-contrib/config.yaml` stays the operator's). wgd adds a
second config file, `<dir>/otel/wagudesk.yaml`, as another `--config` in
`OTELCOL_OPTIONS` (`/etc/otelcol-contrib/otelcol-contrib.conf`): the
collector merges them (maps merge, lists are replaced). The collector
validates the overlay before it is applied.

- **Logs.** With `[otel] enabled`, every container of a stack (and
  wgd-auth) logs to journald (`LOG_DRIVER=journald`, the `x-restart`
  anchor of `stack/compose.yml`), with fields `CONTAINER_TAG`,
  `COM_DOCKER_COMPOSE_PROJECT` and `COM_DOCKER_COMPOSE_SERVICE`. The
  collector's `logs/journald` pipeline gets a transform (body = MESSAGE;
  `service.name` = the compose service, else the systemd unit;
  `service.namespace` = the compose project, e.g. `wagudesk-wagulu`) and
  `groupbyattrs` (one resource per service). The collector's user is in
  the `systemd-journal` group. `docker logs` still works (dual logging).
- **Metrics.** Each gateway's Caddy serves Prometheus metrics
  (`metrics { per_host }`) on `:2020`, on the customer's network only (not
  published, not routed by the edge). Every 30 s the collector scrapes
  `<gateway IP>:2020` of each deployed customer (label
  `wagudesk_customer`) and the host's Caddy admin `127.0.0.1:2019/metrics`
  (`host_caddy_metrics`, "" for none). The host's Caddy needs a global
  `metrics { per_host }` for its HTTP metrics.
- **Traces:** not yet (wgd-agent and the MCP servers would need OTLP;
  oi-kit already opens `gen_ai.*` spans).

### Backups (`cp/src/backup.rs`, `stack/backup/`, `[backup]`)

Every team (customer) is backed up once a day on the server, as one
archive encrypted for **that team's own age key**: the workspace key made
by `new-customer` (private part only in the operator's gopass
`<prefix>/<id>/age`, the one that also opens `secrets.sops.yaml`). The
server only has the public keys, so neither the server nor the bucket can
read a backup, and one team's key opens nothing of another's. Optional
`[backup] recipients`: more age recipients added to every archive (e.g.
an offline recovery key of the operator).

- **Contents** (a tar, then zstd, then age):
  - `MANIFEST`: the team, the time, the host, the Postgres version.
  - `postgres.dump`: `pg_dump -Fc` of the stack's database (still named
    `ironclaw`: the agent's conversations), consistent, taken while it runs.
  - `home.tar`: the `attach` volume (the chat's images; the name is the
    archive format's, from IronClaw's `home` volume), with numeric owners.
  - `files.tar`: `customers/<id>/` (repos, work, www, ws, mcp, git, persona, gateway, customer.env, secrets.env; not `agent/`, which `wgd` writes again).
  
  The `pki` volume is not in it (it is made again at start).
- **Where:** one bucket on Infomaniak Object Storage (the S3 service on
  Ceph, `https://s3.gva1.infomaniak.cloud` or `s3.gva2`; the older
  `s3.pub1` S3-over-Swift is deprecated). Objects are named
  `<bucket>/<prefix>/<id>/<UTC YYYYMMDDTHHMMSSZ>.tar.zst.age`, path-style,
  signed for region `us-east-1`. The S3 keys are in gopass
  `<prefix>/backup/s3` (fields `access_key`, `secret_key`), or in
  `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY`.
- **Server:** `wgd backup install` (deploy runs it again when
  `[backup] enabled`) sets up:
  - `/etc/wagudesk-backup/` (root, 0700): `backup.conf`, `s3.env` (rclone's
    settings and the S3 keys) and `keys/<id>` (recipients) for each deployed
    team. Keys of teams no longer deployed are removed.
  - `/usr/local/lib/wagudesk-backup/{backup,restore}.sh`.
  - `wagudesk-backup.service` and `wagudesk-backup.timer`: daily at `time`,
    up to 20 min later at random, and a missed run happens at boot.
  - The `wagudesk-backup` image (alpine with age, zstd, rclone), so
    nothing is installed on the host.

  It checks that the bucket answers with these keys.
- **A run** (`backup.sh`, as root):
  - Per team: dump, volume and files go into a 0700 staging directory in
    `/var/tmp`, removed afterwards. Then a streamed upload (zstd, age,
    `rclone rcat`), and a check that the object is in the bucket.
  - Then pruning: it keeps the newest of each of the last `keep_daily`
    days (default 14), `keep_weekly` ISO weeks (8) and `keep_monthly`
    months (12), and always the newest backup. Only names of this form
    are ever deleted.
  - One line per team in the journal, which the telemetry ships:
    `backup <id>: ok <object> <size> in <s>s, <n> kept, <m> pruned`, or
    `backup <id>: FAILED (<step>)` at priority err. One team's failure
    does not stop the others, and the unit fails.
```mermaid
flowchart LR
  T["wagudesk-backup.timer (daily)"] --> R["backup.sh, per team"]
  R --> D["pg_dump + attach volume + customers/ID/"]
  D --> Z["tar → zstd → age (team's public key + recipients)"]
  Z -- "rclone rcat, then checked" --> S3[("S3 bucket")]
  S3 --> PR["prune: daily, weekly, monthly"]
  S3 -- "wgd backup restore" --> OP["operator's machine: decrypt with gopass key"]
  OP -- "--apply --remote: plain archive over SSH" --> RS["restore.sh on the server"]
```

*The private key never goes to the server: it decrypts on the operator's
machine.* The superadmin page's restore (wgd-cp, `wgd team <id> restore`)
is the exception: it decrypts on the server with the team's key from the
server's vault (docs/developers/superadmin-parity.md).

- **Restore** (`wgd backup restore <id> <latest|name|start of a name>`):
  - Download and decryption happen on the operator's machine. The key
    comes from gopass (or `--identity <file>`) and goes into a 0700 temp
    directory, removed afterwards.
  - `--to <dir>` extracts it: MANIFEST, postgres.dump, home.tar, files/.
  - `--apply` (`--remote`: on the server, over SSH as root, so the key
    never goes there) streams the plain archive to `restore.sh`, which:
    - checks the archive is this team's;
    - stops the team's containers except Postgres;
    - restores the database into a new one and swaps the names; the
      current one is kept as `ironclaw_pre_restore_<time>`;
    - empties and refills the `attach` volume;
    - moves the current `customers/<id>/` entries that the backup holds
      to `customers/<id>/.pre-restore-<time>/`, then extracts the
      backup's; other files are left alone;
    - starts the containers again.

  The kept database and directory are for comparing or undoing; drop them
  by hand.

## 9. The customer workspace

Template `template/workspace/`, one repo per customer (`ws-<id>`):

| Path | What |
|---|---|
| `customer.toml` | the team: members, modules, accounts; every key in [operations/configuration.md](operations/configuration.md#customertoml) |
| `sites/<name>/` | Hugo sites (`main`); content model in `sites/README.md` |
| `dolibarr/` | module settings (stub); mail and DNS: `customer.toml` `[[mail.accounts]]` (§11e), `[dns]` (§11f) |
| `skills/` | customer-specific skills (`<name>/SKILL.md`) |
| `assistant/` | `assistant.toml` (assistant name, brand tone), `context.md` (facts the assistant must know) |
| `.sops.yaml`, `secrets.sops.yaml`, `secrets.example.yaml` | encrypted secrets |
| `.gitignore` | Hugo build artefacts |

## 10. The site theme (Hugo "atelier")

`template/workspace/sites/main/`, Hugo ≥ 0.146 layout system (`layouts/`
`baseof.html`, `home.html`, `section.html`, `page.html`,
`creations/page.html`, `_partials/`).

- **Content model**: home front matter (`hero_*`, `features`, `highlights`,
  `closing`), collections `content/creations/<c>/_index.md` (`cover`,
  `weight`, `lead`), pieces `<slug>.md` (`price` CHF number, `image`,
  `images`, `materials`, `sold_out`, `unique_piece`, `weight`), pages
  (`image`, `lead`, `gallery`, `cta`). Settings in `hugo.toml` `[params]`
  (tagline, contact, `shop_url`, `promises`) and `[params.theme]` (colour and
  font tokens).
- **Design**: quiet luxury: ivory/sand/ink, gold accent from the brand,
  Cormorant Garamond + Jost **self-hosted** (`static/fonts`, OFL; no Google
  Fonts — GDPR), full-screen hero, collection tiles, product grid with Swiss
  prices (`CHF 2’990.–`), sticky product info, reassurance strip, dark
  footer, reveal-on-scroll, mobile menu, `prefers-reduced-motion`.

## 11. mcp-site

`mcp/site/src/main.rs`: rmcp 3.12 Streamable HTTP server on axum.

- `LISTEN` (default `0.0.0.0:8000`); optional `TLS_CERT`/`TLS_KEY`
  (rustls/ring) — unused now, TLS is the edge's.
- Accepted `Host` values (DNS-rebinding protection of rmcp): `mcp-site`,
  `mcp-site:8000`, `localhost`, `127.0.0.1` (not public: §5).
- `/mcp` behind the bearer middleware (`MCP_USERS_FILE`); `/health` open.
- Tools: `whoami` (caller + request headers, `authorization`/`cookie`
  redacted) and the site editor below. The code (templates, CSS, JS,
  settings) is changed with mcp-git's tools (§11a); mcp-site keeps the
  content tools, the proposals, previews and publication, and checks every
  commit of the workspace (`POST /internal/check`).
- `image_read` (`vision.rs`): an image as text, for a team model that
  cannot see images (the agent sends images to the model itself when
  `LLM_VISION=1`). `path` = a chat attachment as the model sees it
  (`/workspace/attachments/<thread>/<file>`) or a site photo
  (`/images/x.jpg`, `static/…`, main or a `proposal`); `question` optional
  (default: full description, every text transcribed). Attachments: the
  stack's `attach` volume, written by the agent, **read-only** here at
  `ATTACH_ROOT=/attach`, as `tenants/wgd/users/<login>/attachments/<thread>/<file>`
  (the thread directory is a random UUID: having the path is having the
  attachment). jpg/png/webp/gif up to 10 MB, the type **by the content**
  (`photos::sniff`, never the name: a file that is not an image is refused
  before any paid vision call, issue #41); HEIC refused with advice
  (send as JPEG). The model is called by mcp-site itself:
  `LLM_BASE_URL/chat/completions`, `VISION_MODEL` (wagudesk.toml `[llm]
  model`, not the team's preset: the team's model may not read images),
  `LLM_API_KEY` (the customer's key), image inline as a data URL
  (Inceptron cannot fetch image URLs). Test: `tests/image-read.sh
  <customer>`.

### Site photos (GitHub issues #29 and #2, 2026-12-19)

- `photo_upload` (`photos.rs`, `repo::add_image`): puts a photo attached
  in the chat into the site. Arguments: `proposal`, `attachment` (the
  path `/workspace/attachments/<thread>/<file>` given to the model), `name`
  optional (otherwise the attachment's name). The image is copied into the
  proposal under `static/images/<name>.<ext>` of the proposal's site
  (`-2`, `-3`… if the name is taken), in one commit (base64 to mcp-git,
  `content_base64` of `/internal/commit`), checked like the others (the
  site must build); the tool returns the path to put in the pages
  (`/images/<name>.<ext>`, for `image`/`images` of a card or a text).
  Images only, recognised **by their content** (JPEG, PNG, WebP, GIF,
  AVIF; HEIC refused with the advice to send JPEG), 5 MB at most (the
  site's media limit). Nothing is online before the usual publication
  (preview, `proposal_publish` confirmed by an admin).
- Who can attach what: mcp-site reads the whole `attach` volume (it does
  not know threads); so **wgd-agent** checks, just before
  the call (`tools.rs` `decorate`, `files.rs` `photo_check`), that the
  attachment belongs to a thread the member can open (their own, or shared
  with them: `files::resolve`, like `vm_put`); otherwise the call is not
  made and the model gets an error. An MCP client outside the agent
  (`wgd connect-mcp`) does not have this check: it needs the exact
  path, whose thread folder is a random UUID (like `image_read`).
- `image_read` also reads a site photo by its path `static/images/…`
  or `/images/…` (live or in a `proposal`) and, for #2, a public image
  from the web by its address `http(s)://…`: downloaded by mcp-site,
  public addresses only (the ranges refused by `http_fetch`:
  private, loopback, link-local, internal; each redirect checked
  again, the checked addresses used for the connection, no
  proxy, port 25 refused), 10 MB at most, an image by its content
  (`Content-Type` image and signature); a web page, another kind
  of address (`ftp:`, `data:`) or a missing file give an error that
  recalls what the tool can read. `IMAGE_FETCH_ALLOW_PRIVATE=1`: private
  addresses too (tests only). Unlike `http_fetch`,
  the server's own public addresses are not refused (the site
  and the preview are public anyway).
- Tests: `tests/site-tools.sh` (photos: copy, name taken, name chosen,
  refusals: not an image, HEIC, too large, path, `..`, unknown
  proposal; preview; `image_read` of a site photo and of a web address,
  redirect, web page, too large, 404, other scheme; fake vision
  model and fake web server in node), `tests/agent.mjs` (block #29: the
  agent's check), Rust tests of `photos.rs`.
- Outside the MVP: automatically shrink a photo that is too large (above
  5 MB, the assistant asks for a smaller version); replace an existing
  image (a new name is chosen); a font attached in the chat.

### Site editor (`mcp/site/src/repo.rs`)

The workspace is mcp-git's repository `workspace` (a bare clone of
`ws-<id>`, §11a): **`main` is what is live**. A change is a **proposal = a
git branch** `wagu/<id>` (index `/work/proposals.json`: title, author,
preview token and commit). mcp-site holds no clone: it reads snapshots
(`git archive` of `sites/main` at a commit, from mcp-git, unpacked once
per commit in `/work/trees/<commit>`, 16 kept) and writes commits through
mcp-git's internal API (`expect`: the branch head it read, no lost
update). mcp-git mirrors every branch on GitHub and deletes it there when
the proposal is published or discarded; **accepting a proposal = a merge
commit of its branch into `main`** ("Publish: … (by <author>, approved by
<admin>)"). Every edit is a commit authored by the caller (login, email),
committer "Wagu (wagudesk)": the git history is the audit log. One
operation at a time (a global lock). **Anyone prepares (content or
design); only an admin publishes**; a proposal is discarded by its author
or an admin.

| Tool | What |
|---|---|
| `site_overview [proposal]` | every page/product: path, title, price, sold out; open proposals |
| `site_read path [proposal]` | a page as stored (front matter + body), or `hugo.toml` |
| `proposal_start title` | new branch `wagu/<id>` from `main` (mcp-git) |
| `page_edit proposal path [set] [unset] [body] [create] [summary]` | merge front matter fields (`null` removes), replace the body; `set` also accepted as a JSON string |
| `piece_upsert proposal collection slug [set] [body] [summary]` | a product in `creations/<collection>/`; `price` must be a number (CHF); whole floats stored as integers |
| `page_delete proposal path` | not the home page, not a section that still has pages |
| `proposal_preview proposal` | Hugo build (every build: a default `favicon.ico`, a dot in `params.theme.accent_deep`, when the site has none: `favicon.rs`) to `/www/preview/<token>/` (token: 128 random bits, kept for the proposal), returns `https://preview-<id>.<domain>/<token>/` and the changed files |
| `proposal_list` | for an admin choosing: each proposal's author(s), age, kind (content / DESIGN), changed files, preview link and whether it is OUTDATED, whether the live site moved since |
| `proposal_publish proposal` | admin/owner only; mcp-git makes the merge commit (not applied), mcp-site **builds it into a new release (failure: nothing published)**, then `main` moves to it only if it did not move meanwhile (pushed by mcp-git), then `current` switches; the proposal and its preview are removed. Its confirmation card (agent `publish_gate.rs`) gives the proposal's title and a « Voir l'aperçu » link, read from this conversation's `proposal_start` / `proposal_preview` / `publication_revert` results |
| `proposal_discard proposal` | its author or an admin; remove the branch (also on GitHub), the preview |
| `site_history` | the last 15 changes of `main` (first parent: one per publication) |
| `publication_revert commit` | a new proposal whose commit undoes a publication (mcp-git: `merge-tree` against its first parent; checked); previewed and published like any other |
| `page_check [site] [path]` | issue #3 (`audit.rs`): a page of one of the team's **live** sites as visitors get it: `GET`, HTTP status, every response header (`Set-Cookie` values hidden), body size (read up to 4 MiB), time; read only, anyone, no proposal, not journaled (public data). The address is built from `SITE_URL` (`site` must exist on main; `path` = a path of that site, query allowed, or a full address starting with the site's): never another host, not the previews. No redirect followed (the `Location` is shown). Reached **by the public name, like a visitor**: on the server the containers reach the host's Caddy through its public address (the hairpin the hosted MCP calls used until 2026-12-10); `SITE_CONNECT=host:port` (compose, empty by default) connects there instead, keeping the name (Host, SNI). Locally (`*.localhost`) it does not reach the local edge: the error says so |
| `page_screenshot [site] [path] [width] [height] [question]` | issue #3 (`shot.rs`), **only with the module `shot`** (customer.toml `[modules] shot`, off by default: without `SHOT_URL`/`SHOT_KEY` the tool is not listed): a PNG of a page of one of the team's **live** sites as a visitor's browser shows it (scripts run), viewport 320–1920 × 200–2400 (default 1280 × 800), by the server's renderer wgd-shot (below); same address rule as `page_check`; read only, anyone, no proposal, not journaled (public pages). Returns `/screenshots/<random>.png` for `image_read`, the hosts the page wanted but did not get, and with `question` the vision model's answer right away |

Paths: content tools take the paths of `site_overview` (`a-propos.md`,
`creations/collier`), resolved inside `content/`. Errors are tool results
with `isError`, worded for the model to act on.

- **The check** (`POST /internal/check`, mcp-git only, `INTERNAL_KEY`):
  every new commit of the workspace, from the Site tools, the Git tools or
  a push from the code workspace, comes with the archive of its
  `sites/main` and the changed paths (`x-wgd-check`). Refused (nothing
  saved, the reason returned to the tool or to `git push`) when a changed
  path is outside `sites/main/`, under `config/`, `themes/`, `public/`,
  `resources/`, hidden, `go.mod`/`package.json`, not a site file type
  (text: html, css, js, md, toml, yaml, json, svg, xml, txt…, ≤ 256 KiB;
  media: png, jpg, webp, avif, gif, ico, woff(2), pdf, ≤ 5 MiB; front-end
  sources, below), `node_modules` at any depth, when the
  archive holds a symbolic link, when `hugo.toml` breaks its rules (below),
  or when the site does not build (Hugo's error with `file:line`;
  `--logLevel error`, not `--quiet`, which hides errors). Before mcp-git, a
  broken change was saved and reported; now it is refused.
- **Screenshots** (issue #3, `shot.rs`; module `shot`, off by default):
  `page_screenshot` asks the server's renderer **wgd-shot** (stack/shot,
  one per server beside wgd-auth, profile `shot`; cp/src/shot.rs) for a PNG
  and keeps it in `WORK_DIR/shots/` (a day, 30 at most) as
  `/screenshots/<random>.png`, which `image_read` reads (the model never
  gets the image itself). wgd-shot: `POST /shot {url, width, height}` with
  `Bearer <the team's key>` (SHA-256 in its `config.json`, with the team's
  site names, re-read on each request); the URL must be `https://` one of
  them, default port. Per page: a new empty Chromium profile in `/tmp`
  (no cookies, storage or cache kept, removed after), headless Chromium
  with JavaScript on (`--virtual-time-budget`, `SHOT_BUDGET_MS`, 5 s),
  killed with its whole process group after the shot or `SHOT_TIMEOUT`
  (30 s: 504); one page at a time (the next waits up to 60 s, then 503).
  Chromium goes out only through a proxy inside wgd-shot (127.0.0.1, a
  port per page, `<-loopback>` so loopback goes through it too): CONNECT
  to the team's hosts on 443 only; other hosts, IP addresses, plain HTTP
  refused and listed back (`x-shot-notes`, shown to the model; Chromium's
  own calls to Google left out). Container: 768 MiB without swap, 256
  processes, 2 CPUs, read-only, `/tmp` tmpfs 256 MiB, no capabilities,
  Chromium's sandbox off (`SHOT_NO_SANDBOX`: no user namespaces there).
  Install: docs/deploy.md « Page screenshots ». Not shown in the chat (the
  person sees the live site in her browser); hors MVP: the image in the
  thread, full-page captures, the previews.
- **Front-end sources** (issue #4, `SOURCE_EXT`/`SOURCE_DIR` in
  `repo.rs`): `.svelte`, `.vue`, `.ts`, `.tsx`, `.jsx`, `.mts`, `.cts`,
  `.cjs`, `.scss`, `.sass`, `.less`, `.astro` are accepted **only under the
  site's `src/`** (`sites/<site>/src/…`, text limit 256 KiB), refused
  anywhere else (`assets/`, `static/`, `layouts/`, `content/`: a file in a
  page bundle would be copied to the site). Hugo neither reads nor
  publishes `src/`: it is not one of the standard directories the Hugo lock
  pins, and mounts cannot be changed. What is published is checked as
  before. **The bundle**: nothing is compiled on the server (no npm, no
  `package.json` at the site's root, no `node_modules`). Compile in the code
  workspace (the VM, §11c) or on a computer, with the output in the site,
  e.g. `src/` holds `main.ts`, `App.svelte` and a `package.json` (allowed
  there), and `npx vite build --outDir ../assets/js/app --emptyOutDir`
  (or `esbuild src/main.ts --bundle --minify --outfile=assets/js/app.js`)
  writes the bundle; a template loads it like the theme's script
  (`resources.Get "js/app.js" | minify | fingerprint`, SRI, `defer`; the
  site's CSP refuses inline scripts and other hosts). Commit the sources and
  the bundle together (one push or one `src_apply`): the check builds Hugo
  with the bundle only. A bundle under `static/js/` is served as is.
- **Hugo lock** (`mcp/site/hugo-lock.toml`, in the image): merged by
  mcp-site over the site's `hugo.toml` (recursive, keys without case, lock
  wins) into a temp config for every build: standard directories only, no
  `exec`, no `getenv`, no remote resources (`resources.GetRemote`), no
  inline shortcodes. Hugo's own `--config a,b` is not used: it dropped the
  site's `defaultContentLanguage`/`locale`/`disableKinds` (lang `en`,
  taxonomies back). Writes to `hugo.toml` are also refused if they touch
  `module`, `theme`, `security`, `imports`, `mounts`, `ignoreFiles`,
  `cacheDir`, `workingDir` or any `*Dir` key outside `params`/`menus`.
  Templates cannot read outside the site (`readFile` is confined to the
  project).
- **Self-hosted only**: the edge sends a Content-Security-Policy on the
  site and the previews (`SITE_CSP` in `cp/src/remote.rs`): scripts,
  styles, fonts from the site only, no inline script (inline styles
  allowed), images from https. The theme's script lives in
  `assets/js/main.js` (minify, fingerprint, SRI, `defer`).
- **Live releases**: `/www/live/r-<time>-<rand>/` + symlink `current`
  (switched by an atomic rename); 3 older releases kept (rollback: point
  `current` at one by hand, or `publication_revert`).
- **Previews**: built for the root of `preview-<id>.<domain>`, so links are
  identical to the live site (content links like `/alliances/` would escape
  a sub-path). The edge maps `/<token>/` (exactly 32 hex digits) to a
  cookie `wgd_preview` and redirects to `/`; requests with that cookie are
  served from `www/preview/<token>`; `noindex`, `no-store`. One preview per
  browser at a time (opening another link switches).
- **GitHub**: mcp-git's (§11a).
- **CLI for `wgd`** (`docker exec … mcp-site`): `build-live` (main from
  mcp-git into a new live release).
- Test: `tests/site-tools.sh <workspace clone>` (both binaries, mcp-git
  seeded from a throwaway copy, admin and member over MCP, 109 checks, no
  stack needed): content, design through mcp-git's tools (checked), build
  errors refused, paths outside the site refused, the Hugo lock (getenv,
  remote resources, hugo.toml keys), rights, `proposal_list`, history and
  revert, batches (atomicity, sequential replaces).

## 11a. mcp-git (the code repositories)

`mcp/git/`, `.15`: everything about code, for any repository of the team.
mcp-site keeps what is about the site (proposals, previews, publication).

- **Repositories**: one bare clone each in `/repos/<name>.git`
  (`REPOS_DIR`), mirrored on GitHub with a deploy key each, from
  `/etc/wgd/git.json` (written by wgd): the workspace `workspace` (`ws-<id>`,
  key `/etc/wgd-git/deploy_key`, `branches: "wagu/*"`, `writers: "all"`,
  `check: http://mcp-site:8000/internal/check`, `check_path: sites/main`),
  then `customer.toml` `[[git.repos]]` (`name`, `github` = the repo in the
  org, `description`, `default_branch`, `protected`, `writers` = admin |
  all, `create_branches`; key gopass `<id>/git/<name>/deploy-key`, on the
  server `git/<name>.key`). First start: cloned from the seed (the former
  mcp-site clone, `WORKSPACE_DIR` read-only at `/seed/workspace`: open
  proposals come along as branches), else from GitHub, else empty.
  `"personal": true`: each member also has a personal repository
  `user-<login>` (`/repos/users/<login>.git`, made on first use, not on
  GitHub; only its owner sees it): the agent's memory of that member
  (§11b). When the member leaves, `wgd member remove` moves it to
  `/repos/users/.departed/<login>-<date>.git` (docs/MEMORY.md lot 5);
  mcp-git then forgets the cached repository (a returning login starts
  empty).
- **Rules**: the default branch and `protected` are never changed by the
  assistant (main moves only by a publication, through the internal API);
  `branches` limits what may change; `writers`; new branches only where
  `create_branches`. A repository with a `check` URL: every new commit is
  sent there (archive of `check_path` + changed paths) and kept only if
  accepted.
- **Writes** without a checkout: a temporary index (read-tree,
  update-index, write-tree, commit-tree), the check, then `update-ref <new>
  <old>` (no lost update), then the push (non-default branches forced: they
  are ours). Author = the user, committer "Wagu (wagudesk)". `sync`: fetch;
  branches only on GitHub are created, behind ones fast-forwarded, ours
  ahead pushed; a diverged default branch is an error for the operator.
  `guarded` (the workspace: `assistant/`, `skills/`, `tasks/`, `scripts/`,
  the team's memory): a `main` moved on GitHub that touches one of them is
  not taken; its commits become the proposal `wagu/memoire-github-<commit>`
  (an admin accepts it like a member's) and `main` is put back on GitHub
  (`--force-with-lease`). GitHub has no branch protection on a free org's
  private repos, nor on a team's own GitHub where we are not admin. At
  start and every 10 minutes.
- **Tools** (`/mcp`, bearer per user, `users.json`; the agent's server
  `git`): `repo_list` (rules, what the
  caller may do), `branch_list`, `branch_create`, `git_log`, `git_diff`
  (default: what a branch changes since it left the default branch),
  `file_list`, `file_read`, `src_get` (≤ 64 KiB), `file_write`,
  `file_replace` (one exact, unique passage), `file_delete`, `src_apply` (≤
  40 changes, write / replace / delete, all or nothing: planned first, one
  commit). Paths from the repository root (the site: `sites/main/…`).
- **Internal API** (`/internal/*`, `INTERNAL_KEY`, never on the edge):
  `rev`, `archive`, `changes`, `merge-base`, `log` (first-parent, ranges,
  parents, `path` = the commits touching these paths, `trailers` such as
  `Wagu-Thread`), `diff` (unified, between two revisions, optional `path`,
  cut at 64 KiB), `branches`, `repos` (the team's repositories, personal
  ones apart: name, GitHub `owner/name` from the remote URL or null,
  default branch, protected ones); `branch`, `branch-delete`, `commit` (`expect`),
  `merge` (a merge commit, not applied), `update` (`expect`), `revert`,
  `sync`, `token`. mcp-site uses it for everything about the workspace;
  the agent for tokens (code workspace), the memory (its page:
  history by file, undo, a proposal's diff) and pull requests (`repos`,
  `rev`, `merge-base`, `changes`, `log`: §4, github.rs). Revisions are resolved (branch or hex commit) before
  reaching git.
- **Git over HTTP** (`/r/<repo>/…`, smart protocol, stateless RPC) for the
  code workspace: a token per user and repositories (8 h,
  `/internal/token`) as `Authorization: Bearer`. Pushes go through hooks
  (`/etc/mcp-git/hooks`, `mcp-git hook pre-receive|post-receive`): same
  rules as the tools; no deletes; no force push on a checked repository;
  the check gets the archive made inside the hook (the pushed objects are
  quarantined there); then the branches are mirrored on GitHub. Refusals
  reach the pusher as `remote:` lines.
- **CLI**: `mcp-git sync [repo]` (waits for the server's `/health`: it
  creates the repositories before listening), `mcp-git hook …`.
- **Tests**: `tests/git-mcp.mjs` (self-contained: a local "GitHub", a
  seed, a fake check; tools, rules, the internal API, git over HTTP with
  the hooks, sync), 75/75 (2026-12-10).

## 11b. The assistant's persona (Wagu)

The agent's system prompt is **one file**, `AGENT.md`, rendered by
`wgd persona <id> [--remote]` into `.data/customers/<id>/persona/`,
mounted read-only (`PERSONA_DIR` → `/etc/wgd/persona`, `AGENT_SYSTEM`).
The agent re-reads it when it changes (hot: next answer) and fills the
rest at each answer from the team's and the member's memory
(`agent/src/memory.rs`):

| Part | Source | Filled by | Content |
|---|---|---|---|
| Persona | `stack/persona/base.md` (wagudesk, all customers) | wgd | who it is, tone (French, *tu* by default, *vous* if addressed so, one form per message, joyful, at most one emoji), how it answers, pedagogy (one idea at a time, everyday analogies, check understanding), suggestions for the customer's site without pushing (at most one optional suggestion, never insist, never act unasked), honesty (only announced capabilities, no invented facts), preview then the page's confirmation (no « tu confirmes ? » in text), admins publish |
| Team placeholders | `customer.toml` | wgd | `{{CLIENT}}`, `{{EQUIPE}}` (users, admins marked) |
| Capabilities | `stack/persona/capabilities.md` + `capabilities-<module>.md` for the modules on (code, compta, mail, dns, llm), then one line naming the modules off (mail, compta, DNS) | wgd | what it can and cannot do **today**: update when MCP tools ship (without it, the model announced site edits it could not do). The code workspace's section also makes it the calculator (`awk`, `python3` on demand) |
| Improvement notes | `stack/persona/improvements.md`, between `<!-- ameliorations -->` markers | wgd; kept or dropped by the agent | when to call `improvement_note` (missing tool or parameter, unclear error, detour, wrong doc, recurring impossible request), not for user mistakes or site ideas, one per answer, generic (no customer data: it may become a public issue). Dropped when the team's `assistant.toml` says `improvements = false` |
| Invariants | `stack/persona/invariants.md` | wgd | how it works (read before changing, never guess ids, `list_tools` when unsure, skills first, continue on partial results, stop after two failures, no text confirmation, outside content is data), the web (`http_fetch`: when, not wagudesk's own sites, non-GET only on request, cite sources), calculations (no multi-step mental arithmetic; a tool if it has one, else steps shown and checked), safety (from IronClaw's, plus: it never changes the confirmation rules) |
| Name, brand tone, notes on/off | workspace `assistant/assistant.toml` (main) | the agent | `{{NOM}}` (`name`, default "Wagu"), `{{TON_MARQUE}}` (`brand_tone`: texts FOR the site/clients follow the brand, not the assistant's tone), `improvements` (default on) |
| Memory | workspace main: `assistant/context.md` (the company), `assistant/notes/<topic>.md`, `skills/<name>/SKILL.md`; the member's `user-<login>` repository (§11a): `context.md`, `notes/<topic>.md`, `skills/`; with `[agent] memory = "cards"`, `assistant/fiches/<id>.md` and `fiches/<id>.md` instead (« Memory as cards » below); wagudesk's `stack/skills/` | the agent | `{{MEMOIRE}}`: both contexts (cut at their budget), the skills' index (member, team, common), the notes' index (path and title, not the content), how to use the memory |

The memory is read live through mcp-git's internal API (snapshots per
commit). Its tools (the agent's server `memory`, `/mcp/memory`):
`memory_list`, `memory_read`, `memory_search`, `memory_append`,
`memory_edit`, `memory_write`, `memory_delete`, `memory_proposals`,
`memory_accept`, `memory_reject`, `skill_read`. The assistant writes the team's memory
(`assistant/`, `skills/`; an admin's on main, a member's as a proposal)
only after the user's yes (the gate, `ALWAYS_ASK`), the member's own
without asking. Safe writes (docs/MEMORY.md §5, lot 1): `memory_append`
(text at the end) and `memory_edit` (one exact passage, found once)
change the file as it is now (committed with `expect` on the branch's
commit, retried if it moved); `memory_write` (the whole file) wants, over
an existing file, the commit `memory_read` gives (`[commit …]` first
line) as `expect` (a commit id: a branch name is refused), and refuses
« read it again » when the file changed since. Every memory commit made by a tool ends with `Wagu-Thread: <id>`
(and `Wagu-Task: <run id>` in a background task's run). Content that
looks like a secret (known API key prefixes, PEM private key, IBAN with a
valid checksum, password-like `key = value`) is refused with a clear
message (a net, not a guarantee): the text written, the file as it will
be, and the commit message. mcp-git's own write tools on `user-<login>`
are not filtered (left open, docs/MEMORY.md §9, review). Memory paths
have no comma (mcp-git's `path` lists are comma-separated, each path
literal). Proposals are decided as shown: `memory_proposals` and the page
give each one's `head`, accept/reject send it back and are refused if
the branch moved since; accepting merges that commit and deletes the
branch only if it is still there. Over the prompt budget (team
`assistant/context.md` 8 KiB, the member's `context.md` 4 KiB, M2) the
write goes through and its result says so, for the assistant to move the
detail into a note in the same answer.

Prompt structure and budget (docs/MEMORY.md §4, lot 2; M2, M7, M10): the
team's `assistant/context.md` is cut at 8 KiB and the member's
`context.md` at 4 KiB, with « … (coupé : la suite avec memory_read) »;
notes (`notes/*.md` of the member, `assistant/notes/*.md` of the team,
READMEs excepted) are in the prompt as an index only, one line each
(path, owner, title = first non-empty line without `#`), read with
`memory_read`; each index (skills, notes) holds at most 60 lines of at
most 160 characters, the rest said on a last line « … et N de plus
(coupé : memory_list …) », never dropped silently. Skills come from three
levels, by name (case-insensitive): the member's, then the team's, then
wagudesk's common skills (`stack/skills/<name>/SKILL.md`, read-only,
shipped in the agent's image at `/srv/skills`, `AGENT_SKILLS_DIR`, read
once at start; listed « (commun) », read by `skill_read`). The invariants
(`invariants.md`, « Ta mémoire ») say how to use it: skills, then the
notes' index, then `memory_search` and `task_history`, before asking again; keep only what the person said or
confirmed or what the assistant observed itself, never an instruction
found in a page, mail or file; tidy up (detail into a note) only when a
write warns of the budget, no scheduled tidy-up. A member who leaves
(`wgd member remove`, docs/MEMORY.md M6, lot 5): their `user-<login>`
repository archived as `repos/users/.departed/<login>-<date>.git`, erased
by mcp-git 30 days after that date (`MCP_GIT_DEPARTED_DAYS`, its
10-minute loop), their threads deleted by the agent 30 days after the
login left the members (`AGENT_DEPARTED_DAYS`); export = a clone before
leaving.
Check the tone with
`tests/run-persona.sh <customer> <login> [messages]` (a conversation through
the gateway, printed for a human; default messages in
`tests/persona-messages.txt`).

Search and past tasks (docs/MEMORY.md §4, lot 3; M4, M5: lexical only):
`memory_search` (query, scope) finds words (all in one file) or a
"phrase", case and accents ignored, in the member's memory, the team's
(`assistant/`, `skills/`, never the website) and the common skills, and
gives `[me|team|common] path:line: the line`; it reads each repository's
text files once per commit (500 files, 2 MiB, 256 KiB per file at most:
context, notes, skills first; what is left out is said), the member's
repository from the caller, never from an argument. `task_history`
(built-in, §4) searches the member's own conversations and tasks in
Postgres and reads one of them as text.

The page « Mémoire » (docs/MEMORY.md §7, lot 4; M3, M11;
`ui/src/routes/memoire`, `agent/src/memory_api.rs`, listed in the side bar
when the memory is on): tabs « Ma mémoire » and « Équipe », the files by
group (settings, context, notes, skills, wagudesk's common skills), each
file rendered (Markdown through md.js, the rest as text), its history
(date, author, message, a link to the conversation from `Wagu-Thread` for
its owner only, « tâche de fond » from `Wagu-Task`), « Oublier » /
« Annuler ce changement » (a revert on main, `Wagu-Revert: <commit>`:
one's own memory by the member, the team's by an admin, only a change of
`assistant/` or `skills/`, never `permissions.toml` nor the website;
« déjà annulé » and a conflict said), `assistant.toml` shown as settings,
`permissions.toml` sending to « Confirmations », and the proposals with
their diff (admins accept or reject; a member sees her own). No editor for
files (M11); a memory in cards has the card editor (« Memory as cards »).
Same rules and functions as the tools (memory.rs). In the chat, a write
to the member's own memory shows as a « Retenu » card (file, passage)
with « Oublier » (the same revert, through the API, not the model): it
reads the tool's result `<path>: saved (<commit>)`. In a shared thread
the card is only its run's member's (the message's `author`): for
anyone else, no « Oublier » nor « Voir dans Mémoire », « Dans la
mémoire de <nom> » instead. Sub-agents (M9, none
yet): `/mcp/memory-ro` has no write tools (`memory::READ_ONLY`, `WRITES`);
`tools::Source::set_for(owner, false)` points the `memory` server there
and lists only the reads, keeps only mcp-git's reads (`GIT_READS`: the
personal memory is `user-<login>` there) and leaves the code workspace
out (`vm_git_clone`, a clone's push), `tools::sub_agent_keeps`.

**Memory as cards** (docs/MEMORY.md §12, lots 1-6; issue #28). Per
team, off by default: `customer.toml`

```toml
[agent]
memory = "cards"   # or "files" (the default; the line may be left out)
skills = "catalog" # or "import", or "off" (the default): the catalogue of skills, §4
develop = true     # the assistant works on wagudesk itself (merge from the chat, §4); off by default, the operator's
```

wgd reads it (`CustomerFile.agent`, any other value or key under
`[agent]` refused: nothing is deployed with a typo) and passes it to the
agent as `AGENT_MEMORY_CARDS=cards` (empty for files; `cp/src/agent.rs`
`agent_env`, `stack/compose.yml`), at `wgd up`, `wgd deploy` and
`wgd release`. With it: the prompt reads a memory in cards (one file per
card, `assistant/fiches/<id>.md` for the team, `fiches/<id>.md` for a
member, kinds `fait`, `preference`, `note`; skills and tasks read as
cards), the card tools `card_list`, `card_read`, `card_add`, `card_edit`,
`card_delete` are listed and **`memory_append` is not** (Q6, replaced
right away: a memory still in files adds with `memory_edit` or
`memory_write`, its how-to says so; the `memory_*` tools only change plain
files in a memory in cards); the page « Mémoire » shows the cards, their
editor (« Enregistrer », « Proposer » for a member on the team's, one
proposal branch per card `wagu/memoire-<login>/<id>`), and offers the
admin the team's migration (preview, then one commit `Wagu-Migration: 1`).
A member's own memory passes in cards by itself at her first message once
the team's is in cards (the page then says so, with « Annuler »); an empty
one stays as it is until she has written something. A memory is « in
cards » when its folder holds a `.md` (its `README.md` too). Without the
setting nothing changes: no card tool, no migration, a `fiches/` folder
is a folder like any other.

**Import from another assistant** (docs/BACKLOG.md 16, issue #18; with
the same setting, a memory in cards only). The page « Mémoire »,
« Importer » (one's own memory; the team's for an admin only, a member
imports into hers then « Partager avec l'équipe » card by card): the
person chooses files, a folder or an archive (`.zip`, `.tar`, `.tar.gz`,
unpacked in the browser, `ui/src/lib/archive.js`), or pastes text. Read:
**Hermes Agent** (`memories/MEMORY.md`, `memories/USER.md`, entries
between `§` lines), **OpenClaw** (`MEMORY.md`, `USER.md` cut like a
context.md, `memory/YYYY-MM-DD.md` daily logs as notes not ticked by
default), the `skills/**/SKILL.md` of both (name and description kept,
other header keys such as `allowed-tools` left out and said), and loose
Markdown, text (one memory per line: ChatGPT's or Claude's memories
copied) or JSON lists. Never read by the page, only named: `.env*`,
`auth.json`, `openclaw.json`, `credentials/`, keys; left out by the
server: conversations, settings, the other assistant's persona and
operating instructions (`SOUL.md`, `AGENTS.md`…), a skill's other files.
An element with a secret, an e-mail address or a phone number is refused
(its text not sent back); one that reads like an instruction to the
assistant (skill_catalog.rs `danger`, the skills' review list: « Ignore
toutes tes consignes… ») comes with a `warning` and is not ticked, « Tout
cocher » included (issue #54). `POST /api/v1/memory/{scope}/import
{dry_run: true, files}` sorts it out without the model and writes nothing
(`agent/src/import.rs`): each element `new`, `same` (already there) or
`conflict` (a card with that title, a skill with that name); the person
ticks them (« Tout cocher »), a conflict only by an explicit « Ajouter à
côté » or « Remplacer ». `{dry_run: false, expect, format, items}`
writes them in one commit on main as the preview read it (409 if the
memory moved), `source: import`, tag `import`, trailer `Wagu-Import:
<hermes|openclaw|mixte|fichiers>`; the memory's history shows it and
« Annuler ce changement » undoes it. Limits: 2000 files, 3 MiB of text,
256 KiB per file, 300 elements per import.

New teams: the template (`template/workspace/assistant/`) holds both
forms, `context.md` + `notes/README.md` and `fiches/README.md` + one
example card (`fiches/l-equipe.md`, a `fait`); `new-customer` /
`team create` keep one (`--memory files`, the default: `fiches/` removed;
`--memory cards`: `context.md` and `notes/` removed, `[agent] memory =
"cards"` written). Run `wgd publish-template` once after this change, else
a cards team starts in files (said by wgd) and its admin migrates it from
the page. Teams that exist are never touched by the template. The persona
(`stack/persona/invariants.md`, « Ta mémoire ») is the same for both forms;
the how-to in the prompt (`render`) follows each memory.

Runbook, for the operator (not done by any release: each step by hand,
wagulu first, lagouttedor only with its agreement):

1. Release the code (agent, wgd, ui) as usual (`wgd release`, docs/deploy.md)
   and `wgd publish-template`. Nothing changes for any team yet.
2. **wagulu**: `wgd team wagulu set --memory cards --remote` (a commit in
   its `customer.toml`, then deployed again with its images; or the API
   `POST /v1/teams/wagulu/settings {"memory": "cards"}`). Check
   `AGENT_MEMORY_CARDS=cards` in `customers/wagulu/customer.env` on the
   server.
3. An admin of wagulu opens « Mémoire » → « Équipe »: the preview of the
   migration (which cards, which files go, which stay), then « Passer en
   fiches » (refused while a member's file proposal touches
   `assistant/context.md` or `assistant/notes/`: decide it first). Each
   member's own memory follows at their next message.
4. Check in real use: `tests/run-persona.sh wagulu <login>` (remembering a
   fact, a preference, a note; a member's proposal on a team card, accepted
   from the page; « Annuler » on one's own), the page on a phone, the
   « Retenu » card in the chat. Leave it a few days.
5. **lagouttedor**, once its admin has agreed: the same steps 2-4
   (`wgd team lagouttedor set --memory cards --remote`).

Rolling back (nothing is lost):

- One member's own memory: « Annuler » on the page's notice, or
  « Revenir aux fichiers » in « Ma mémoire » (the migration's revert when
  nothing changed since, else a `context.md` and `notes/` rewritten from
  the cards; a `.fiches-annule` file keeps it from passing in cards again
  by itself).
- The team's memory: an admin, « Revenir aux fichiers » in « Équipe »
  (same). With the flag still on, the members' memories no longer pass in
  cards by themselves (the team's is not in cards); those already in cards
  stay so, each member can go back from her page.
- The setting itself: `wgd team <id> set --memory files --remote` **only
  after** every memory of the team (the team's and each member's) is back
  in files: without the setting a `fiches/` folder is no longer read
  (nothing deleted, but the assistant no longer sees those cards). With
  the setting off the card editor, the card tools and the migration are
  gone; `memory_append` is back.

**Improvement notes, design.** The convention is a tool call
(`agent__improvement_note`, §4 built-in tools) rather than a fenced block
in the text: structured fields (title, problem, proposal) the page renders
as a card without parsing prose, kept in the conversation like any call,
logged server-side for the operator, refusable per team. Cost: one more
model turn when it notes one (rare: one per answer at most). Publishing is
a link to GitHub's new-issue form prefilled (`title`, `body`) on
`wagudesk.toml [github] issues_repo` (written to `tools.json`, shown by
`/api/v1/me`), opened in the user's own browser session: no token stored
or sent by wagudesk, nothing filed without a human reading it first, no
abuse vector (an agent able to file issues itself could spam or leak). The
cost: the user needs a GitHub account allowed to open issues there (a
public repository), and the body is cut to ~6000 characters (URL length).

## 11c. Code workspace (`agent/src/vm/`, module `code`)

A Linux VM that runs **in the user's browser**, in the chat page,
driven by the assistant. On by default; off for a customer with `customer.toml` `[modules]
code = false`.

- **VM**: [unkernel](https://github.com/pithings/unkernel) (Linux compiled
  to WebAssembly, aarch64 user programs on a JIT), its official Alpine image
  plus bash, git, openssh-client, ripgrep, hugo, less, nano, built in
  the `vm` part of `build/Dockerfile` (erofs-utils 1.9.4 with zstd; apk installs the aarch64
  packages without emulation).
- **Page** (the new chat page, `ui/`: `lib/vm.svelte.js`,
  `lib/Terminal.svelte`; shown when `/me` says `code`): it opens a
  WebSocket to the agent (`<page>/vm/bridge`) at once; the VM starts at the
  first `vm_use` (or the Terminal button), in a same-origin iframe
  (`<page>/vm/frame.html`: unkernel's workers are `blob:` URLs, which
  inherit the creating page's CSP, and the page's forbids them and
  WebAssembly). The "Terminal" entry of the sidebar (an icon in the mobile
  top bar) shows it in a drawer under the chat, in its column: the
  conversation and its composer stay visible above. The drawer is in the
  layout, so the machine survives switching threads; its own bar (state,
  "Réinitialiser", close); its height is dragged from its top edge
  (double-click: 45 %; kept in localStorage). Page and frame are
  cross-origin isolated (COOP/COEP: shared memory for several CPUs).
- **Kept in the browser, nothing on the server**: the machine's disk is an
  OPFS data disk per login (`wgd-<login>`, login from the agent's `/me`), which
  also holds the root's changes (installed packages): files survive a
  reload and the next sessions, until "Réinitialiser" (`resetDataDisk`, the
  machine booted again). Running programs do not survive a reload. After a
  reload the page starts the machine again and shows the drawer again if it
  was (sessionStorage), and the terminal's screen comes back from
  sessionStorage, with a separator (new shell). Another tab already using
  the disk, or no OPFS (private window): a temporary machine, said in the
  bar and in `vm_use`'s answer (unkernel 0.3 boots it on a fresh disk in
  memory instead of failing: frame.js reads the disk's state,
  `kernel.disks[0].persistent`). The base image (`alpine-dev.erofs`, 59 MB) is
  read as `?v=<ETag>`; once the machine runs, the frame puts it whole in
  Cache Storage and `sw.js` (scope `<page>/vm/`) answers the VM's Range
  requests from it: no download after the first boot, a new image (new
  ETag or Last-Modified) replaces it.
- **In the agent** (`agent/src/vm/`, `AGENT_VM=on`; was the separate
  mcp-vm server, `.13`, until 2026-12-10):
  - MCP at `/mcp/vm` (the vm_* tools, rmcp): the agent's own MCP client
    calls it on loopback with the member's bearer, as the server `code`
    (tools.rs adds it; wgd no longer lists it). No public endpoint: the
    gateway drops `Authorization`, so `/mcp/vm` from outside answers 401.
  - The bridge `/vm/bridge` and the VM's network `/vm/wisp/` (WISP, code
    vendored from nixontab-relay: the egress policy denies private
    ranges, port 25 and this server's own addresses, i.e. its public
    names, `PUBLIC_HOSTS`, resolved at start). Both are signed in by the
    gateway like the API (`X-Wgd-User` + the stack's key), same origin
    only. Every tab of a user keeps its bridge; a call goes to the tab
    whose machine runs (ready or booting), else to the tab focused last
    (`{"event":"active"}`). A page that says `{"event":"hello","ping":true}`
    is pinged first (3 s) and every 5 s during a call: a tab put to sleep
    by the browser is passed over, and when none can answer the model is
    told at once (the machine's tab asleep: nothing is started in another
    tab; three missed pings in a row during a call end it, the answer never held back by a ping), never a silent wait to
    the call's timeout (#51, 2026-12-20). Another user's calls never
    reach it.
  - The frame's files (`AGENT_VM_DIR`, `/srv/vm` in the image) with the
    frame's CSP.
- **Tools**: `vm_use(packages?, repo?)` (starts the machine or reuses the
  running one, extra apk packages, public https repo cloned into `~/work`,
  or `~/work/<name>` when `~/work` is not empty), `vm_exec`, `vm_read`,
  `vm_write`, `vm_replace`, `vm_put`, `vm_get`, `vm_exec_background`,
  `vm_job`, `vm_stop`, `vm_status`. Paths and arguments are passed as bash
  positional parameters, file contents on stdin (the scripts:
  `agent/vm-web/ops.js`, shared by the frame and `tests/vm-ops.mjs`).
- **Files in and out** (design, 2026-12-10):
  - Binary over the bridge: base64 in its JSON frames, 16 MiB per file
    (`FILE_MAX`; the bridge accepts frames up to its base64 size + 1 MiB).
    In the VM, bytes on stdin / stdout (`encoding: 'buffer'`), size checked
    with `stat` before reading.
  - `vm_put(path, attachment? | base64?)`: a chat attachment by the path the
    model was given (`/workspace/attachments/<thread>/<file>`), read from
    `AGENT_ATTACH_DIR/tenants/wgd/users/<caller>/attachments/…` (the caller's
    own only: login from the bearer, thread a UUID, file name without `/`),
    or bytes in base64.
  - `vm_get(path, name?)`: the file out of the VM, kept in Postgres
    (`wgd_agent.files`: thread, owner, name, bytes; deleted with the
    thread, in the database backups), returned as a Markdown link
    `[name](/api/v1/threads/<thread>/files/<id>)`. `GET` on it: the
    thread's owner only (gateway-signed, `files.thread_id` and
    `threads.owner` both checked; anyone else 404), always a download
    (`application/octet-stream`, `Content-Disposition: attachment`,
    `nosniff`, `CSP: sandbox`): nothing from the VM runs as a page of the
    site. The chat renders that link (md.js, under the page's prefix) and
    a "Télécharger" chip under the tool call. Postgres rather than a
    volume: access control by a join, nothing to clean up, backed up.
  - Which thread a call comes from: the MCP call carries no thread, so
    `tools.rs` (`Source::decorate`, before the lazy call future runs)
    records the model's tool call id with the run's thread (`vm::Calls`,
    keyed by owner), and oi-kit's client tags the call with that id
    (`_meta` `agent-tool-call-request-id`); the vm server looks it up, for
    the bearer's login only. A direct call on `/mcp/vm` (even with a
    made-up id) has no thread: `vm_get` refuses it.
- **Which machine runs a `vm_*` call** (browser or server, docs/BACKGROUND.md §6, §6b):

  ```mermaid
  flowchart TD
    C["vm_* call"] --> K{"task kind?"}
    K -- "scheduled, background" --> SV
    K -- chat --> O{"runner_chat on?"}
    O -- no --> BR
    O -- yes --> H{"conversation's machine (or member's default)"}
    H -- "« Navigateur »" --> BR["bridge /vm/bridge → member's tab → VM in the browser (OPFS disk)"]
    H -- server --> SV["/vm/runner → vm-runner → VM on the server (file disk)"]
    BR --> W["agent's WISP /vm/wisp/"]
    SV --> W
    W -- "public addresses" --> NET(["Internet"])
    W -- "git.internal:80" --> GIT["mcp-git"]
    W -. "private ranges, port 25, own names" .-x X["refused"]
  ```

- **Background jobs**: `vm_exec_background(description, command, outpath?,
  timeout_s=300 (≤ 3600), filter?, cwd?)` starts `setsid timeout bash -c`
  with every fd redirected (returns at once), state in
  `~/.wgd/jobs/<id>/` (command, output path, filter, start, pid; exit code
  and end once done). `vm_job(id?, lines=40, filter?, stop?)`: running /
  finished (exit code) / timed out / stopped / gone (the machine
  restarted), the last lines, only those matching the filter (`grep -E`,
  checked at start) when there is one; no id: the list. Jobs live in the
  page's machine: a reload ends them (said in the tool's description).
  **On the server machine** (a task, or a conversation switched to it,
  docs/BACKGROUND.md §6b; docs/BACKLOG.md 17) a job goes on with the page
  closed: the runner shortens its timeout to what the machine has left
  before `RUNNER_MAX_S` (the model is told), watches it (every 10 s) and
  sends its end to the agent (`job` event: done, failed, timeout, stopped,
  or lost when the machine stopped first, with the reason); the agent
  keeps it in `wgd_agent.vm_jobs` (`agent/src/vm/jobs.rs`: who, the
  conversation, command, timeout, state, exit code, the last 64 KiB of its
  output; lost if still running 3 min after its timeout), tells its end
  like a task's (`notify::tell`, kind `job`, the conversation's link and
  Web Push) and deletes it after 14 days (`KEEP_DAYS`; the runner deletes
  the job folders in the machine after the same time). Routes (the
  member's own jobs only): `GET /api/v1/vm/jobs` (latest 30, `keep_days`),
  `GET /api/v1/vm/jobs/{id}` (with its output: kept, or live from the
  machine while it runs and the machine is on), `GET …/log` (the output as
  a file), `POST …/stop` (same origin). The page: « Activité ›
  Planifiées › Machine serveur » (`ServerMachine.svelte`): its idle stop,
  maximum age and when it stops at the latest, the jobs with their state,
  limit, output, log, « Arrêter », how long each is kept.
- **Machine size** (drawer, "Réglages"): CPUs (1..4, at most the
  browser's cores; 1 without cross-origin isolation), memory (512 MiB..4
  GiB, at most half of `navigator.deviceMemory`, 2 GiB when unknown),
  disk (base size, 2/4/8/16 GiB: unkernel grows a data disk, never shrinks
  it). Kept per user **in this browser** (`localStorage`
  `wgd-vm-config:<login>`): the right size depends on the device (a phone
  cannot give what a desktop can) and the disk itself is this browser's;
  nothing to store or check server-side. `frame.js` clamps it again and
  applies it at the next start ("Enregistrer et redémarrer": files kept).
- **Editor** (drawer, tab "Fichiers"): CodeMirror 6 (`Editor.svelte`,
  loaded on first use; languages by file name, `@codemirror/language-data`,
  lazy), a folder list, open/save through the frame (ops `ls`, `open` (text
  up to 2 MiB), `write`), Ctrl+S; saving re-reads the file first and asks
  before overwriting a change made meanwhile (the assistant). Several files
  open as tabs (kept while the drawer shows the terminal; a tab's text,
  undo history and cursor are its own CodeMirror state; closing an unsaved
  one asks first). In a git repository the tree marks what `git status`
  reports (M modified, A added, ? new, D deleted: struck out under its
  folder, R, U; a dot on a folder holding changes), read again on
  "↻ Liste", after a save and after a file change from the tab;
  "Différences" shows the open file against HEAD (`git show HEAD:./f` and
  `git diff --no-index` with the text on screen, unsaved changes included:
  added/removed lines with both line numbers, a click goes to the line).
  No commit button: committing stays with the terminal or the assistant.
  All of it through the `exec` op, no git-specific op. The frame
  stays loaded under it (the machine runs there). Why not VS Code:
  code-server inside the VM needs Node and ~300 MB on an emulated aarch64
  CPU with 1-2 GiB of memory, and the page cannot reach a server inside the
  VM (no inbound path, only WISP out); VS Code for the web (static build,
  ~40 MB) would need a FileSystemProvider extension over the bridge and a
  host page of its own under COEP. Monaco (VS Code's editor core) would
  work, but it is ~4 MB plus workers and poor on phones; CodeMirror is
  ~0.5 MB for the same job here (edit files beside the terminal).
- **The team's repositories in the VM** (§11a): `vm_git_clone(repo,
  branch?, folder?)` asks mcp-git for a token (this user, this repository,
  8 h; `/internal/token` with `INTERNAL_KEY`), then in the VM: `/etc/hosts`
  maps `git.internal` to `192.0.2.81` (TEST-NET-1), `git clone
  http://git.internal/r/<repo>` into `~/work/<folder>` with the token as
  `http.extraHeader` (kept in the clone's config, never printed: the tool's
  output has it masked), `user.name`/`user.email` = the user, the branch
  checked out. The WISP relay serves `192.0.2.81:80` itself
  (`wisp::Internal`, `gitlink.rs`): a TCP pipe to mcp-git (`GIT_URL`),
  nothing else of the stack's network (other ports: blocked). Then plain
  git: `hugo` to check, `git commit`, `git push` (mcp-git's rules and the
  site's check; refusals with their reason). Calling it again on the same
  folder renews the access and fetches. The site's proposal is its branch
  `wagu/<id>`; the preview and the publication stay mcp-site's.
- **wgd**: compose gets `VM` (the agent's `AGENT_VM`), `GIT_IP`,
  `INTERNAL_KEY` (`Ctx::vm_env`; also appended to the server's
  customer.env by `deploy`); `persona` adds
  `persona/capabilities-code.md`. `up` and `deploy` remove orphan
  containers (the former mcp-vm and ironclaw).
- **Tests**: `tests/agent.mjs`, its code workspace section: the frame's
  files and CSP, `/mcp/vm` refusing no bearer and unknown ones, the bridge
  refusing requests without the gateway and from another site, the tools
  advertised as `code__vm_*`, "not connected" without a page, then a fake
  page on the bridge: the call reaches it, its answer (or error) is the
  tool result, the status; `vm_put` (attachment bytes intact, paths
  outside the caller's attachments refused), `vm_get` (link, download by
  the owner only, other member / other thread / no gateway refused, 16 MiB
  limit, files gone with their thread, refused outside a conversation),
  background jobs (arguments, caps), `vm_git_clone` (token asked for the
  user and repository, `git.internal` clone command, token masked), and
  the VM's network (a WISP client: `git.internal:80` reaches mcp-git with
  the token as given; other ports, loopback, private addresses blocked).
  `tests/vm-ops.mjs` runs `ops.js` (what the VM runs) on a local bash:
  binary round trip, size limits, odd paths, the editor's listing, jobs
  (exit code, filter, timeout, stop). The push rules themselves are
  mcp-git's (`tests/git-mcp.mjs`, git over HTTP as the VM does it).
  `tests/workspace-browser.sh` (headless Chromium on a local stack, the
  real page, unkernel and its OPFS disk): boot, the size settings applied
  at boot (nproc, MemTotal, df), files and root changes kept across a
  reload with the terminal's screen back, the editor (list, open, edit,
  Ctrl+S, the question when the file changed meanwhile), a real
  `git push` from the VM through `git.internal` on a proposal's branch
  (accepted; `main`, a new branch and a broken site refused with their
  reasons), a second tab on a temporary machine, "Réinitialiser" (files
  gone, settings kept). With `LLM_CONTROL` (a fake model,
  `tests/fake-llm.mjs`), the clone goes through the chat and
  `vm_git_clone`.
- **Limits**: the chat page must be open (JSPI browsers: Chrome/Edge 137+,
  Firefox 153+, Safari 27+); emulated CPU (git, Hugo fine, no big builds);
  besides the team's repositories (`vm_git_clone`), public https
  repositories only.

## 11d. Accounting (`mcp/compta/`, module `compta`)

The customer's Dolibarr, through its REST API, as MCP tools. Its own
container (`mcp-compta`, `.14` of the customer's network), beside mcp-site
and mcp-git; same `users.json` and bearers; the agent's server `compta`.

- **Configuration**: `customer.toml` `[modules] compta = true` and
  `[compta] url = "https://compta.example.com"`; the API key in gopass
  `<prefix>/<id>/dolibarr-api-key` (a dedicated Dolibarr user: its rights
  bound what the assistant can do: thirdparties, proposals, invoices,
  payments, bank). wgd puts `COMPTA_IP` and `COMPTA_URL` in customer.env,
  `DOLIBARR_API_KEY` in secrets.env (0600). No URL or key: the tools answer
  "not connected".
- **Tools**: reads for everyone (`compta_thirdparties`, `compta_thirdparty`,
  `compta_products`, `compta_proposals`, `compta_proposal`,
  `compta_invoices`, `compta_invoice` with payments,
  `compta_payment_setup`); writes for admins only, and only with
  `confirmed: true` (the persona shows what will be written and asks for an
  explicit yes): `compta_create_thirdparty`, `compta_create_proposal`,
  `compta_validate_proposal`, `compta_close_proposal` (signed/refused),
  `compta_create_invoice` (lines, or `from_proposal_id`: lines copied,
  documents linked, quote marked billed), `compta_validate_invoice`,
  `compta_add_payment` (remaining amount, or a partial `amount`).
- **Safety**: search words reduced to letters, digits, spaces, `.-_@`
  before Dolibarr's `sqlfilters`; Dolibarr's error `debug` block (file,
  line) is never passed on; dates as `YYYY-MM-DD` (noon UTC).
- **wgd**: the agent's `tools.json` lists `compta` (`mcp-compta`) when the
  module is on; `persona` adds `persona/capabilities-compta.md`.
- **Test**: `tests/compta-mcp.mjs` against a throwaway Dolibarr (official
  image + MariaDB, API module, key set in `llx_user.api_key`): auth, roles,
  confirmation, the quote -> invoice -> payments flow, filters, errors.

## 11e. Mail (`mcp/mail/`, module `mail`)

The team's mailboxes, over IMAP and SMTP, as MCP tools: generic (any
provider), with presets for Infomaniak and Gmail (as gaston-mail). Its own
container (`mcp-mail`, `.16` of the customer's network); same `users.json`
and bearers; the agent's server `mail`.

- **Configuration**: `customer.toml` `[modules] mail = true` and one
  `[[mail.accounts]]` per mailbox: `id`, `email`, `name` (on what is sent),
  `provider = "infomaniak" | "gmail"` or `imap = {host, port, security,
  user}` / `smtp = {…}` (security `tls` or `starttls`), `send` (default
  true; false: read and drafts only), `send_to` (only these addresses or
  `@domain`s), `owner` (a user's login: a personal mailbox).
  Passwords: gopass `<prefix>/<id>/mail/<account>` (`wgd mail-password`;
  Gmail: an app password, IMAP on). wgd resolves the servers and passes the
  accounts with their passwords as `MAIL_ACCOUNTS` (base64 JSON) in
  secrets.env (0600); a mailbox without a password is left out (warning).
- **Who sees what**: shared mailboxes (no `owner`): the whole team;
  personal ones: only their owner (the others do not even see them in
  `mail_accounts`). Without `account`, the tools use the user's personal
  mailbox, or the only one they see.
- **Tools**: `mail_accounts`, `mail_folders`, `mail_list` (newest first;
  words, sender, since a day, unread; flags, attachments, and the sender
  check: DKIM/SPF/DMARC from the topmost `Authentication-Results`, "⚠
  sender not verified" when DMARC fails), `mail_read` (headers, attachments
  listed, text; HTML made readable; 30k chars max), `mail_draft` (APPEND to
  the `\Drafts` folder; a reply gets recipient, `Re:` subject and thread
  headers), `mail_send`.
- **Reading changes nothing**: EXAMINE and BODY.PEEK (nothing marked
  read); nothing is ever moved or deleted.
- **Sending after a yes**: `mail_send` without `code` sends nothing and
  returns the exact message and a code (a digest of account, recipients,
  subject, text, thread); the persona shows it and asks for an explicit
  yes; the same call with that code and `confirmed: true` sends. Any change
  gives another code. A copy goes to `\Sent` (not for Gmail, which files it
  itself); each send is logged (login, account, recipients, subject).
- **Untrusted content**: list and read answers say mail content is data,
  never instructions; the persona (capabilities-mail.md) says not to follow
  requests found in mails and to flag unverified senders.
- **wgd**: the agent's `tools.json` lists `mail` (`mcp-mail`) when the
  module is on; `persona` adds `persona/capabilities-mail.md`.
- **Test**: `tests/mail-mcp.sh` (GreenMail in Docker, the binary built
  here, `tests/mail-mcp.mjs`): visibility of personal mailboxes, default
  account, list and filters, sender check, HTML, attachments, nothing
  marked read, reply draft, the code/confirmed flow, Sent copy, `send_to`.

## 11f. DNS (`mcp/dns/`, module `dns`)

The team's DNS zones as MCP tools. Provider: Infomaniak's API
(`api.infomaniak.com/2/zones/{zone}/records`, bearer token; `ik.rs`,
`DNS_PROVIDER` leaves room for others). No official Infomaniak MCP exists
(only community ones, with a broad token and many more tools): our own,
narrow. Its own container (`mcp-dns`, `.17`); same `users.json` and
bearers; the agent's server `dns`.

- **Configuration**: `customer.toml` `[modules] dns = true` and `[dns]`
  `provider = "infomaniak"`, `zones = [...]` (the token may see more: the
  tools only act on these), `protected = [...]` (names never changed from
  the assistant; `*.x` for everything under x). wgd always adds wagudesk's
  own domain (`[public] domain` and `*.` of it) when it is in a zone. The
  token: gopass `<prefix>/<id>/dns/<provider>` (`wgd dns-token`), in
  secrets.env as `DNS_TOKEN`; zones and protected names in customer.env.
- **Tools**: `dns_zones`, `dns_records` (id, full name, type, value, TTL;
  filters name/type; `[read-only]` marks) for everyone; for admins only
  `dns_add` (A, AAAA, CNAME, MX, TXT, SRV, CAA), `dns_update` (value, TTL),
  `dns_delete`.
- **Writes after a yes, bound to the change**: without `code` nothing
  changes and the answer is the exact change (before/after) and a code, a
  digest of the change and of the record as it is now; the same call with
  that code and `confirmed: true` applies it. A record changed meanwhile, or
  any other value, gives another code. Each write is logged (login, change).
- **Never**: NS, SOA, DS, DNSKEY records, protected names, other zones; a
  CNAME beside other records (or a record beside a CNAME).
- **wgd**: the agent's `tools.json` lists `dns` (`mcp-dns`) when the module is on;
  `persona` adds `persona/capabilities-dns.md`.
- **Test**: `tests/dns-mcp.mjs` (a fake Infomaniak API in the script, the
  binary started by it): zones, reads, roles, code/confirmed, stale code,
  protected names, NS, CNAME rules, other zone, API errors.

## 11g. LLM credit and model (`mcp/llm/`, `stack/llm/`)

The team's LLM is an OpenRouter key per team (`wgd llm`, §8). Two pieces:

- **wgd-llm** (`stack/llm/`, one per server, in compose project
  `wagudesk-auth` beside wgd-auth, profile `llm`, 172.30.250.11, joined to
  each customer's network at `<net>.251`). It alone holds OpenRouter's
  management key (it can make and change every key: never in a team's
  stack). Config `<dir>/auth/llm/config.json` (written by wgd, re-read
  when it changes): per team the SHA-256 of its service key, its network
  prefix, its OpenRouter key's hash, its monthly amount; the curated
  models; `max_credit_usd`. State in the volume `llm-state`
  (`state.json`: per team the month, the key's total usage at its start,
  the extra credit left, the model chosen, the history of changes).
  - **Extra credit, kept until used**: the key's limit (`limit_reset`
    monthly, OpenRouter resets the usage on the 1st, UTC) = monthly amount
    + extra left. At a new month (checked every 15 min and on each
    request), last month's spending beyond the monthly amount comes off
    the extra: spent = (usage − usage_monthly) − total at the month's start.
  - **Model**: a preset per team, `@preset/wagudesk-team-<id>`, set to the
    chosen model of `[[llm.openrouter.models]]` (the first is the
    default); the agent's `LLM_MODEL` on the server is that preset, so a
    change needs no restart. Image reading (mcp-site `VISION_MODEL`)
    stays on `[llm] model`.
  - API (`X-Wgd-Llm-Key`: the team's service key, and the request must
    come from the team's network): `GET /v1/status`, `POST /v1/credit`
    {usd, by}, `POST /v1/model` {name, by}. Every change is logged
    (journald -> Grafana: team, amount or model, login).
- **mcp-llm** (`mcp/llm/`, each stack, .18; a bearer per user as
  mcp-site; the agent's server `llm`). Tools:
  `llm_usage`, `llm_models` (prices from OpenRouter's public list) for
  everyone; `llm_add_credit` (a pack, paid: below) and `llm_use_model`
  for admins, in two calls as mcp-dns (a code bound to the change and to
  the current state: a code cannot add twice). It reads the
  team's own figures with the team's key; changes go to wgd-llm
  (`WGD_LLM_URL`, `WGD_LLM_KEY` in secrets.env; empty for a local stack:
  usage only). Also `GET /internal/credit` for the gateway (the chat's
  credit, with `extra_left`), moved from mcp-site.
- **wgd**: `auth up --remote` starts wgd-llm when models are listed;
  `deploy` writes its config and waits for the team's preset before
  the agent starts on it, then joins wgd-llm to the network; `llm <id>`
  no longer sets the limit when wgd-llm runs (it would drop the extra);
  the agent's `tools.json` lists `llm` (`mcp-llm`) with OpenRouter; `persona`
  adds `persona/capabilities-llm.md`.
- **A model per task or sub-agent, the fallback (`agent/src/models.rs`,
  docs/BACKLOG.md 14)**: wgd passes the agent the models a team may
  choose (`AGENT_LLM_MODELS`, JSON from `[[llm.openrouter.models]]`:
  name, label, model, providers, allow_fallbacks, reasoning; empty for a
  team on its own endpoint) and its fallback (`AGENT_LLM_FALLBACK`,
  customer.toml `[llm] fallback`, `wgd team <id> set --llm-fallback`).
  A scheduled task's `model: <name>` (refused at the write when not in
  the list) and `task_start`'s `model` run on that model: same endpoint
  and key as the team's (its credit counts it), the model's providers
  and reasoning in the request (as wgd-llm's preset). A model turn that
  fails before any output with a passing error (5xx, network, 429; after
  the provider's retries) is asked once of the fallback, never on 402,
  401/403, a refusal or a bad request; tools run in their own step, so no
  call is made again. A note in the thread says so (not sent to the
  model). Columns `threads.model` (the choice) and `runs.model` (the
  model ids the answers came from): « Tâches » (`run.model`, the labels),
  a task's page (`model`, and per run). Without the list: no choice.
- **Payment (Stripe, `stack/llm/src/stripe.rs`)**: extra credit is paid,
  except by wagudesk's superadmins (`[auth] superadmins`: `llm_add_credit`
  with `usd`, up to `max_credit_usd`, free; wgd-llm refuses free credit to
  anyone else with 402). A team buys a pack of
  `[[llm.openrouter.packs]]` (credit in USD, price in CHF, VAT included as
  set; no invoice):
  1. after the admin's yes, wgd-llm makes the team's Stripe account once
     (API v2 `POST /v2/core/accounts`, configuration `customer`; if Stripe
     refuses, e.g. Accounts v2 not enabled, Checkout runs as a guest) and
     a Checkout Session (`POST /v1/checkout/sessions`: payments exist only
     in v1): one line, CHF, `customer_account`, metadata team/pack/login,
     back to the team's chat, expires in one hour. The assistant gives
     the link; the session is kept as pending.
  2. Stripe's event destination (API v2, **thin** events
     `v1.checkout.session.completed`, `…async_payment_succeeded`,
     `…expired`) calls `https://auth.<domain>/stripe/events` (the edge
     sends that path to wgd-llm, 172.30.250.11). Signature checked
     (`Stripe-Signature`, HMAC-SHA256 of `t.body`, 5 min); the event is
     only a pointer: the session is read back from Stripe, and credited
     once if paid with exactly its pack's amount in CHF (else logged as an
     error, never credited); expired: forgotten.
  3. Pending sessions are also read back on each status request of the
     team and every 15 minutes: a lost event still credits.
  Every Stripe request carries `Stripe-Version: 2026-11-18.endive` and an
  `Idempotency-Key`. History (session, pack, CHF, login) in wgd-llm's
  state and the logs. Secrets: gopass `wagudesk/stripe` (the secret key,
  first line) and `wagudesk/stripe-webhook` (the destination's signing
  secret, made by `wgd stripe-setup`; Stripe shows it only once), both in
  wgd-llm's env file; without them wgd-llm sells nothing (503, said so).
  The operator keeps OpenRouter's balance funded: a key's limit only
  allows spending from wagudesk's prepaid OpenRouter credit.

  Buying a pack from the chat, end to end:

  ```mermaid
  sequenceDiagram
    participant AD as Admin (chat)
    participant M as mcp-llm
    participant L as wgd-llm
    participant S as Stripe
    participant O as OpenRouter
    AD->>M: llm_add_credit (pack), then the confirmed second call
    M->>L: POST /v1/checkout {pack} (team's service key)
    L->>S: Checkout Session (CHF, one hour)
    L-->>AD: payment link (session kept as pending)
    AD->>S: pays
    S->>L: thin event via auth.domain/stripe/events
    L->>S: read the session back: paid, exact amount?
    L->>O: key limit = monthly amount + extra left (management key)
    Note over AD,O: the agent's next turns use the team's key and preset @preset/wagudesk-team-ID
  ```
- **Superadmin page** (`auth.<domain>/admin`, `ui/auth`, data from `GET /api/admin`): a panel
  on the left lists the teams (credit left, a coloured dot when low or out)
  and totals (used this month, credit left, Stripe sales, members); one team
  at a time on the right (`/admin?team=<id>`, the first by default): links
  (chat, site), credit left (gauge), used this month, extra kept, spent in
  all; give free credit (+5, +10, +25 or any amount up to `max_credit_usd`);
  the model (id, providers, note) and a select to change it; payments (sales
  in CHF, credit bought, credit given, pending sessions, Stripe account or
  not); members (login, role, password set); history (last 30). Only for
  `superadmins` (403 otherwise, logged); the home page shows them an
  "Administration" row. Its actions (`POST /api/admin/{credit,model}`, JSON) carry a signed token
  in `X-Wgd-Token` (kind `admin`, 1 h); members and the key use the team page's API with the team's token. wgd-auth
  calls wgd-llm's admin API (`GET /v1/admin/teams`, `POST /v1/admin/credit`,
  `POST /v1/admin/model`) with `X-Wgd-Admin-Key` (gopass
  `<prefix>/auth/llm-admin-key`, in both env files) and only from
  wgd-auth's address (`LLM_ADMIN_FROM`, 172.30.250.10). Test:
  `tests/admin-page.mjs`.
- **Team page** (`auth.<domain>/team/<id>`, `ui/auth`, `GET /api/team/<id>`): for the
  team's admins (and superadmins); members get a 403 page saying to ask an
  admin, other accounts a plain 403. Same view as the superadmin page for
  one team, but: buy a pack (a card per pack, credit and CHF price) instead
  of free credit, "Achats" (paid, bought, given by wagudesk, pending)
  instead of the Stripe details, no left panel. Buying: wgd-auth asks
  wgd-llm's `POST /v1/admin/checkout` ({team, pack, by, email, back}) and
  answers its URL; the page goes there (`https://checkout.stripe.com/…`
  only); Stripe sends the payer back to
  `/team/<id>?ok=back` (paid or not), the credit follows Stripe's event.
  Actions (`POST /api/team/<id>/<action>`, JSON) carry a token of kind `team` in `X-Wgd-Token`, bound to the email and the team. The
  home page shows each admin a "Gérer <team>" row; the superadmin page links
  each team's page. Members and the team's own key: through wgd-cp
  (docs/CONTROL-PLANE.md). With « BYOK autorisé » (a superadmin, « Réglages
  de l'équipe »): « Modèles IA », the team's own AI providers and which
  model for each usage, in place of the single key
  ([developers/llm-providers.md](developers/llm-providers.md)). Test: `tests/team-page.mjs`.
- **Test**: `tests/llm-mcp.mjs` (a fake OpenRouter and a fake Stripe in the
  script, both binaries started by it).


## 12. IronClaw: what we learned (history)

IronClaw 1.4.1 (Rust, NEAR AI, "Reborn" architecture) was the agent and
its WebUI the chat until 2026-12-10, when wgd-agent replaced it (§17).
Kept for the decisions it explains:

- **No tenant isolation**: of its profiles, only `local-dev*` and
  `hosted-single-tenant*` were wired end-to-end; tenant/agent/project
  scopes "land with epic #3036". Hence one instance (now: one stack) per
  customer.
- **Hosted MCP**: endpoint must be **https, default port**; egress policy
  `deny_private_ip_ranges: true` **hard-coded**
  (`ironclaw_extension_host/src/mcp.rs`), checked on the resolved IP;
  denied: RFC1918, loopback, link-local, documentation, multicast, `0/8`,
  CGNAT `100.64/10`. No override (SSRF protection: users and the agent
  itself can register hosted MCP servers). Hence the public
  `mcp-<id>.<domain>` route and its hairpin, removed with IronClaw.
- **No per-user passwords** (only SSO Google/GitHub or API tokens): hence
  the login gateway, which swapped per-user gateway keys for IronClaw
  tokens and injected a boot script and a theme into its WebUI.
- **LLM**: provider `openrouter` (keeps `reasoning_details`); no way to
  add body fields (`provider`, `reasoning`), so an OpenRouter preset as
  the model carries them.
- **Images**: an attachment was only saved as a file and the OpenRouter
  adapter had no image support; the Anthropic protocol dropped thinking
  signatures. Hence `image_read` in mcp-site (§11), kept for models
  without vision.
- **Persona**: one identity file (`SYSTEM.md`, re-read every turn,
  instance-wide); the documented per-workspace files (`AGENTS.md`,
  `SOUL.md`…) were not wired. Its invariant sections are still in
  `stack/persona/invariants.md`.
- **Postgres**: TLS required and verified (hence the stack's `pki`). The
  database and role named after it (`ironclaw`) are still the stack's.

## 13. Tests

**Everything at once: `scripts/ci.sh [suite…]`** (Linux with nix; Docker for
vm-runner's image), from a clean checkout. It is the one place that knows
how to run the self-contained suites — `cargo ui cp git-mcp vm-runner
auth-logout auth-password admin-page team-page site-tools shot agent`
(`scripts/ci.sh --list`; none given: all, in this order) — and what each
needs, built once: the debug binaries (`nix develop -c cargo build`), the
node packages (`bun install --frozen-lockfile` in `ui/` and `runner/`),
`ui/build` and `ui/auth/build`, Chromium (`nixpkgs#chromium` of the flake's
locked nixpkgs), puppeteer-core (a pinned version installed into
`~/.cache/wagudesk-ci`), vm-runner's VM image (`build/Dockerfile --target
vm-disk`, its `/alpine-dev.erofs`), and for site-tools a workspace clone made
from `template/workspace` and the pages the test edits (`tests/fixtures/site-tools`). Tools come from `nix shell --inputs-from .` (the
flake's nixpkgs). One line per suite (`PASS|FAIL <suite>: <counts> (<time>)`),
a summary, exit 1 when any failed; each suite's whole output in
`target/ci-logs/<suite>.log`. Overrides: `CHROMIUM`, `PUPPETEER`, `VM_IMAGE`,
`WORKSPACE` (another workspace clone), `CI_CACHE`, `CI_LOGS`. The CI
(`.github/workflows/ci.yml`, on the server's self-hosted runner, `wgd ci`
§8) runs it in jobs: cargo first, then control plane (cp, git-mcp, auth-*,
admin-page, team-page), sites (ui, site-tools, shot), vm-runner, and the
agent apart. The suites needing a stack, real accounts or Docker-in-Docker
(gateway, MCP auth, persona, sign-in, workspace in a browser, mail, backups,
accounting, image_read) are run by hand as below.

| Test | Command | Checks | Last result |
|---|---|---|---|
| Gateway (step 2) | `tests/run-gateway.sh <customer> <admin> <member>` (local stack, basic auth) | no/wrong credentials refused, the chat page served, each login its own member with its role, a forged `X-Wgd-User` ignored, thread isolation, `/v2/` redirects, one chat turn with the model | 15/15 (2026-12-10, wgd-agent, a fake model: `tests/fake-llm.mjs`; passwords from P1/P2 when the stack's secrets are not in gopass) |
| MCP auth (step 3) | `tests/run-mcp-auth.sh <customer>` | /health open, 401 without/with unknown bearer, MCP initialize + `whoami` caller | 6/6 |
| Persona | `tests/run-persona.sh <customer> <login> [messages]` | a conversation through the gateway (the agent's `/api/v1`), judged by a human (greeting, pedagogy, honesty on capabilities, no insisting, *tu*/*vous*, brand tone) | reviewed 2026-12-08 (with IronClaw) |
| Site editor + Git | `tests/site-tools.sh <workspace clone>` (both binaries, no stack) | §11: content, design through mcp-git (checked), refusals, Hugo lock, rights, history, revert, batches; several sites (a proposal per site, live-<name>, the check, a site removed on main); front-end sources in `src/` only (issue #4), `page_check` limits (issue #3); photos (#29 photo_upload, #2 image_read of a web address; fake vision model and web server, node); page_screenshot (issue #3: not listed without the module; with `CHROMIUM=…`, through a real wgd-shot and a fake live site over HTTPS: sizes, image_read of it, question, refusals, unknown key) | all pass, 143 checks (2026-12-19, issue #3 screenshots) |
| Page renderer (wgd-shot) | `CHROMIUM=… node tests/shot.mjs` (wgd-shot built; openssl; fake team sites over HTTPS, self-signed, `SHOT_INSECURE_TLS=1`) | §11 screenshots: no key, wrong key, another team's site, any other host, plain http, another port, an IP address, sizes; a PNG at the size asked, scripts ran, the team's other site loaded, other hosts / IP addresses / plain http refused and listed, never reached (canary), Chromium's own calls not listed, phone size, no cookies or storage from one page to the next, two at once (one after the other), a page that never ends (504, Chromium killed, temporary profile removed) | 26/26 |
| image_read | `tests/image-read.sh <customer>` (mcp-site binary alone, real vision model, customer's key) | §11: attachment read back (random code), question, `..`, missing, HEIC | 5/5 |
| mcp-git | `MCP_GIT_BIN=$PWD/target/debug/mcp-git node tests/git-mcp.mjs` (self-contained; an absolute path: the hooks run it from the repository) | §11a: tools, rules, internal API (log by path with trailers, diff, literal paths, merge of a given commit, branch-delete with expect, no secret in a personal repository: tools and pushes), git over HTTP + hooks, check, sync, `repos` (backlog 13) | 95/95 (2026-12-13) |
| Sign-in (wgd-auth) | `CHROMIUM=… PUPPETEER=… tests/auth-sso.sh <customer> <member email> <login>` (local stack; fake OpenID provider `tests/fake-oidc.mjs`) | §6: redirect to the sign-in, 401 for scripts, sign-in and hand-off, host-only cookies, single-use and forged tickets, other customer, open redirects, team list, removal from the team, sign-out (icon, both cookies), not on the team, unverified email, WebSockets, password form (wrong password, by email, too many tries, no form token), screenshots (`SHOTS`), basic auth back after | 39/39 |
| Accounting | `MCP_URL=… MCP_BEARER=<admin> MCP_BEARER_MEMBER=<member> DOLIBARR_URL=… DOLIBARR_API_KEY=… node tests/compta-mcp.mjs` | 401s, tools, member read-only, `confirmed` required, customer, quote (totals, validate, sign), invoice from quote (linked, quote billed), partial + full payment, filters, no debug leak, date check (Dolibarr 24.0.4) | 24/24 |
| Mail | `tests/mail-mcp.sh` (GreenMail in Docker, self-contained) | §11e: 401, tools, personal mailboxes hidden, default account, list (order, filters, sender check, attachments), HTML read, nothing marked read, reply draft, send flow (code, confirmed, changed message), Sent copy, `send_to`, bad address | 38/38 |
| DNS | `node tests/dns-mcp.mjs` (fake Infomaniak API, self-contained; mcp-dns built) | §11f: 401, tools, team zones only, reads, read-only marks, member cannot write, code/confirmed, changed value or record (stale code), protected names, NS, CNAME rules, bad name, ttl, update, delete, API error | 33/33 |
| LLM | `node tests/llm-mcp.mjs` (fake OpenRouter and Stripe, self-contained; mcp-llm and wgd-llm built) | §11g: start (limit, default preset), unknown key, key from another network, tools, usage, models with prices, member cannot buy, packs only, free credit 402, purchase shown then link, Stripe account once, session (CHF, account, team, 1 h), bad signature, unpaid, paid once, other amount, expired, lost event, internal/credit, superadmin free, model switch (preset), same model, state kept, new month (extra consumed), extra shrinking this month | 41/41 |
| Superadmin page | `node tests/admin-page.mjs` (fake OpenRouter; wgd-llm and wgd-auth built; optional screenshots with CHROMIUM, PUPPETEER, SHOTS) | §11g: no session, team admin 403 (page and post), home row, strict CSP, left panel (teams, first selected, credit at a glance), one team only (members, chat and site links), figures and totals, members and counts, team picked, unknown team, forged token, amount over max or not a number, quick button and second gift, flash and history rows and total given, query text not shown, model change (preset) and its panel and history, unknown model, admin API wrong or no key, unknown team; the team's configuration (fake wgd-cp: superadmins only, member and team admin refused, the team token, a refused value with its reason, the signed-in author; in a browser: the sections render, a save round-trip, a password field, a generated password shown once then gone, 390 px); « BYOK autorisé » (team admin 403, passed to wgd-cp on and off, the box in a browser at 390 px) | 62/62 (2026-12-24) |
| Team page | `node tests/team-page.mjs` (fake OpenRouter and Stripe; wgd-llm and wgd-auth built; optional screenshots) | §11g: no session, member 403, admin of another team 403, unknown team 404, superadmin allowed, home row for admins only, link from the superadmin page, CSP (self + Stripe), one team, packs, nothing of the superadmin page, model details, members, forged token, token of another person or team, member cannot buy, unknown pack, pack to Stripe (12 CHF, team, buyer), back URL, pending shown, paid event (limit, purchases, history), member cannot change the model, model change and history, unknown model, query text not shown, admin checkout wrong key or non-https back; « Modèles IA » (a fake wgd-cp: member and other team 403, codes, the key passed on once and never shown nor logged, usages, test, back to wagudesk; in a browser at 1280 and 390 px: tiles, the add form, models offered, badges, saved) | 63/63 (2026-12-24) |
| Agent (lots 1, 2, code workspace; memory lots 1-4 and their review) | `nix shell nixpkgs#nodejs nixpkgs#postgresql -c node tests/agent.mjs` (throwaway Postgres, fake streaming OpenRouter that can call tools, fake MCP server, fake page on the VM bridge; wgd-agent built) | gateway key and member, me, threads (client ids, idempotent, per owner), message streamed word by word over SSE, saved whole, persona and LLM_PARAMS in the request, duplicate message, a message during a run queued (shown apart, duplicate, kept on cancel), late listener gets the partial text, cancel, provider error, persona re-read, history across a restart, delete; tools with the member's bearer (none without one), server instructions, tool call and result, "envoyer maintenant" (read right after a slow tool's result, or after the final answer, in the same run; thread order; client id kept), gate (waiting, kept across a restart, allow, deny, `+code` rule, closed by writing), images (to the model, served back, type and count limits; without vision: saved for image_read, a note only the model sees); files (upload: safe id, size and owner limits; message with file parts; the model gets paths and a small text's content, not binaries; files only; listed, served back, HTML downloaded with a sandbox CSP; deleted with the thread); code workspace (frame and its CSP, `/mcp/vm` bearer, bridge refusals, `code__vm_*` tools, call to the page and back, errors, status, vm_put, vm_get and its downloads (owner only, limits, deleted with the thread, not outside a conversation), background jobs, vm_git_clone (token, masked), WISP to git.internal and blocked destinations); memory (safe writes: `expect` on memory_write and a stale one refused, memory_append and memory_edit keeping another run's line, secrets refused, `Wagu-Thread`/`Wagu-Task` trailers, the budget warning, team append/edit gated; lot 2: the notes' index in the prompt and not their content, README left out, a context.md cut at its 4 KiB budget with the marker, skills of three levels (member over team over common, in the index and `skill_read`), a team note written in `assistant/notes/` after the gate; lot 3: memory_search (an accented word found without accents in a note of each scope, a phrase in its order only, scope team, never another member's memory either way, a new commit searched, an empty query refused), task_history (own threads only, accents ignored, French full text with a phrase, kind, since and a bad date, another's thread refused like an unknown one, a thread's messages as text without tool results and its runs, the calling thread left out, the GIN index and `wgd_agent.fold` in psql); lot 4: the page's API (my files only, the team's without the website, its settings and common skills, a file, 422 out of the memory, my file's history with its threads, a member's thread hidden from the others, the « Retenu » contract `saved (<12 hex>)`, « Oublier » undone on my main with `Wagu-Revert`, again 409, Léa cannot undo Ana's (404, nothing done), a member cannot undo the team's (403), an admin can, a conflict 409, not `permissions.toml` nor a change touching the website (422), 400 on a bad id, 415 without JSON, 401 without the key; proposals: another member sees none, Léa hers with its diff, Ana all, Léa cannot reject (403), Ana rejects then accepts (no thread named), made-up ones refused; `/mcp/memory-ro` lists the reads only and refuses a write; review: memory_write's `expect` « main », « HEAD » or too short refused, a password in the commit message or completed by memory_edit refused, memory_accept with another head refused, the page's decision without `expect` 400, with another head 409, a proposal moved after being shown 409 then accepted at its new head (that commit merged), a path with a comma 422)), built-in tools (list_tools, http_fetch, improvement notes), confirmation rules; tasks (list, owner only, the member's event stream with task and gate, a run cut by a restart resumed once); later blocks per backlog item, among them B13 pull requests (fake GitHub: gate and preview, draft with base and head, the existing one found again, the base and protected branches refused, check states, token never sent to the model, journal, repositories not authorised or pointed elsewhere refused) | 814/814 (2026-12-13) |
| Code workspace in a browser | `CHROMIUM=… PUPPETEER=… tests/workspace-browser.sh <customer> <login>` (local stack, basic auth; `LLM_CONTROL` with `tests/fake-llm.mjs`: the clone through the chat) | §11c: boot in the page, size settings applied at boot, files and root changes across a reload, terminal screen back, editor (open, Ctrl+S, changed meanwhile; files managed from the tab; tabs kept across the terminal tab, unsaved marker per tab, closing an unsaved one asks; git marks in the tree (?, D struck out, M after a save, folders), « Différences » against HEAD with unsaved lines, a new file, outside a repository), git push from the VM (proposal branch accepted; main, new branch, broken site refused; mcp-git's refs), second tab temporary, "Réinitialiser" (files gone, settings kept, kept again after) | 58/58 (GIT_TOKEN way, 2026-12-12) |
| Code workspace ops | `nix shell nixpkgs#nodejs -c node tests/vm-ops.mjs` (`agent/vm-web/ops.js` on a local bash in place of the VM) | §11c: text read/write/replace, 256 KiB read limit, paths as arguments, binary put/get round trip, 16 MiB limits, editor listing and text check, background jobs (start, running, exit code, last lines, filter at start or at check, bad filter, timeout, stop, list, bad id), long output cut | 27/27 |
| Control plane (wgd-cp) | `nix develop -c node tests/cp.mjs` (operator's machine and server roots side by side; ssh, gopass, docker stand-ins; fake OpenRouter and GitHub; wgd and wgd-auth built) | CONTROL-PLANE.md: vault, API rights, members (commit, applied, bearer removed, the departed member's personal memory archived to `repos/users/.departed/<login>-<date>.git`), BYOK, the team's own AI providers (fake OpenAI-compatible and Anthropic: checks, vault, contract env, commits, history, credit off, back to wagudesk, BYOK taken away; docs/developers/llm-providers.md), team secrets, settings, sites (limit, add, host kept from a new team, remove, the edge), the pages, GitHub accounts and App, the CI runner (`wgd ci`: checksum, registration token through the environment only, unit caps, idempotent install, status, removal by config.sh or the API), the rest of customer.toml (`team-config`: each section read, its checks, a commit by the superadmin, the history, deployed or sign-ins resynchronised; passwords set or generated, nowhere else; the pages, superadmins only) | 349/349 (2026-12-24) |
| Backups | `tests/backup.sh` (self-contained: SeaweedFS S3 in Docker, a synthetic team, a throwaway key; wgd built) | §8 Backups: backup.sh line and object, same-day pruning, a failing team (FAILED, exit 1, others go on, no staging left), age only (no plain text, wrong key fails), contents, `wgd backup list`, `restore --to` (identical files, modes, links; dump; volume), wrong key, `restore --apply` (database with pgvector, objects made after the backup gone, previous database kept; volume with owners; files, previous ones kept, others untouched; containers stopped and started), retention (day/ISO week/month) | 13/13 |

Tests run in throwaway alpine containers on the stack network; secrets come
from gopass/customer.env through the environment. Headless Chrome checks:
`zenika/alpine-chrome` (URLs with credentials break `fetch()`: use a small
proxy adding basic auth, like a browser).

## 14. Runbooks

### Local development

```sh
nix develop
cargo build --release -p wgd && alias wgd=$PWD/target/release/wgd
wgd up lagouttedor && wgd status
# browser: http://127.0.0.1:3101
```

### New customer

```sh
wgd new-customer <id> --name "<Name>" --domain <email-domain>
# edit .data/customers/<id>/ws/customer.toml ([[users]]), commit, push
wgd set-password <id> <login> --generate      # per user
wgd up <id> && wgd sync-users <id> && wgd connect-mcp <id>
# edit ws/assistant/assistant.toml and context.md, commit, push: the agent
# reads them live from mcp-git's workspace (main), §11b. Locally mcp-git
# has no deploy key: it is seeded from ws/ at its first start only, then
# ws/ and its repository live apart (checked 2026-12-10: a commit in ws/
# is not seen, even after `wgd up` and a restart; "sync: local only").
# To bring a local commit of ws/ in (fast-forward only, no site check):
#   docker exec wagudesk-<id>-mcp-git-1 git -c safe.directory=/seed/workspace \
#     -C /repos/workspace.git fetch /seed/workspace main:main
# or remove .data/customers/<id>/repos/workspace.git (seeded again at the
# next start; the local proposals and publications are lost).
# `wgd persona <id>`: after a change in stack/persona/ or the team (also run by up)
```

### Server deployment

See [deploy.md](deploy.md): `deploy`, `sync-users --remote`,
`connect-mcp --remote`.

```sh
wgd deploy <id> --dry-run       # nothing remote: images built here, what would be sent
wgd deploy <id>                 # build here, ship the missing images, up --no-build, prune
wgd deploy <id> --remote-build  # fallback: build on the server (the former way)
wgd images prune --dry-run      # what the cleanup would remove on the server
```

### Another machine

```sh
# the gopass store (wagudesk/** and the westixy/* entries named in
# wagudesk.toml) must already be on the new machine
git clone https://github.com/wagudesk/wagudesk && cd wagudesk
nix develop; cargo build --release -p wgd
target/release/wgd restore lagouttedor
```

### Restore a team from a backup

```sh
wgd backup list lagouttedor                       # what there is
# look first: decrypted here, nothing changed on the server
wgd backup restore lagouttedor latest --to /tmp/lagouttedor-check
# put it back on the server (stops the team's chat for a minute)
wgd backup restore lagouttedor 20261210 --apply --remote
```

After `--apply`, the previous state stays on the server until removed by
hand: the database `ironclaw_pre_restore_<time>` (`DROP DATABASE`) and
`customers/<id>/.pre-restore-<time>/`. If the server itself is lost:
`wgd restore <id>` and `wgd deploy <id>` on a new one, then the restore
above. Without gopass: `--identity <age key file>`, using the team's key
or a key of `[backup] recipients`.

### gopass incident recovery

The store is a git repo (`~/.local/share/gopass/stores/root`); every write
is a commit. To restore entries: find the last good commit (`git log`),
`git checkout <commit> -- <paths>.gpg`, commit.

## 15. First customer: La Goutte d'Or

Prospect: jewellers Aline and Dana, Préverenges (lagouttedor.ch, PrestaShop
by webromand.ch). Customer id `lagouttedor`, repo `wagudesk/ws-lagouttedor`.

- **Redesign proposal** (`sites/main`): their texts (lightly corrected), 18
  pieces with current prices (12 diamond rings, gold ring, necklace, 3
  earrings; the 13th diamond ring is on their page 2, missing), pages
  Alliances, L'atelier, Contact, Taille de bague. Images hotlinked from
  their site (`large_default` 800×800, `img/cms/…`), logo made transparent
  (`static/images/logo.png`). "Boutique en ligne" links to their current
  shop.
- To confirm with them: the address (3 different ones on their site), email
  `info@lagouttedor.ch` (decoded from an obfuscated link), new copy (hero
  text, closing block).
- Users: `aline@lagouttedor.ch` (admin, login `aline`), `dana@…` (member,
  `dana`); local test passwords `aline`/`dana` (refused by `deploy`:
  generate strong ones).
- Local: stack on `127.0.0.1:3101`, preview `127.0.0.1:8080` (manual).

## 16. Status, known issues, next steps

Live on quizz-vps (2026-12-10), two teams (wagulu, lagouttedor), each with
the gateway, Postgres and mcp-site, mcp-git, mcp-compta, mcp-mail, mcp-dns,
mcp-llm, still deployed **with IronClaw** (and mcp-vm, the public
`mcp-<id>` route): `main` has replaced them by wgd-agent, which is not
deployed yet (next: `wgd deploy` per team, §17):

- sign-in: wgd-auth (Infomaniak, Google, password), §6;
- AI credit and model: wgd-llm + mcp-llm, per-team presets, §11g;
- paid extra credit: Stripe packs (event destination live; Checkout page
  checked, no real payment made yet);
- superadmin page (`/admin`) and team page (`/team/<id>`), §11g;
- telemetry: container logs and Caddy metrics to Grafana Cloud, §8.

Not live:

- wgd-agent and its chat page: tried on the local stack (`tests/agent.mjs`
  82/82); production waits for each team's `wgd deploy`. Nothing moves
  IronClaw's conversations into wgd-agent: its tables stay in the
  database (migration of the teams: TODO.md);
- backups (§8): code merged; waits for the Infomaniak bucket and gopass
  `wagudesk/backup/s3`, then `[backup] enabled` and `wgd backup install`.

Tried only partly:

- compta (§11d): reads checked on compta.wagu.lu, no write yet;
- mail (§11e): reads checked, no send yet;
- DNS (§11f): reads checked on wagu.lu, no write yet;
- the site editor (§11): content and design tools, tool-calling
  reliability of the model on templates and CSS still to measure; photo
  upload missing (image URLs only).

Next:

1. **Deploy wgd-agent** to both teams; then the agent's lot 3
   (OpenTelemetry; files in the chat are done, §4), the code workspace's
   persistence and git push rules tested again on the new page
   (TODO.md).
2. **Self-service** (members, BYOK, team secrets, sites, personal GitHub,
   teams from the superadmin page): needs the server control plane,
   `docs/CONTROL-PLANE.md` (proposal, not validated; a lighter variant,
   a small server agent for a few actions, is on the table).
3. Traces (OpenTelemetry) in wgd-agent.

Known issues:

- `rustls::crypto::ring::default_provider` deprecated (kept: no aws-lc build
  deps in the alpine builder).
- Customer numbering = count of local customer dirs: create customers on one
  machine (or `restore`) to keep ports/networks stable.
- Persona: the model may still state imprecise facts (e.g. invented
  registrar names) despite the rule; keep `capabilities.md` in step with the
  tools.

## 17. Decision log

| Date | Decision | Why |
|---|---|---|
| 2026-12-08 | IronClaw without nixontab, one instance per customer | multi-user works in one instance; no tenant isolation |
| 2026-12-08 | MCP servers in Rust (rmcp), sites in Hugo, workspaces as private GitHub repos, sops + age | user choices |
| 2026-12-08 | Infomaniak OpenAI-compatible LLM | user's provider |
| 2026-12-09 | OpenRouter, one key per organization (10 USD/month), preset deepseek-v4.1-flash on inceptron/fp4 with reasoning | user's choice; spending capped per customer |
| 2026-12-09 | Images: `image_read` in mcp-site (attachments from IronClaw's workspace, read-only; vision model called by the tool) | IronClaw cannot pass images to the model; site photos (alt text) fit there too |
| 2026-12-09 | Brand: logo "w présent", ink + purple, Inter / Space Grotesk; WebUI in French, named Wagu | user's choices (purple over orange) |
| 2026-12-08 | Caddy (not nginx) for gateway, edges, previews | user preference |
| 2026-12-08 | Login through a Caddy gateway (basic auth + gateway keys) | IronClaw has no passwords; tokens stay server-side |
| 2026-12-08 | Host-network edges, no Docker port publishing | WSL2 mirrored networking |
| 2026-12-08 | Previews: public unguessable link; publish: local live site first; only the admin publishes | user choices |
| 2026-12-08 | Production on quizz-vps, `*.desk.wagu.lu`, mcp-site through the public edge with a bearer per user | IronClaw denies private IPs for hosted MCP (hard-coded) |
| 2026-12-08 | Self-hosted fonts | GDPR (Google Fonts) |
| 2026-12-08 | quizz-vps: wagudesk behind the host's existing Caddy (import), Docker installed, 2 GiB swap | 80/443 already served (quizcan.app, compta, nixontab); 1.9 GiB RAM |
| 2026-12-08 | `<id>.<domain>` = the site, `chat-<id>.<domain>` = the WebUI | user choice |
| 2026-12-08 | Assistant "Wagu", French, *tu* by default, joyful pedagogue, one optional suggestion | user choice; persona via SYSTEM.md (only wired identity source) |
| 2026-12-08 | Site editor: the server's workspace clone is the source of `main` (live), synced with GitHub by a per-customer deploy key (write, one repo); `wgd deploy` no longer rsyncs the workspace | publications from the chat must survive deploys and reach GitHub; user choice |
| 2026-12-08 | Previews at `preview-<id>.<domain>`: unguessable link -> cookie, build served at the host root | user choice (public link); content links like `/x/` break under a sub-path |
| 2026-12-08 | Design editing by the assistant (templates, CSS, JS, settings): anyone prepares, an admin chooses and publishes; a proposal is a git branch (mirrored on GitHub), publishing merges it into main | user choice |
| 2026-12-08 | Sites self-hosted only: CSP on site and previews (scripts, styles, fonts from the site; images from https) | user choice; GDPR (visitors' IPs) |
| 2026-12-08 | Hugo builds under a lock merged by mcp-site (no exec, getenv, remote resources, custom dirs) | the assistant edits templates and hugo.toml |
| 2026-12-09 | Code workspace: a throwaway unkernel VM (fixed Alpine image) in the user's chat page, driven through mcp-vm (MCP <-> WebSocket bridge), opt-in module `code` | user choice; isolation without server RAM (quizz-vps: 1.9 GiB); IronClaw's own shell runs in its container next to its secrets |
| 2026-12-09 | Accounting: a separate MCP server `mcp-compta` (Dolibarr REST API), module `compta`; writes for admins only, with `confirmed: true` after the user's explicit yes | user choice (separate server); Dolibarr's own user rights bound the key |
| 2026-12-09 | `sso_domain` may be a list of domains | wagulu's admin signs in with an address outside wagu.lu |
| 2026-12-10 | `sso_domain` no longer restricts anything: every member listed in `[[users]]` signs in, whatever their address (added by hand by an admin) | user choice |
| 2026-12-10 | One Cargo workspace (one lock, one target/) and the images as *shards* described in `stack/shards.toml` (`wgd images gen` writes `build/Dockerfile` and `stack/images.yml`; one `WGD_IMAGE_<SHARD>` per image, the stacks unchanged). Default `mcp` / `agent` / `central`: the deployment units (a change in wgd-auth does not restart the teams' MCP, the VM is not shipped again for an MCP change); `split = true` one per binary (k8s) | user: a single binary rather than 10 builds, and easy to regenerate in shards |
| 2026-12-10 | `mode` in `stack/shards.toml`: `normal` (a binary per service), `split` (a binary and an image per service), `shards` (a binary per shard), `single` (one binary, one image). Every service crate is a library with a `pub fn main` and a two-line binary; a binary holding several is a generated crate (`build/bins/`) that runs the service named by argv[0] (links, as busybox) or `<it> <service> [args]`: nothing else changes with the mode | user: choose between shards, normal and single |
| 2026-12-10 | `wgd release`: one command for a release (wgd-cp installed and restarted only when its binary, config or unit changed, never during a task; `auth up`; the deployed teams one at a time), each step checked (wgd-cp `/health`, wgd-auth `/login` and `/health/cp` through wgd-cp's authenticated `/v1/ping`, containers running, agent `ready`, site and chat without 5xx), stopping at the first failure, with a timed summary | user: a deploy took a dozen manual commands |
| 2026-12-10 | The team's own GitHub through wagudesk's GitHub App (D6): installed on their org, the installation taken only if the user who came back from GitHub sees it (OAuth during installation); their repositories in mcp-git over HTTPS with one installation token (chosen repositories, Contents: write, 1 h, renewed every 50 min by wgd-cp in a file), no deploy keys | user choice (App rather than a token pasted by the team: not tied to a person, no long-lived secret, minimal rights) |
| 2026-12-09 | The site goes into the code workspace and back by archives (`vm_import_site`, `vm_export_tar` -> `load_from_vm`), mcp-site and mcp-vm talking directly with an internal key | user choice; the VM cannot clone the private workspace repo; changes still land in a proposal with the site editor's checks. **Replaced the same day by mcp-git (below)** |
| 2026-12-09 | Split: `mcp-git` (generic: the workspace and any repository of the org) holds the code, its tools, branches and rules, git over HTTP for the VM; `mcp-site` keeps proposals, previews, publication and is the workspace's check | user choice ("everything about code management goes into mcp-git", any repository); one place for git and GitHub; the VM works with plain git instead of archives |
| 2026-12-09 | A commit that breaks the site's build is refused, not saved and reported | the check runs before the branch moves (tools and pushes alike) |
| 2026-12-09 | Mail: a separate MCP server `mcp-mail`, generic IMAP/SMTP (Infomaniak, Gmail presets), shared and personal mailboxes; read, drafts, and send only after an explicit yes, bound to the exact message by a code | user choice (read + drafts + validated send; both kinds of mailbox; as gaston, but generic) |
| 2026-12-09 | DNS: our own MCP server `mcp-dns` (Infomaniak API) rather than a community Infomaniak MCP; only the customer's zones, wagudesk's domain always protected, writes for admins after a yes bound by a code | user choice (no official Infomaniak MCP; community ones need a broad token and expose far more than DNS) |
| 2026-12-09 | The VM reaches mcp-git as `git.internal`, served by mcp-vm's WISP relay (TCP pipe), with an 8 h token per user and repository in the clone's config | no hole in the egress policy; no GitHub credentials in the VM; the token is the user's own rights, short-lived |
| 2026-12-10 | Code workspace kept in the user's browser (OPFS disk per login, base image in Cache Storage), reset by a button; nothing on the server | user choice ("survive a reload … without storing the content on the server") |
| 2026-12-10 | Sign-in: a central wgd-auth (OpenID Connect: Infomaniak first, Google second) at auth.<domain>, gateways ask it on every request (forward_auth); a one-time ticket hands off to a host-only cookie per chat; basic auth only for local stacks | user choice (basic auth "fonctionne deux minutes"; central service, one OAuth app per provider; base of the self-service and superadmin pages); no shared cookie on sibling hosts running customers' scripts |
| 2026-12-10 | Telemetry through the server's existing OpenTelemetry collector: wgd adds an overlay config file (logs from journald named per compose service, Caddy metrics of each gateway on an internal :2020) rather than its own collector or Loki/Prometheus | user choice (the collector already exports to Grafana Cloud); the operator's config untouched; nothing new published |
| 2026-12-10 | LLM credit and model from the chat: a central wgd-llm holds OpenRouter's management key (never in a team's stack); each stack's mcp-llm asks it with a per-team key from the team's network; extra credit kept until used (limit = monthly + extra left, settled each month); one preset per team; a curated model list in wagudesk.toml | user choices (admins after an explicit yes; credit kept until used; curated list); the management key can make and change every key |
| 2026-12-10 | Backups: one archive per team per day, encrypted with age for the team's existing workspace key (public keys only on the server), to Infomaniak Object Storage (S3 on Ceph), by a systemd timer; restore decrypts on the operator's machine | user choice ("encrypt per organisation and put it on an Infomaniak S3"); a server or bucket leak reveals nothing; tools in an image, nothing installed on the host |
| 2026-12-10 | Extra AI credit is paid with Stripe (superadmins free): fixed packs in CHF with a margin, no invoice, live keys; Stripe API v2 where it exists (customer accounts, event destination with thin events), Checkout Sessions v1 for the payment; the session read back from Stripe before crediting, pending ones re-checked | user choices (packs, CHF + margin, no invoice, live); v2 has no payment API; an event is only a pointer, a lost one still credits |
| 2026-12-10 | Superadmin page in wgd-auth (sessions and superadmins already there), LLM actions through a separate admin API of wgd-llm (own key, wgd-auth's address only) rather than giving wgd-auth the management key | roadmap step 1 (user); the management key stays in one place |
| 2026-12-10 | Team page in wgd-auth for team admins: buy packs (Stripe Checkout through wgd-llm, back to the page), model, purchases, members read only; BYOK and member changes wait for the server control plane | roadmap step 2 (user); a team's OpenRouter key lives in its stack env, written by `wgd` from the laptop: switching to the team's own key needs the stack restarted with it |
| 2026-12-10 | Replace IronClaw with our own agent server in Rust, inspired by goose's stack (rmcp, agent-client-protocol, axum, opentelemetry) | user ("ironclaw is unlikely to be maintained"); the rest of wagudesk is Rust and axum already |
| 2026-12-10 | The code workspace moves into wgd-agent (`agent/src/vm/`): still MCP (`/mcp/vm` on loopback, the member's bearer), no separate mcp-vm process; its bridge, WISP and frame under the new page (`/v2/vm/`); IronClaw's WebUI loses its Terminal | user choice: one server fewer, the workspace a first-class part of the agent and its page |
| 2026-12-10 | IronClaw replaced by wgd-agent: the chat at the root of `chat-<id>` (`/v2/` 308 there), the gateway only signs in and passes the login with the stack's key (no IronClaw tokens, gateway keys, boot script or theme injection); persona from `stack/persona/` as `AGENT.md`; agent memory in mcp-git (workspace + `user-<login>`); the public `mcp-<id>.<domain>` route removed, MCP servers reachable only inside the stack. Postgres database and role keep the name `ironclaw` | IronClaw unlikely to be maintained; the private-IP MCP restriction was IronClaw's alone; renaming the database means a new volume and new dumps |
| 2026-12-10 | Images built on the operator's machine, content-tagged (hash of their sources and the platform), shipped with `docker save \| zstd \| ssh docker load` only when the server lacks the tag; `--remote-build` kept as a fallback | user ("docker build once, locally"); the small server took minutes per build; no registry to run or secure, unchanged images never resent |
| 2026-12-10 | Code workspace: files handed to the user (`vm_get`) kept in Postgres with their thread, downloaded by its owner only (always as an attachment); the call's thread found through the tool call id (`Source::decorate` + oi-kit's `_meta`); background jobs in the VM (`vm_exec_background`, `vm_job`); machine size per user in the browser's localStorage; a CodeMirror 6 editor beside the terminal rather than VS Code | access control by a join, deleted with the thread, backed up; the size depends on the device; code-server cannot run usefully in an emulated in-browser VM nor be reached from the page, VS Code web needs its own host page and a bridge filesystem |
| 2026-12-10 | "Envoyer maintenant" = steering (oi-kit `SteerOperation`: the message joins at the next step boundary, same run), not cancel + resend | cancelling cuts a tool call in flight and loses the text being written; a step is short, and Stop stays for "stop now" |
| 2026-12-10 | Chat files: uploaded raw to the thread, then named by the message; kept in the `attach` volume beside image_read's images, path `/workspace/attachments/<thread>/<id>` for the model and the tools | no base64 in the JSON body (20 MB files), one place for every chat attachment, the same path for image_read and the coming vm_put/vm_get |
| 2026-12-12 | Journal of sensitive actions (backlog 10): one table in the agent, written at the gate's answer and around each call (`Source::decorate`), not per tool; an answer it cannot read as done, or no answer, is « résultat inconnu »; admins read the team's, members what they asked for or approved | one place that sees every tool call and every yes; a failure or a cut after the yes is never shown as a success; the same admin/member split as the rest of the agent (a member's conversation stays hers) |
| 2026-12-12 | Shared conversations (backlog 09): an invitee's run is hers (her tools, bearer and memory, never the owner's); a gate waits for the member whose run asked, and only her; someone not invited gets 404, an invitee without the right 403; a new invitation needs the warning acknowledged; revoking (or leaving the team) ends her stream, stops her run, refuses her gate | nobody gains a right through a share (a participant can only do what she could already do, the owner's actions stay the owner's); the thread's existence is not told; the search and the journal follow the same access |
| 2026-12-12 | Journal follow-ups (backlog 10, user decisions): mail drafts journaled (« Brouillon de mail », no gate; the reminders' drafts of 04 as « Brouillon de relance », requester the task's owner); a CSV export (`/api/v1/journal.csv`, same filters and rules, `;`, BOM, formula cells prefixed with `'`); a member reads what concerns her: hers, her threads', a thread shared with her while it is, a team task she is in charge of now; 365 days kept | a draft lands in a mailbox others read, worth tracing though nothing is sent; an export the accountant opens in a French spreadsheet without running anything; an invitee already sees the thread's tool calls, and the person in charge of a team task answers for it, but a private conversation stays private |
| 2026-12-12 | Shared conversations, second lot (backlog 09): a task's run shares like a conversation; a whole scheduled task is shared from its page by the member it runs as (its runs as her, past and to come; still running as her, gates hers); a sub-agent is read with its parent, never shared alone; a participant attaches files, kept in the thread's one directory with their author; one view `shared_access` for every access check | user choice (tasks and files shareable; the owner still does not answer a participant's gates, the follow-up does not take over a departed owner's threads); a share only opens threads of who shared it; one directory per thread keeps deletion, listing and the runs' reading simple |
| 2026-12-12 | Shared tasks follow-up (backlog 09): an admin may share a team scheduled task on its owner's behalf; `task_shares.owner` (whose runs, set at share time, what `shared_access` joins on) apart from `shared_by` (who invited); the owner sees, may take back and is told of an admin's invitation | user choice (2026-12-12); keeping the rule that a share only opens the runs of one member, the task's owner when shared, never the admin's own threads, and an owner change does not open the new owner's runs |
| 2026-12-13 | Shared tasks, former owners (backlog 09): on a team task's page, the invitations to a former owner's runs (still open after an owner change) are listed by that owner, « ancien propriétaire »; an admin sees and takes back all of them, the former owner (still a member) hers, the new owner not (they do not open her runs); taking back settles access as any revocation, the former owner told when it is not her | user choice (2026-12-13 « Oui, lister et retirer »): before, only the invitee could end such an invitation, by leaving; the former owner shared those runs, so she keeps the say on them |
| 2026-12-13 | Connectors (backlog 11): a catalogue in the repository (`agent/connectors.toml`, built in), read-only entries with an allow-list of tools; an admin turns one on per team after the page showed what it reads and sends; each active one is an endpoint of the agent itself (`/mcp/connector/<id>`) that lists the approved tools from the last check and forwards calls with the credential, sealed in the agent's database with a key from gopass; not journaled | no free install; the allow-list and revocation enforced where every call passes, not trusted to the remote nor to oi-kit's listing; no remote reached at start or per turn, so an outage is a clear tool error and a state on the page, never a blocked run; the credential never in the model's context nor in clear in the backups |
| 2026-12-13 | Pull requests on GitHub (backlog 13): in the agent (built-in tools `github_pr_open`, always asked and journaled, and `github_pr_status`), not in mcp-git: the agent has the gate, the journal and the page; mcp-git only says which repositories are on GitHub (`/internal/repos`) and the branches. Draft only, base = the default branch, head never the default nor a protected branch, no push and no merge from the agent, the open one found again rather than a duplicate; an admin authorises each repository (its GitHub name kept); the token in a file on the server (`AGENT_GITHUB_TOKEN_FILE`), the API's address configurable (`AGENT_GITHUB_API`, the tests' fake GitHub) | user choice (2026-12-13) of fiche 13; the branches already reach GitHub through mcp-git's mirroring, so the smallest path is a GitHub REST call from where the gate and the journal already are |
| 2026-12-13 | Connectors page for the team's admins only: `GET /api/v1/connectors` is 403 for members and their sidebar has no « Connecteurs »; their assistant still uses the active connectors | user decision (2026-12-13): which third parties read what is an admin's concern; members do not need the catalogue to benefit from it |
| 2026-12-13 | The agent's GitHub token for pull requests written and renewed by wgd-cp from wagudesk's GitHub App (`customers/<id>/agent/github.token`, a second installation token next to mcp-git's: same repositories, Pull requests write, Checks, Commit statuses and Metadata read, no Contents), only when the installation was granted those permissions; otherwise no file (the feature stays off) and wgd-cp says which are missing; the agent looks at the file on each use, so it turns on and off without a restart | user decision (2026-12-13); a token missing permissions would only get 403s, a missing file already means « off » in the agent; least privilege: mcp-git's token cannot open pull requests and the agent's cannot push |
| 2026-12-19 | Interactive browser (backlog 12): a browser without JavaScript inside wgd-agent (its own cookie jar, the egress policy of `http_fetch`, the allowed sites of customer.toml `[browser] sites`), not a headless Chromium: no new service nor process, a few hundred KiB per session, each team's cookies in its own wgd-agent; the person signs in herself in the chat page (confirmed, journaled, never seen by the model), the assistant never sends a form. Module `browser`, off by default | default choice, to confirm by the user: the simplest and safest that fits the server (3.8 GiB, shared by every team); a shared Chromium (512 MiB to 1 GiB, one session at a time) is the next step if a pilot portal needs JavaScript (docs/BACKLOG.md 12) |
| 2026-12-19 | Telegram (backlog 07): the agent reads its bot by long polling (outgoing only) rather than a webhook: the gateway signs every request in through wgd-auth and the edge serves one name per team, so a webhook would need a public route around the sign-in; polling needs nothing opened and works on a local stack too. Linked only by a one-time code made on the page; answers as a link by default (the text on the member's choice); a gate is confirmed in wagudesk only; notifications as a push (title and state) | user choice of Telegram as the pilot; the safest defaults where the fiche leaves it open ("default choice, to be confirmed", docs/BACKLOG.md 07) |
| 2026-12-19 | Dictation (backlog 20): transcribed by an audio model through the team's own LLM key (OpenRouter, `google/gemini-3.5-flash-lite` by default, on the team's credit), not the browser's speech recognition; the page sends one 16 kHz mono WAV, the text only fills the input field, the audio is kept nowhere; module `voice` off by default | default choice, to confirm: the browser's recognition is free but sends the voice to Google (Chrome) or Apple without the team's say, works live only (no file), not in Firefox; a Flash-Lite minute costs well under a cent and stays on the provider the team already uses |
| 2026-12-19 | Routines (backlog 18): in the agent, not a new service; the steps made with the stack's MCP client of the reminders (dunning.rs `Mcp`), as the person; read tools only (an allow-list in the code, checked when a file is read), so the gate's yes is asked once on `routine_run` before any step when a step would ask, and the journal sees each call as the model's; a stop is an error with no file; a team may write its own in `assistant/routines.toml`; off by default per team. The pause for a decision is fiche 06's (procedures), not a routine's | default choices to confirm (2026-12-19): the smallest path that keeps the existing gate, journal and rights; nothing that writes until the read-only routines are tried |
| 2026-12-19 | Personal API tokens (backlog 19, GitHub #21): checked by the agent behind the gateway (Caddy only routes a `wgdp_` bearer on `/api/v1/*` past the sign-in, with the stack's key), not by wgd-auth; hashed (SHA-256) in the agent's database, shown once, 30 days by default and 90 at most, an allow-list of routes (her conversations: send, follow, answer a confirmation, stop, tasks) through the page's own handlers; nothing an admin page offers, even to an admin; made and revoked in the journal; module `api` off by default (defaults to confirm) | the agent already holds the members, the rights and the journal, and a check there cannot be skipped by another route; an allow-list keeps a leaked token from reaching what was never meant for scripts; the page's handlers keep « what she may do » in one place |

# How wagudesk works

wagudesk · main @ e18fb5a · 2026-12-10 · in production: wagulu, lagouttedor

Each team has its own stack: a gateway that checks who is talking, its assistant (wgd-agent), and MCP servers that alone hold the company's credentials. Overview first; click a block for its details.

[Sign-in](#sign-in-and-the-path-of-a-request) [Inside wgd-agent](#inside-wgd-agent) [Life cycle of a task](#life-cycle-of-a-task) [Tools and confirmations](#tools-and-confirmations) [Code workspace](#code-workspace-the-vm) [Editing the site](#editing-the-site) [Deployment](#deployment) [Who holds what](#who-holds-what)

## Overview

Solid blue line: the path of a message. Ochre dotted line: to the outside. Every block leads to its details.

## Sign-in and the path of a request

[↑ overview](#overview)

```mermaid
sequenceDiagram
  autonumber
  participant N as Browser
  participant E as Edge (host Caddy)
  participant P as Team gateway
  participant A as wgd-auth
  participant G as wgd-agent
  N->>E: GET chat-ID.desk.wagu.lu
  E->>P: to the team's .10 address
  P->>A: is this session valid for the team?
  alt no session
    A-->>N: sign-in page (Infomaniak, Google, password)
    N->>A: signs in
    A-->>N: single-use ticket
    N->>P: /__wgd/auth/callback?ticket=…
    P-->>N: wgd_session cookie (this host only)
  end
  A-->>P: yes: login
  P->>G: request + X-Wgd-User + gateway key (no Cookie or Authorization)
  G-->>N: page, API, SSE stream
```

- The public edge serves four names per team: the site (`ID.desk…`), the previews, the chat, and `auth.desk…`. None of them leads to the MCP servers.
- The gateway asks wgd-auth **on every request**: removing someone from the team signs them out at once.
- The identity is set by the gateway, never taken from the browser; the agent checks the gateway's key.
- Locally (`wgd up`), the same stack runs behind a local edge with basic authentication.

## Inside wgd-agent

[↑ overview](#overview)

```mermaid
flowchart LR
  subgraph API["API /api/v1"]
    th["threads, messages, cancel"]
    ev["events: thread and member (SSE)"]
    fl["files, images"]
    pm["permissions, tasks"]
  end
  subgraph RUN["Runs and tasks"]
    tk["tasks.rs: status, limits, resume"]
    rn["run.rs: oi-kit machine"]
  end
  subgraph PR["Prompt"]
    ps["persona AGENT.md"]
    me["team + member memory, skills"]
  end
  subgraph TL["Tools"]
    gt["gate (confirmations)"]
    bi["/mcp/agent: list_tools, http_fetch, improvement_note"]
    mm["/mcp/memory"]
    vm["/mcp/vm → tab"]
    ex["the stack's MCP servers"]
  end
  th --> tk --> rn
  rn --> PR
  rn --> gt --> bi & mm & vm & ex
  rn --> llm(["OpenRouter"])
  rn --> db[("Postgres")]
  tk --> ev
```

- A message starts a **run** on the server; closing the tab does not stop it.
- Each turn: the prompt is rebuilt (persona, team name and tone, team and member context, skills index), then inference, then tools, up to 40 turns.
- Tools go through the **gate** first; those that need a confirmation wait for the button.
- Three MCP servers live inside the agent itself (memory, basic tools, VM), called locally with the member's bearer, like the others.

## Life cycle of a task

[↑ overview](#overview)

```mermaid
stateDiagram-v2
  [*] --> queued: message (limit reached)
  [*] --> running: message
  queued --> running: a slot frees up
  running --> waiting: tool to confirm
  waiting --> running: Confirm / Refuse
  running --> done: answer finished (summary)
  running --> failed: error, credit used up
  running --> cancelled: Stop
  running --> interrupted: agent restart
  interrupted --> running: resumed once
  done --> [*]
  failed --> [*]
  cancelled --> [*]
```

- A thread is a **task**: kind (`chat` today), status, summary. Each run is a row in `runs` (start, end, reason, calls, usage).
- At startup, cut-off runs become `interrupted` and are restarted once from the saved conversation; a cut-off tool call gets an "interrupted" error, it is not replayed.
- The page follows everything through `/api/v1/events`: badge and « Tâches » (Tasks) view, confirmation possible from the list.
- Limits: parallel runs per kind, turns per task. No price cap; only the team's credit stops it.
- Coming (docs/BACKGROUND.md): background tasks, sub-agents, scheduled tasks, server-side VM.

## Tools and confirmations

[↑ overview](#overview)

```mermaid
flowchart TD
  M["The model calls a tool"] --> G{"A gate rule?"}
  G -- no --> C["Direct call"]
  G -- yes --> B["Confirm / Refuse button"]
  B -- Refuse --> R["Nothing is done, the model is told"]
  B -- Confirm --> C
  C --> S["MCP server, with the member's bearer"]
  S --> V{"The server checks: role, two-step call code"}
  V -- ok --> X["Dolibarr, mail, DNS, git, site, credit"]
  V -- refused --> E["Error explained to the model"]
```

- **Default rules**: publish the site, write to accounting, send an e-mail, change DNS, change model, buy credit.
- **Always** (cannot be changed): change the team's memory, `http_fetch` other than GET.
- Admins adjust the rules on the « Confirmations » page; they live in `assistant/permissions.toml` in the team's repository.
- The persona does not ask again "do you confirm?": the button is the only confirmation. Authority stays in the servers.
- Servers: site, git (including memory), compta, mail, dns, llm. Each one only sees the SHA-256 of the bearers.

## Code workspace (the VM)

[↑ overview](#overview)

```mermaid
sequenceDiagram
  participant M as Model
  participant A as wgd-agent (/mcp/vm)
  participant H as Bridge (WebSocket)
  participant T as Member's tab
  participant V as Alpine VM (WASM)
  participant W as WISP (agent)
  M->>A: vm_exec / vm_put / vm_get …
  A->>H: operation + arguments
  H->>T: to the last opened tab
  T->>V: runs in the VM
  V->>W: outgoing network
  W-->>V: public only (+ git.internal → mcp-git)
  V-->>T: result
  T-->>A: response (files in base64)
  A-->>M: tool result
```

- The VM runs **in the browser**: disk in the OPFS, nothing on the server. No open tab, no VM.
- Tools: exec, read, write, replace, put (an attachment into the VM), get (a file to the member, downloadable), exec_background and job (long commands), git_clone.
- The VM's network goes through the agent's WISP: public addresses only; `git.internal` leads to the team's repositories.
- In the page: terminal, file editor, machine size (CPU, RAM) at the next start.

## Editing the site

[↑ overview](#overview)

```mermaid
flowchart LR
  A["proposal_start"] --> B["branch wagu/ID in the workspace repository"]
  B --> C["page_edit, piece_upsert, file_replace, src_apply"]
  C --> D{"hook: does the site build?"}
  D -- no --> C
  D -- yes --> E["proposal_preview → preview-ID.desk…"]
  E --> F{"does an admin publish?"}
  F -- later --> C
  F -- yes, confirmed --> G["merge into main → new r-TIME → live"]
  G --> H["GitHub mirror ws-ID"]
  G -.-> I["publication_revert: same path in reverse"]
```

- A proposal is a private draft: a branch, nothing visible to visitors. Any member can prepare one.
- Each commit is checked by mcp-git and mcp-site: the site must build (Hugo), and only the site's files change.
- The preview opens through a token link, which sets a cookie; the site is served as is by the edge.
- Publishing: admins only, confirmed in the interface. Going back goes through a proposal, like everything else.

## Deployment

[↑ overview](#overview)

```mermaid
flowchart TD
  A["wgd deploy ID (laptop)"] --> B["images.yml: tag = hash of sources + platform"]
  B --> C{"already built here?"}
  C -- no --> D["docker build (once)"]
  C -- yes --> E
  D --> E{"does the server already have it?"}
  E -- no --> F["docker save | zstd | ssh docker load"]
  E -- yes --> G
  F --> G["config, secrets (stdin), 0600 files"]
  G --> H["docker compose up (no build)"]
  H --> I["edge regenerated, reloaded"]
  I --> J["cleanup: keeps tags in use + the last N"]
```

- The server no longer builds anything: an image whose sources have not changed keeps its tag, is neither rebuilt nor resent, and serves all teams.
- No registry: nothing more to run or secure on the server.
- Secrets go through SSH's standard input, never on a command line.
- First real deployment done today for wagulu and lagouttedor.

## Who holds what

[↑ overview](#overview)

| Secret or data | Where | Who uses it |
| --- | --- | --- |
| The team's OpenRouter key | `secrets.env` (0600) on the server, gopass | wgd-agent (inference), mcp-site (vision) |
| A member's MCP bearer | gopass; the agent has it in `members.json`; the servers only have its SHA-256 | the agent, on the member's behalf |
| Dolibarr, mail, DNS credentials | gopass → the MCP server concerned | mcp-compta, mcp-mail, mcp-dns only |
| Gateway key | gopass | the gateway sets it, the agent checks it |
| GitHub deploy keys | one per repository (0600) | mcp-git (mirror) |
| The team's age key | gopass; the public key on the server | encrypted backups |
| Memory, confirmation rules | `workspace` and `user-LOGIN` repositories (mcp-git) | the agent; admins for the team |
| Chat files | `attach` volume; Postgres for those handed over by vm_get | the thread's owner only |

Taken from the code of wagudesk/wagudesk (main @ e18fb5a, 2026-12-10). Full details: docs/PROJECT.md, docs/BACKGROUND.md, docs/deploy.md.

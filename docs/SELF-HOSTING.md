# Team model and self-hosting

Card 22 of [BACKLOG.md](BACKLOG.md), GitHub issue #24. This document says
**what runs where**, **what goes to whom**, and how a team plugs in
**its own model** (a provider it chooses, or a model it runs itself:
Ollama, vLLM, llama.cpp server, LiteLLM…).

The card separates two decisions. The MVP does the first one:

1. **Choose where requests to the model go**: done (2026-12-19),
   see below.
2. **Host all of wagudesk at the customer's**: not done, not promised. It
   first needs a documented deployment profile, updates, and a
   **restore on a fresh instance, demonstrated** (the card's criterion).
   The "What runs where" part is the starting point.

## What runs where

Everything runs on the **wagudesk server** (quizz-vps, Debian), one Docker
stack per team (`wagudesk-<id>`), except what is marked "outside".

| Piece | Where | What it keeps |
|---|---|---|
| Gateway (Caddy) | server, team stack | nothing (sign-in, then everything to the agent) |
| wgd-agent (chat, tasks, tools) | server, team stack | nothing on disk apart from Postgres and the `attach` volume |
| Postgres | server, team stack | conversations, tasks, log, notifications |
| mcp-site, mcp-git, mcp-mail, mcp-compta, mcp-dns, mcp-llm | server, team stack | repositories (site, memory, code), proposals |
| Code workspace (VM) | server, inside the agent (or the shared server machine) | the VM's workspace |
| wgd-auth (sign-in), wgd-llm (AI credit) | server, once for the whole server | accounts, credit |
| wgd-cp (`wgd serve`) | server | secrets vault (`age`), team history |
| Backups | **outside**: Infomaniak Object Storage (S3) | archives encrypted with the team's key (unreadable by the server) |
| AI model | **outside**: OpenRouter then the model's provider, **or** the team's endpoint | what the provider keeps under its terms |

## What goes to whom

| Data | Recipient | When |
|---|---|---|
| Messages, conversation history, assistant instructions (persona, relevant memory), tool results, attachments read | **the model**: OpenRouter (which forwards to the provider pinned by the preset) **or only** the team's endpoint | every turn |
| Images (image reading, `image_read`) | the same model (`VISION_MODEL`); if the team's model cannot read images, **nowhere** | when the assistant looks at an image |
| Identity at sign-in | Google or Infomaniak (OpenID), depending on the button chosen | at sign-in |
| Payments (credit packs) | Stripe | at purchase |
| Repositories, pull requests | GitHub (repository `ws-<id>`, the team's App) | modules concerned |
| Mail, accounting, DNS | the team's mailbox, Dolibarr, DNS API | modules turned on |
| Pages read (`http_fetch`) | the requested site | when the assistant reads a page |
| Device notifications | the browser's push service (end-to-end encrypted content) | if the person turned them on |
| Technical logs, metrics | Grafana Cloud | if `[otel]` is on for the server |
| Backups | Infomaniak Object Storage, encrypted | once a day |

The chat tells everyone: at the bottom of the sidebar, **« IA »** followed by
the address messages go to (`OpenRouter`, or the endpoint host with
« modèle de l'équipe » (team model)); details on hover. The team page
(wgd-auth) also tells admins.

## Plugging in the team's model

### What you need

- An **OpenAI-compatible** server: `GET <url>/models` and
  `POST <url>/chat/completions` (with streaming). This is the case for Ollama
  (`http://<host>:11434/v1`), vLLM (`--api-key`), llama.cpp server,
  LiteLLM, and most providers (Mistral, mammouth.ai…).
- A model that can **call tools**: the assistant acts only through
  them. Without that, `wgd` refuses the endpoint. On the server side:
  vLLM `--enable-auto-tool-choice --tool-call-parser <parser>`,
  llama.cpp `--jinja`, Ollama a model tagged "tools".
- The wagudesk server must **reach it**:
  - over `https://` on the Internet, with a key;
  - or over `http://` **only to a private address** (127/8, 10/8,
    172.16/12, 192.168/16, 100.64/10 for Tailscale-type VPNs, IPv6 fd00::/8,
    a name without a dot or ending in `.internal`, `.local`, `.lan`): a model
    on the team's private network or VPN. The key then travels in clear on
    that network.
- A key: Ollama does not ask for one; put any text of at least
  8 characters (for example `ollama-local`).

### The command (wagudesk operator)

```sh
printf '%s\n' '<key>' 'url: http://10.8.0.5:11434/v1' 'model: qwen3:14b' \
  | wgd byok <id> set-endpoint --remote
```

Before saving anything, `wgd` checks
(`cp/src/endpoint_check.rs`):

```mermaid
flowchart TD
  S["wgd byok ID set-endpoint (key, url, model on stdin)"] --> M{"GET /models: answers, key accepted, model listed?"}
  M -- no --> R["refused: nothing saved (reason, list of models)"]
  M -- yes --> T{"test tool ping: called?"}
  T -- no --> R
  T -- yes --> I{"small red image: says red?"}
  I -- yes --> V1["vision: yes"]
  I -- no --> V0["vision: none (images go nowhere)"]
  V1 --> K["vault ID/llm/endpoint"]
  V0 --> K
  K --> A["customer.env: LLM_BASE_URL, LLM_MODEL, VISION_MODEL, LLM_OWN=1; agent, mcp-site, mcp-llm recreated"]
  A -. "applying fails" .-> B["old setting back"]
```

1. `GET /models`: the endpoint answers and accepts the key; if it lists
   its models, the chosen model must be among them (otherwise: the list is offered).
2. A call with a test tool (`ping`): the model must call it.
   Otherwise the refusal says why (the server's answer, or "answered with
   text") and what to change.
3. A call with a small red image: if the model says "red", images go
   through it (`vision: yes`); otherwise they go nowhere and
   `image_read` answers that the model cannot read images
   (`VISION_MODEL=none`).

The result is kept in the vault (`<id>/llm/endpoint`: key, `url:`,
`model:`, `vision:`), then applied: `customer.env` gets
`LLM_BASE_URL`, `LLM_MODEL`, `VISION_MODEL` and `LLM_OWN=1`; the agent,
mcp-site and mcp-llm are recreated. If applying fails, the old setting
comes back. Each attempt is in the team history (`byok.set`).

Back to the wagudesk model: `wgd byok <id> remove --remote`.

### What it changes

- **No fallback.** The agent has a single endpoint, with no backup
  list: if the team's model does not answer, the task fails
  (« Échec » (failed), notified like the others) and **nothing is sent to
  another provider**. Checked by `tests/agent.mjs` (block i24).
- **Costs.** No wagudesk credit (wgd-llm treats the team as BYOK:
  no limit, no packs, gauge hidden). The agent counts tokens but **no
  cost** (`LLM_OWN=1`), even if the endpoint reports one: it is not
  wagudesk's bill.
- **Quality.** Small local models call tools less well than large
  ones: the check proves they can do it, not that they do it well.
  Try them on real tasks before relying on them.

## Outside the MVP, still to do

- Choice of endpoint by the team admin from their page (today the
  wagudesk operator sets it; the page only displays it).
- Several models per team, or a different model for images.
- Host all of wagudesk at the customer's (deployment profile, updates,
  restore demonstrated on a fresh instance).
- Real trial with an Ollama or a vLLM on a team's network.

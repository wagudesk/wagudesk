# wagudesk

PoC: give small companies (several users each, isolated from each other) a chat
assistant that manages their website, mail, DNS and accounting ("add this
article to my shop", live preview, publish after a yes).

## Model

- **One stack per customer** (its own containers, Postgres DB, network,
  sign-in restricted to the customer's members): a gateway (Caddy), the
  team's agent (**wgd-agent**, our own Rust agent server, with its chat page
  and an in-browser code workspace), the MCP servers.
- **Company credentials never reach the agent**: they are held by custom
  **MCP servers** (Rust, HTTP, inside the stack only) that expose narrow
  tools (site proposals and publication, mail, DNS, accounting, LLM credit)
  and check who is calling (one bearer per member).
- **One workspace repo per customer** (private GitHub repo generated from
  `template/workspace`): sites (Hugo), the assistant's memory and skills,
  customer settings. Every site change is a git branch → preview → merge:
  history, audit and revert for free.

## Layout

| Path | What |
|---|---|
| `cp/` | control plane CLI `wgd`: customers, stacks, users, deploy, backups |
| `agent/` | `wgd-agent`: the team's agent server (threads, tools, gates, memory, code workspace) |
| `ui/` | the chat page (SvelteKit), served by wgd-agent |
| `mcp/` | MCP servers (one crate each): `site`, `git`, `mail`, `compta`, `dns`, `llm` |
| `stack/` | per-customer stack: `compose.yml`, `gateway/`, `persona/`, `brand/`, `pki/`, `backup/`; shared services `auth/` (sign-in), `llm/` (credit), `edge*/` |
| `template/workspace/` | the customer workspace repo template (private repos `ws-<customer>` in the GitHub org `wagudesk`) |
| `tests/` | end-to-end tests (see docs/PROJECT.md §13) |
| `docs/` | the documentation (single source) |
| `docs-site/` | the documentation site (Astro Starlight): reads `docs/`, display only |

## Documentation

All documentation is in [docs/](docs/README.md), written once as plain
Markdown: the user guide, operations, developers, and the technical
reference ([docs/PROJECT.md](docs/PROJECT.md)). The same files are published
as a site at https://docs.desk.wagu.lu by `wgd docs` (source of the site:
`docs-site/`, display only).

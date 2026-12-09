# wagudesk

PoC: give small companies (several users each, isolated from each other) a chat
assistant — [IronClaw](https://github.com/nearai/ironclaw) — that manages their
website, mail and accounting ("add this article to my shop", live preview,
publish after a yes).

![The chat (Wagu) with the code workspace open: the assistant reports a site change and its preview link; below, a throwaway Alpine VM running in the browser](docs/images/chat.png)

## Model

- **One IronClaw instance per customer** (its own container, Postgres DB,
  master key, SSO restricted to the customer's domain). IronClaw does not
  document isolation between tenants inside one instance.
- **Company credentials never reach IronClaw**: they live in the customer's
  workspace repo (sops/age) and are read by custom **MCP servers** (Rust, HTTP),
  which expose narrow tools (`site.propose`, `site.publish`, `dns.update`, …).
- **One workspace repo per customer** (private GitHub repo generated from
  `template/workspace`): sites (Hugo), Dolibarr config, mail/DNS settings,
  customer skills, encrypted secrets. Every site change is a git branch → preview
  → merge: history, audit and revert for free.

## Layout

| Path | What |
|---|---|
| `cp/` | control plane CLI: `new-customer`, `up`/`down`/`status`, `add-user` |
| `mcp/` | custom MCP servers (Rust workspace): `site`, `mail`, `compta`, `dns`, `common` |
| `stack/` | per-customer stack: IronClaw image, compose template |
| `template/workspace/` | the customer workspace repo template (private repos `ws-<customer>` in the GitHub org `wagudesk`) |
| `skills/` | skills shared by all customers (`SKILL.md`) |
| `docs/` | plan, findings, decisions |

## Documentation

- [docs/PROJECT.md](docs/PROJECT.md): the whole project (architecture,
  stack, auth, secrets, `wgd`, IronClaw findings, tests, runbooks, status).
- [docs/plan.md](docs/plan.md): steps and findings log.

## Deploy / continue elsewhere

See [docs/deploy.md](docs/deploy.md).

## Status

See [docs/plan.md](docs/plan.md).

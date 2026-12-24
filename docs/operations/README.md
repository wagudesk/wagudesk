# Operations

For the operator: whoever runs the wagudesk server and its teams. Day to
day, most team changes are made from the web pages (superadmin page,
team pages) through **wgd-cp** on the server; the operator's machine
runs **`wgd`** for releases, first installs and repairs.

```mermaid
flowchart LR
  subgraph OP["Operator's machine"]
    wgd["wgd + gopass + Docker (builds images)"]
  end
  subgraph SRV["Server"]
    edge["Edge (host Caddy, 80/443)"]
    cp["wgd-cp (systemd, vault)"]
    central["wgd-auth + wgd-llm (one per server)"]
    stacks["One stack per team: gateway, agent, Postgres, MCP servers"]
  end
  wgd -- "ssh: images, stack/, wgd commands" --> cp
  edge --> central
  edge --> stacks
  central -- "page actions" --> cp
  cp -- "docker compose, edge" --> stacks
  stacks -- "model calls" --> OR(["OpenRouter"])
  central -. "payments" .-> ST(["Stripe"])
  stacks -. "repositories" .-> GH(["GitHub"])
  SRV -. "nightly, encrypted" .-> S3(["S3 backups"])
```

*Who talks to whom. Details: [technical reference §2](../PROJECT.md#2-architecture)
and [Control plane design](../CONTROL-PLANE.md).*

## Pages here

- [Configuration](configuration.md): `wagudesk.toml` (the control plane)
  and `customer.toml` (each team).
- [Modules](modules.md): what each team module does, what it needs, how
  to turn it on.

## Where each topic is documented

Each topic is written once; this table points to it.

| Task | Where |
|---|---|
| What runs on the server, network layout | [Technical reference §2](../PROJECT.md#2-architecture), [§4](../PROJECT.md#4-the-customer-stack), [§5](../PROJECT.md#5-networking) |
| Prerequisites, first deployment of a team, moving to another machine | [Deploying](../deploy.md) |
| Releasing a new version (`wgd release`) | [Deploying › A release](../deploy.md#a-release-everything-in-one-command) |
| Every `wgd` command | [Technical reference §8](../PROJECT.md#8-the-control-plane-wgd) |
| Sign-in, providers, passwords, superadmins | [Technical reference §6](../PROJECT.md#6-authentication-and-identity) |
| Secrets: gopass paths, files, rules | [Technical reference §7](../PROJECT.md#7-secrets) |
| AI credit, models, Stripe, OpenRouter presets | [Technical reference §11g](../PROJECT.md#11g-llm-credit-and-model-mcpllm-stackllm) |
| A team's own model (BYOK endpoint) | [Team model and self-hosting](../SELF-HOSTING.md) |
| wgd-cp, the superadmin and team pages, the GitHub App | [Control plane design](../CONTROL-PLANE.md) |
| Backups and restore, telemetry | [Technical reference §8](../PROJECT.md#8-the-control-plane-wgd) (Backups, Telemetry) |
| Page screenshots (wgd-shot) | [Deploying › Page screenshots](../deploy.md#page-screenshots-the-shared-renderer-wgd-shot-not-installed-yet) |
| Runbooks: local stack, users, persona, restore | [Technical reference §14](../PROJECT.md#14-runbooks) |
| Known issues and status | [Technical reference §16](../PROJECT.md#16-status-known-issues-next-steps) |

## The few rules that matter

- **Releases**: build on the operator's machine, ship to the server;
  the server never builds. Release from a clean, committed `main`, and
  never edit the tree while `wgd release` runs (images are tagged from it).
- **Secrets** never go on a command line or in logs: stdin or files
  only. A team secret is write-only once stored.
- **Team settings are commits** in the team's workspace (`customer.toml`):
  history and author come for free; redeploy after a change made by hand.
- **The QA team** (`qa`) is the place to test a release on production
  without touching real teams; see `qa/README.md` in the repository.

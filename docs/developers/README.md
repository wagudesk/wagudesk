# Developers

For developers and contributors. wagudesk is one repository: a Rust
workspace (the control plane, the agent server, the sign-in, the MCP
servers), two SvelteKit apps (the chat page, the sign-in pages), the
per-team stack (Docker Compose, Caddy), the workspace template and the
tests.

What each part of the repository becomes:

```mermaid
flowchart LR
  CP["cp/"] --> WGD["wgd (operator) = wgd-cp (wgd serve, server)"]
  SH["stack/shards.toml"] -- "wgd images gen" --> DF["build/Dockerfile, stack/images.yml"]
  DF --> IA["image agent: agent/ + ui/ + stack/skills/ + VM"]
  DF --> IM["image mcp: mcp/site, git, compta, mail, dns, llm"]
  DF --> IC["image central: stack/auth/ + ui/auth/, stack/llm/"]
  RN["runner/"] --> IR["image vm-runner"]
  LS["lib/secrets/"] -. "used by" .-> IA & IM
  TPL["template/workspace/"] -- "wgd publish-template" --> GHT(["GitHub workspace-template → ws-ID"])
  DOC["docs/ + docs-site/"] -- "wgd docs" --> DS(["docs.domain"])
  TS["tests/"] -. "run against stacks" .-> IA
```

## Pages here

- [Developing wagudesk from wagudesk](self-development.md): the wagulu
  assistant as a developer (CI runner, merge and release from the chat).
- [The team's AI providers (BYOK)](llm-providers.md): design of the
  admin-configured providers and models per usage.
- [Everything wgd does for a team, from the superadmin page](superadmin-parity.md):
  design of the superadmin page's parity with `wgd`.
- [The product and its deployments](deployments.md): what stays in this
  repository, what each installation keeps in its own.
- [Contributing](contributing.md): set up, build, test, conventions,
  where to write documentation.

## Where each part is documented

The in-depth description of every component is the
[technical reference](../PROJECT.md); this table is its map. Code is the
final reference: each section names its files.

| Part | Code | Reference |
|---|---|---|
| Overall architecture | — | [§2](../PROJECT.md#2-architecture) |
| Repository layout | — | [§3](../PROJECT.md#3-repository-layout) |
| A team's stack: services, volumes, environment | `stack/compose.yml` | [§4](../PROJECT.md#4-the-customer-stack) |
| wgd-agent: API, runs, tasks, tools, gate, journal, sharing, browser, connectors, skills, routines, Telegram, MQTT, tokens, trajectories | `agent/` | [§4 › Agent container](../PROJECT.md#agent-container-agent) |
| The chat page: steering, panel, files, dictation, phone | `ui/` | [§4 › Chat ergonomics](../PROJECT.md#chat-ergonomics-2026-12-10) |
| Networking | `stack/`, `cp/src/remote.rs` | [§5](../PROJECT.md#5-networking) |
| Sign-in (wgd-auth), gateway, roles, MCP bearers | `stack/auth/`, `stack/gateway/`, `ui/auth/` | [§6](../PROJECT.md#6-authentication-and-identity) |
| Secrets | `cp/src/util.rs`, `lib/secrets/` | [§7](../PROJECT.md#7-secrets) |
| `wgd`, images, backups, telemetry | `cp/` | [§8](../PROJECT.md#8-the-control-plane-wgd) |
| wgd-cp (server control plane, web pages' API) | `cp/src/serve.rs` | [Control plane design](../CONTROL-PLANE.md) |
| The team workspace and its site theme | `template/workspace/` | [§9](../PROJECT.md#9-the-customer-workspace), [§10](../PROJECT.md#10-the-site-theme-hugo-atelier) |
| mcp-site: proposals, previews, publication, photos, screenshots | `mcp/site/` | [§11](../PROJECT.md#11-mcp-site) |
| mcp-git: repositories, mirroring, internal API | `mcp/git/` | [§11a](../PROJECT.md#11a-mcp-git-the-code-repositories) |
| Persona and memory (prompt, tools, budget) | `stack/persona/`, `agent/src/memory.rs` | [§11b](../PROJECT.md#11b-the-assistants-persona-wagu), [Memory design](../MEMORY.md) |
| Code workspace (browser VM, server VM) | `agent/src/vm/`, `agent/vm-web/`, `runner/` | [§11c](../PROJECT.md#11c-code-workspace-agentsrcvm-module-code), [Background tasks design §6](../BACKGROUND.md) |
| mcp-compta, mcp-mail, mcp-dns | `mcp/compta/`, `mcp/mail/`, `mcp/dns/` | [§11d](../PROJECT.md#11d-accounting-mcpcompta-module-compta), [§11e](../PROJECT.md#11e-mail-mcpmail-module-mail), [§11f](../PROJECT.md#11f-dns-mcpdns-module-dns) |
| AI credit, models, wgd-llm, mcp-llm, Stripe | `mcp/llm/`, `stack/llm/` | [§11g](../PROJECT.md#11g-llm-credit-and-model-mcpllm-stackllm) |
| Background runs, sub-agents, scheduled tasks | `agent/src/tasks.rs`, `subtasks.rs`, `schedule.rs` | [Background tasks design](../BACKGROUND.md) |
| Tests: every suite and its command | `tests/` | [§13](../PROJECT.md#13-tests) |
| History: why our own agent replaced IronClaw | — | [§12](../PROJECT.md#12-ironclaw-what-we-learned-history), [wgd-agent design](../AGENT.md) |
| Decisions | — | [§17](../PROJECT.md#17-decision-log) |

A visual tour of the request path, a task's life, tools and deployment
is in [How wagudesk works](../map-wagudesk.md).

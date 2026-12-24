# The product and its deployments

Design, decided 2026-12-24. The wagudesk repository is **the product**: it
must not know any particular installation (a server's name, its address, a
domain, an operator's e-mail or password store). Each installation — a
**deployment** — keeps what is its own in a **private repository of its
own**.

## Decisions

| Question | Decision |
|---|---|
| Where a deployment's configuration lives | its own private repository (e.g. `<org>/deploy-<name>`): its `wagudesk.toml`, its operations README (server, address, DNS, teams), its QA settings |
| How `wgd` finds it | `--deployment <dir>` or `WGD_DEPLOYMENT=<dir>`; the product's `wagudesk.toml` keeps only generic defaults; the deployment's file overrides it, key by key |
| Secrets | every secret under the deployment's gopass prefix (`<prefix>/github/token`, `<prefix>/openrouter/management-key`, …); no path outside it in any default; existing ones moved by `wgd secrets migrate-paths` (copy, check, rewrite the configuration; the old entries are removed by hand once everything works) |
| Documentation | `docs/` speaks of `<server>`, `<domain>`, `<team>`, `<prefix>`; what describes one installation goes to its deployment repository |
| The operator's machine | unchanged in this step (it still builds images and holds `.data/` for local stacks) |

## The layout

```mermaid
flowchart LR
  P["wagudesk (product)<br/>code, docs, wagudesk.toml defaults,<br/>wagudesk.example.toml"]
  D["deploy-&lt;name&gt; (private)<br/>wagudesk.toml (this installation),<br/>README (server, DNS, teams), qa settings"]
  G["gopass &lt;prefix&gt;/…<br/>(operator) / vault (server)"]
  W["wgd"]
  P --> W
  D -->|"--deployment / WGD_DEPLOYMENT"| W
  G -->|secrets by path| W
  W --> S["the server (wgd-cp)"]
```

## Configuration merge

- The product's `wagudesk.toml` holds the defaults that make sense for any
  installation (ports, image retention, the curated models and packs, the
  backup retention), and **no** deployment value: no `ssh`, `domain`,
  `superadmins`, `acme_email`, `host_caddy`, `caddy_bin`, `bucket`,
  `endpoint`, no gopass path outside `<prefix>/`.
- `wagudesk.example.toml` documents every key a deployment sets, with
  placeholders.
- `wgd` reads the product file, then the deployment's, table by table and
  key by key (arrays replaced, not merged). Without a deployment, commands
  that need one (anything remote) stop with a clear message; local stacks
  and tests work with the defaults.
- The server's own `wagudesk.toml` (written by `wgd server install
  config`) is rendered from the merged configuration, as today.

## Secret paths

| Was (example) | Becomes |
|---|---|
| `[github] token_gopass` = a personal path | default `<prefix>/github/token` |
| `[llm.openrouter] management_key_gopass` = a personal path | default `<prefix>/openrouter/management-key` |
| `[llm] api_key_gopass` (optional) | default `<prefix>/llm/api-key` |

`wgd secrets migrate-paths [--dry-run]`: for each secret whose configured
path is outside `<prefix>/`, copy it to its default path (multi-line
safe, stdin `/dev/null` rules of §7), read it back and compare, then write
the new path into the deployment's `wagudesk.toml` (or drop the key when
it equals the default). It never deletes the old entry; it prints the
`gopass rm` commands to run once satisfied.

## Lots

1. **Configuration**: the merge, `--deployment` / `WGD_DEPLOYMENT`, the
   generic `wagudesk.toml`, `wagudesk.example.toml`, the default secret
   paths under the prefix, `wgd secrets migrate-paths`; tests (merge
   rules, refusals without a deployment, migration with a fake gopass).
2. **Documentation**: `docs/` made generic; a `deploy-wagu` content
   prepared (the current installation's `wagudesk.toml` and README)
   to push to its private repository.
Not in this step (not chosen): the operator's machine as a thin client (no team
state in `.data/`), a portable QA kit reading the deployment.

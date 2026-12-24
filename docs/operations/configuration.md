# Configuration

Three files hold all configuration, and none holds a secret (secrets
are named by their gopass path, or stored write-only by wgd-cp):

- `wagudesk.toml`, at the root of the wagudesk repository (the
  **product**): the control plane's generic defaults — AI models and
  packs, ports, image retention, backup retention.
- the **deployment's** `wagudesk.toml`, in the installation's own
  private repository (e.g. `<org>/deploy-<name>`): what is this
  installation's — its server, domain, GitHub organisation, operators,
  sign-in, telemetry, backups. `wagudesk.example.toml` lists every key it
  sets, with placeholders.
- `customer.toml`, at the root of each team's workspace repository
  (`ws-<team>`): the team — members, modules, accounts.

A change to `wagudesk.toml` reaches a team at its next deploy (or
`wgd release`). A change to `customer.toml` is a commit: wgd-cp makes it
when an admin or the superadmin acts on a page; by hand, commit and run
`wgd deploy <team>`.

```mermaid
flowchart LR
  WT["wagudesk.toml (product: defaults)"] --> M["merged, key by key"]
  WD["wagudesk.toml (deployment repo)<br/>--deployment / WGD_DEPLOYMENT"] --> M
  M --> W["wgd (operator) / wgd-cp (server: one rendered copy, + [server])"]
  P["Team page, superadmin page"] -- "commit, author = who acted" --> CT
  H["By hand: edit + commit"] --> CT["customer.toml (ws-team repo)"]
  CT --> W
  S["Secrets: gopass / server vault"] --> W
  W -- "deploy renders" --> F["customer.env, secrets.env, members.json, users.json, persona"]
  F --> ST["The team's stack (containers re-read or recreated)"]
```

*No file holds a secret: wgd reads secrets from gopass or the vault
when it renders the stack's files.*

## The product and the deployment

`wgd` reads the product's `wagudesk.toml` (the repository root, `--root`
or found from the current directory), then the deployment's
`<dir>/wagudesk.toml`, given by `--deployment <dir>` or
`WGD_DEPLOYMENT=<dir>`:

- tables are merged key by key, at any depth; any other value replaces
  the product's, **arrays (and arrays of tables) included**: a deployment
  that sets `[[llm.openrouter.models]]` replaces the whole list;
- any product key may be overridden; the deployment's own keys are those
  of `wagudesk.example.toml` (`[github] org`, `[public] domain`,
  `[deploy] ssh`, `cp`, `host_caddy`, …, `[auth]`, `[otel]`, `[backup]`
  `enabled`, `endpoint`, `bucket`, `[docs]`);
- without a deployment, the product's defaults alone: local stacks and
  the tests work; a command that acts on the server (`deploy`, `release`,
  any `--remote`, `images ship`, `backup install`, `server install`, …)
  stops and names `--deployment` / `WGD_DEPLOYMENT`; anything on GitHub
  needs `[github] org`;
- the server (`[server] local`) reads its single `wagudesk.toml`, which
  `wgd server install config` (and `wgd release`) renders from the merged
  configuration; a deployment given there is ignored.

`wgd config show` (hidden) prints the merged configuration as wgd
resolves it — keys sorted, secret paths with their defaults — to check
a deployment.

Set it once in the shell: `export WGD_DEPLOYMENT=<path of the deploy-<name> clone>`
(e.g. in the shell's profile or a `.envrc`).

### Secret paths

wgd's own secrets default under `[gopass] prefix`; set a path only to
keep one elsewhere:

| Key | Default |
|---|---|
| `[github] token_gopass` | `<prefix>/github/token` |
| `[llm.openrouter] management_key_gopass` | `<prefix>/openrouter/management-key` |
| `[llm] api_key_gopass` | `<prefix>/llm/api-key` |
| `[llm.openrouter] stripe_key_gopass`, `stripe_webhook_gopass` | `<prefix>/stripe`, `<prefix>/stripe-webhook` |

`wgd secrets migrate-paths [--dry-run]` moves those kept outside
`<prefix>/` to their default: each is copied (multi-line safe), read back
and compared, then its key is dropped from the deployment's
`wagudesk.toml` (comments kept). A secret missing in gopass, or whose
default path already holds another value, is skipped. The old entries
stay: it prints the `gopass rm` commands to run once everything works.

## `wagudesk.toml`

| Section | Keys | What |
|---|---|---|
| `[github]` | `org`, `template_repo`, `repo_prefix`, `token_gopass`, `issues_repo` | The GitHub organisation holding the workspaces (`<repo_prefix><team>`), the workspace template, the token's gopass path (default `<prefix>/github/token`), where « Idée d'amélioration » issues go; `org`, `issues_repo`: the deployment's |
| `[github.app]` | `id`, `slug`, `client_id`, `key_gopass`, `client_secret_gopass` | wagudesk's GitHub App, with which a team connects its own GitHub (optional) |
| `[llm]` | `provider`, `base_url`, `model`, `api_key_gopass` | The AI provider (default `openai_compatible`; OpenRouter) and the default model, also the image-reading model; `api_key_gopass`: one shared key for every team, instead of `[llm.openrouter]` (default `<prefix>/llm/api-key`) |
| `[llm.openrouter]` | `management_key_gopass`, `monthly_usd`, `max_credit_usd`, `stripe_key_gopass`, `stripe_webhook_gopass` | The management key (creates each team's key; default `<prefix>/openrouter/management-key`), the default monthly credit, the cap on extra credit per request (default 50), Stripe's key and webhook secret paths (defaults `<prefix>/stripe`, `<prefix>/stripe-webhook`) |
| `[llm.openrouter.preset]` | `slug`, `model`, `providers`, `allow_fallbacks`, `reasoning` | The default OpenRouter preset |
| `[[llm.openrouter.packs]]` | `name`, `credit_usd`, `price_chf` | Credit packs sold to teams |
| `[[llm.openrouter.models]]` | `name`, `label`, `model`, `providers`, `allow_fallbacks`, `reasoning`, `note` | The curated models a team may choose; the first is the default |
| `[stack]` | `base_port` | Local stacks: team *n* listens on `base_port + n` |
| `[gopass]` | `prefix` | Where team secrets live in gopass (`<prefix>/<team>/…`) |
| `[public]` | `domain` | The public domain: `<team>.<domain>`, `chat-<team>.<domain>`, `auth.<domain>` |
| `[deploy]` | `cp`, `cp_root`, `ssh`, `dir`, `acme_email`, `host_caddy`, `caddy_bin`, `platform`, `keep_images` | The server (the deployment's; without `ssh`, no server command): SSH host, install directory (default `/opt/wagudesk`), wgd-cp on and its root (default `/opt/wagudesk/cp`), the host's Caddy file to import into (empty: wagudesk's own edge container) and its binary, image platform, old image tags kept (default 2) |
| `[auth]` | `mode`, `providers`, `password`, `superadmins`, `brand` | Sign-in: `sso` or `basic` (the default when empty); OpenID providers (default `infomaniak`, `google`; the first is the main button); login-and-password sign-in (default on); superadmin e-mails; the name on the sign-in pages (default `Wagu`) |
| `[otel]` | `enabled`, `collector_env`, `host_caddy_metrics` | Send logs and metrics to the server's OpenTelemetry collector (its environment file; the host Caddy's metrics endpoint) |
| `[backup]` | `enabled`, `endpoint`, `region`, `bucket`, `prefix`, `gopass`, `keep_daily`, `keep_weekly`, `keep_monthly`, `time`, `recipients` | Nightly encrypted backups to S3 (its credentials' gopass entry), their retention, the daily time, extra age recipients |
| `[docs]` | `enabled` | Serve the documentation site at `docs.<domain>` |
| `[server]` | `local`, `vault`, `identity`, `listen`, `allow_from` | Only in the server's copy, for wgd-cp: this machine is the server, its age-encrypted secrets vault and key, where its API listens and the only address it answers |

## `customer.toml`

```toml
[customer]
id = "atelier"                 # the team's id: addresses, stack, repository
name = "Atelier Exemple"
sso_domain = "atelier.example" # or a list; information only

[[users]]                      # one per member
email = "ana@atelier.example"
name = "Ana"
role = "admin"                 # admin | member (default: member)
login = "ana"                  # default: the part before @
github = "ana-gh"              # optional: her GitHub login, for the team's repositories

[modules]                      # see Modules; the site is always on
code = true
runner = false
mail = true

[agent]
memory = "cards"               # files (default) | cards
skills = "catalog"             # off (default) | catalog | import

[llm]
monthly_usd = 20               # overrides wagudesk.toml's default
fallback = "mistral"           # a model name of [[llm.openrouter.models]]

[sites]
max = 3

[[mail.accounts]]              # module mail; passwords: team secrets
id = "contact"
email = "contact@atelier.example"
name = "Atelier Exemple"
provider = "infomaniak"        # infomaniak | gmail, or imap = {…}, smtp = {…}
# send = false                 # read and drafts only
# send_to = ["@atelier.example"]
# owner = "ana"                # a personal mailbox: only she sees it

[compta]                       # module compta; API key: team secret
url = "https://compta.atelier.example"

[dns]                          # module dns; token: team secret
provider = "infomaniak"
zones = ["atelier.example"]
protected = ["mail.atelier.example", "*.internal.atelier.example"]

[browser]                      # module browser
sites = ["portail.example.ch", "*.example.ch"]

[mqtt]                         # module mqtt; password: team secret
url = "mqtts://broker.atelier.example:8883"
username = "wagudesk"
topics = ["capteurs/porte", "capteurs/+/temp"]

[[git.repos]]                  # extra code repositories (mcp-git)
name = "boutique"
# github = "boutique"          # repository name, default: name
# owner = "atelier-gh"         # on the team's own GitHub (the App), else wagudesk's org
default_branch = "main"
protected = ["release"]
writers = "admin"              # admin | all
create_branches = true

[github]                       # the team's own GitHub (written by wgd-cp)
installation = 12345678
account = "atelier-gh"
```

Notes:

- Every `[[users]]` entry signs in, whatever its e-mail domain.
- Removing a user and redeploying (or acting on the team page) signs
  them out at once.
- Team secrets (mailbox passwords, DNS token, Dolibarr key, Telegram
  token, MQTT password) are set with `wgd team-secret <team> set …` or
  the team page's « Secrets de l'équipe », never in this file.
- The workspace's other files (sites, memory, `assistant/`, encrypted
  secrets) are described in the
  [technical reference §9](../PROJECT.md#9-the-customer-workspace).

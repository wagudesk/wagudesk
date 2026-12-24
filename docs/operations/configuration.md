# Configuration

Two files hold all configuration, and neither holds a secret (secrets
are named by their gopass path, or stored write-only by wgd-cp):

- `wagudesk.toml`, at the root of the wagudesk repository: the control
  plane — GitHub, AI, server, sign-in, telemetry, backups.
- `customer.toml`, at the root of each team's workspace repository
  (`ws-<team>`): the team — members, modules, accounts.

A change to `wagudesk.toml` reaches a team at its next deploy (or
`wgd release`). A change to `customer.toml` is a commit: wgd-cp makes it
when an admin or the superadmin acts on a page; by hand, commit and run
`wgd deploy <team>`.

```mermaid
flowchart LR
  WT["wagudesk.toml (wagudesk repo)"] --> W["wgd (operator) / wgd-cp (server copy, + [server])"]
  P["Team page, superadmin page"] -- "commit, author = who acted" --> CT
  H["By hand: edit + commit"] --> CT["customer.toml (ws-team repo)"]
  CT --> W
  S["Secrets: gopass / server vault"] --> W
  W -- "deploy renders" --> F["customer.env, secrets.env, members.json, users.json, persona"]
  F --> ST["The team's stack (containers re-read or recreated)"]
```

*Neither file holds a secret: wgd reads secrets from gopass or the vault
when it renders the stack's files.*

## `wagudesk.toml`

| Section | Keys | What |
|---|---|---|
| `[github]` | `org`, `template_repo`, `repo_prefix`, `token_gopass`, `issues_repo` | The GitHub organisation holding the workspaces (`<repo_prefix><team>`), the workspace template, the token's gopass path, where « Idée d'amélioration » issues go |
| `[github.app]` | `id`, `slug`, `client_id`, `key_gopass`, `client_secret_gopass` | wagudesk's GitHub App, with which a team connects its own GitHub (optional) |
| `[llm]` | `provider`, `base_url`, `model`, `api_key_gopass` | The AI provider (default `openai_compatible`; OpenRouter) and the default model, also the image-reading model; `api_key_gopass`: one shared key for every team, instead of `[llm.openrouter]` |
| `[llm.openrouter]` | `management_key_gopass`, `monthly_usd`, `max_credit_usd`, `stripe_key_gopass`, `stripe_webhook_gopass` | The management key (creates each team's key), the default monthly credit, the cap on extra credit per request (default 50), Stripe's key and webhook secret paths (defaults `wagudesk/stripe`, `wagudesk/stripe-webhook`) |
| `[llm.openrouter.preset]` | `slug`, `model`, `providers`, `allow_fallbacks`, `reasoning` | The default OpenRouter preset |
| `[[llm.openrouter.packs]]` | `name`, `credit_usd`, `price_chf` | Credit packs sold to teams |
| `[[llm.openrouter.models]]` | `name`, `label`, `model`, `providers`, `allow_fallbacks`, `reasoning`, `note` | The curated models a team may choose; the first is the default |
| `[stack]` | `base_port` | Local stacks: team *n* listens on `base_port + n` |
| `[gopass]` | `prefix` | Where team secrets live in gopass (`<prefix>/<team>/…`) |
| `[public]` | `domain` | The public domain: `<team>.<domain>`, `chat-<team>.<domain>`, `auth.<domain>` |
| `[deploy]` | `cp`, `cp_root`, `ssh`, `dir`, `acme_email`, `host_caddy`, `caddy_bin`, `platform`, `keep_images` | The server: SSH host, install directory, wgd-cp on and its root (default `/opt/wagudesk/cp`), the host's Caddy file to import into (empty: wagudesk's own edge container) and its binary, image platform, old image tags kept (default 2) |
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

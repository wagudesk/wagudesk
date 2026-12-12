# {{WGD_CUSTOMER_NAME}} — wagudesk workspace

Everything the assistant manages for **{{WGD_CUSTOMER_NAME}}**. Every change
the assistant makes is a commit on a branch, previewed, then merged after a
yes: this history is the audit log.

| Path | What |
|---|---|
| `customer.toml` | customer, users and roles, enabled modules |
| `assistant/` | the assistant's settings and memory: `assistant.toml`, then either `context.md` (in its prompt) and `notes/<topic>.md` (detail, only their titles in its prompt), or, when `customer.toml` `[agent]` says `memory = "cards"`, `fiches/<id>.md` (one card each: a fact, a preference or a note) |
| `sites/<name>/` | websites (Hugo); see `sites/README.md` |
| `customer.toml` `[[mail.accounts]]` | mail accounts (no passwords) |
| `customer.toml` `[dns]` | DNS zones and provider (no token) |
| `dolibarr/` | accounting (Dolibarr) settings |
| `skills/` | skills specific to this customer (`<name>/SKILL.md`) |
| `secrets.sops.yaml` | passwords and tokens, encrypted (age); shape in `secrets.example.yaml` |

Managed by the wagudesk control plane; do not store secrets in clear here.

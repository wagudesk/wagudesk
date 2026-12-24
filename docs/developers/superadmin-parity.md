# Everything wgd does for a team, from the superadmin page

Design, decided 2026-12-24. Rule: **every way `wgd` configures a team, and
every operation that follows from it, is available on the superadmin page**
(wgd-auth `/admin` and the team page seen by a superadmin), through wgd-cp.
The operator's machine stays needed only for what concerns wagudesk itself
(releases, images, the server, wgd-auth, Stripe, telemetry, the template).

## Today

On the pages already (wgd-cp API, cp/src/serve.rs): create a team; its
name, modules, monthly credit and number of sites; members (add, remove,
role, GitHub account); the team's secrets (mail, DNS, Dolibarr, Telegram,
MQTT); its OpenRouter key (BYOK); its own GitHub (the App, repositories);
its sites (add, remove); offer credit; the team's history.

## What is missing (CLI only today)

| Area | `wgd` today | On the page |
|---|---|---|
| Settings | `team set --memory cards\|files`, `--llm-fallback` | memory format, fallback model |
| Assistant | `[agent] skills = off\|catalog\|import`, `[agent] develop` | the skills mode; « Développer wagudesk » (develop) |
| Sign-in | `sso_domain`; `set-password <login>` | the team's domains; set or generate a member's password (shown once to the superadmin) |
| Mail | `[[mail.accounts]]` (id, email, name, provider or imap/smtp, send, send_to, owner) | add, edit, remove a mailbox; its password stays a team secret |
| Accounting | `[compta] url` | the Dolibarr address |
| DNS | `[dns] provider, zones, protected` | zones and protected names |
| Browser | `[browser] sites` | the allowed sites |
| Devices | `[mqtt] url, username, topics` | broker, user, topics |
| Code repositories | `[[git.repos]]` (wagudesk's org, deploy keys) | add, edit (branch, protected, writers, create branches), remove |
| AI | `wgd llm <id>` (key, usage), `byok set-endpoint` | the key's state and usage (the BYOK providers page covers endpoints, see [the team's AI providers](llm-providers.md)) |
| Operations | `deploy`, `sync-users`, `connect-mcp`, `persona`, `site <id>` (rebuild the live sites), `pull` | buttons « Redéployer », « Resynchroniser les membres », « Régénérer la persona », « Reconstruire les sites », each a wgd-cp task followed on the page |
| State | `status` (local), the containers, the agent's health | the team's containers and their state, the agent's health, the last deploy |
| Backups | `backup run <id>`, `backup list <id>`, `backup restore <id>` | run now, list, restore (typed confirmation, the team stopped meanwhile) |
| Lifecycle | — (designed in [Control plane design §12.1](../CONTROL-PLANE.md)) | delete a team: typed id, backup first, stack stopped, edge and keys removed, repository archived, data kept 30 days |

## How

- Every change to `customer.toml` goes through wgd-cp as today: a commit
  authored by the superadmin, a line in the team's history, then what must
  follow (deploy, sync-users…) as one task the page follows.
- Every operation is a wgd-cp task running the same function the CLI
  runs (no second implementation).
- Secrets stay write-only; a generated password is shown once, to the
  superadmin who asked.
- Destructive operations (restore, delete) ask for the team's id typed
  again.
- The page groups it: « Réglages », « Membres », « Connexions » (mail,
  compta, DNS, browser, devices, repositories, GitHub), « IA », « Opérations »
  (deploy, resync, persona, sites, state), « Sauvegardes », « Zone
  dangereuse » (delete).

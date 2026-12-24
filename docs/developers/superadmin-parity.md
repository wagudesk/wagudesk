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
| AI | `wgd llm <id>` (key, usage), `byok set-endpoint` | **done** (below): the key's state and usage (the BYOK providers page covers endpoints, see [the team's AI providers](llm-providers.md)) |
| Operations | `deploy`, `sync-users`, `connect-mcp`, `persona`, `site <id>` (rebuild the live sites), `pull` | **done** (below): buttons « Redéployer », « Resynchroniser les membres », « Régénérer la persona », « Reconstruire les sites », each a wgd-cp task followed on the page |
| State | `status` (local), the containers, the agent's health | **done** (below): the team's containers and their state, the agent's health, the last deploy |
| Backups | `backup run <id>`, `backup list <id>`, `backup restore <id>` | **done** (below): run now, list, restore (typed confirmation, the team stopped meanwhile) |
| Lifecycle | — (designed in [Control plane design §12.1](../CONTROL-PLANE.md)) | **done** (below): delete a team: typed id, backup first, stack stopped, edge and keys removed, repository archived, data kept 30 days |

### Status

- **Settings, Assistant (skills), Sign-in, Mail, Accounting, DNS, Browser,
  Devices, Code repositories: done (2026-12-24).** wgd-cp
  `/v1/teams/<id>/config…` (cp/src/serve_config.rs, superadmins only),
  the CLI `wgd team-config <id> <section>` (cp/src/team_config.rs, the
  reference: docs/PROJECT.md), wgd-auth `/api/team/<id>/config…`
  (stack/auth/src/api_config.rs), the superadmin page's sections
  « Assistant », « Connexion », « Mail », « Compta », « DNS »,
  « Navigateur », « Appareils (MQTT) », « Dépôts de code »
  (ui/auth/src/lib/TeamConfig.svelte and its children). Left: the
  Assistant's `develop` toggle (added at integration); the other rows.
- Default choices, to confirm:
  - a mailbox removed takes its stored password with it (re-adding the
    same id must not find an old one);
  - a mailbox's id is fixed once added (its password is kept under it):
    remove and add again to rename;
  - a code repository removed keeps its deploy key (vault and GitHub)
    as a hand edit did; the repository itself is never touched;
  - the Dolibarr address must be https;
  - a broker needs its address and at least one topic (else all empty:
    the `[mqtt]` table removed);
  - a password set from the page: 16 to 200 characters, also when the
    server has no password sign-in (`[auth] password = false`: kept, the
    page says it is unused);
  - wgd-cp's reason for a refused value is shown to the superadmin as is
    (English, under a French line), as these pages are theirs only;
  - the sections are on the superadmin page (`/admin`) only, like
    « Réglages de l'équipe ».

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

## Lot: AI state, operations, state, backups, delete

**Done (2026-12-24)**, branch `feat/parity-ops`: the rows AI (the key's
state and usage), Operations, State, Backups and Lifecycle, superadmins
only. Left: see "Left" below.

- **One implementation** (`cp/src/team_ops.rs`), run by the CLI and by
  wgd-cp's tasks: `wgd team <id> op <deploy|sync-users|connect-mcp|persona|sites|pull> --remote`,
  `team <id> backup`, `team <id> restore <backup> --confirm <id>`,
  `team <id> delete --confirm <id> [--remote]`. Each writes a line in the
  team's history (`op.<name>`, `backup.run`, `backup.restore`,
  `team.delete`) and the audit.
- **wgd-cp** (`cp/src/serve_ops.rs`, a child of `serve.rs`):
  `GET /v1/teams/<id>/state`, `GET /v1/teams/<id>/backups`,
  `POST …/ops/<name>`, `…/backups/run`, `…/backups/restore` {backup,
  confirm}, `…/delete` {confirm}. Superadmins only (403 otherwise); the
  typed id checked before the task starts (422) and again by the command;
  one task per team (409 while another runs).
- **State** (read only): the team's containers (`docker ps` of
  `wagudesk-<id>`, local on the server), the agent's `/health`, the last
  deploy (the `deployed` marker's time), the images (`WGD_IMAGE_*` of its
  `customer.env`), the AI key as `wgd llm <id>` reports it (kind: managed,
  BYOK, own endpoint or shared; limit, left, used this month and in all,
  disabled) without making a key or changing its limit; never the key.
- **Operations**: deploy takes the images the team runs (wgd-cp never
  builds); « Reconstruire les sites » is `wgd site <id>` (mcp-git sync,
  mcp-site build-live).
- **Backups**: the list (newest first), a backup now (`backup.sh <id>` as
  the timer does), a restore (`backup restore <id> <backup> --apply`;
  restore.sh stops the team's containers meanwhile and keeps its current
  files aside). On the server, list and restore use the tools image
  `backup install` shipped (no build there).
- **Delete** (docs/CONTROL-PLANE.md §12.1), in this order: a backup (its
  failure stops everything: nothing deleted); the stack down (volumes
  kept); out of the edge (rendered on the server), wgd-auth's users and
  wgd-llm's config; the managed OpenRouter key disabled (not deleted),
  wgd-llm's service key and the deploy keys wgd registered (title
  `wagudesk mcp-git (<id>)`, on `ws-<id>` and the org's `[[git.repos]]`)
  removed from GitHub and the vault; `ws-<id>` archived on GitHub, never
  deleted; `customers/<id>/` moved to `customers/.deleted/<id>-<date>/`
  (wgd-cp's root and the stacks' directory), with `deleted.json` (by, at,
  purge after 30 days) and the team's history.
- **wgd-auth** (`stack/auth/src/api_ops.rs`): `GET /api/ops/<id>/state|backups`,
  `POST /api/team/<id>/ops/<run/NAME|backup|restore|delete>` (the team
  token; superadmins only). **Page**: `TeamOps.svelte` (« Opérations »:
  state, AI key, six buttons), `TeamBackups.svelte` (« Sauvegardes »),
  `TeamDanger.svelte` (« Zone dangereuse »), in the superadmin's team view;
  restore and delete need the id typed (delete also a last `confirm`).
- Tests: `tests/cp.mjs` (operations, state, backups, restore, delete,
  refusals, the page's proxy), `tests/admin-page.mjs` (the sections).

Default choices, to confirm:

- **Superadmins only**, delete included (CONTROL-PLANE.md §12 lets an
  admin close their own team with a double confirmation: not done).
- **"Backup first" = a backup now that must succeed** (§12.1 point 1,
  option a): no backup configured or S3 down, no deletion. The final
  archive for the operator key only (option b) is not done.
- **The restore from the page decrypts on the server**, with the team's
  age key from the server's vault (there since `secrets migrate`); the
  CLI way (decrypt on the operator's machine) is unchanged.
- **The team's own GitHub App installation** is left on their org, and a
  BYOK key stays in the vault until the purge; the managed OpenRouter key
  is disabled, deleted at the purge.
- **The purge after 30 days, `undelete`, renaming the archived repo**:
  not done (§12.1 points 2, 3, 7; the purge goes through the scheduled
  tasks, docs/BACKGROUND.md).

Left:

- **wgd-cp and sudo**: backups run as root (`sudo -n …backup.sh`,
  `restore.sh`), but wgd-cp's unit has `NoNewPrivileges=yes`
  (cp/src/server.rs): on the server, « Sauvegarder maintenant », the
  restore and the backup before a deletion fail until the operator gives
  wgd-cp a way (e.g. a polkit rule to start a `wagudesk-backup@<id>`
  unit). The CLI (`wgd team <id> backup --remote` over ssh) works.
- While a deletion runs, the team leaves the page's list at step 3 (out
  of wgd-auth): its end is in wgd-cp's journal and the kept history.

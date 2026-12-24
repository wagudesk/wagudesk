# Modules

A team's capabilities are switched on in `customer.toml` `[modules]`,
by the superadmin page (« Réglages de l'équipe ») or by
`wgd team <team> set --module <name>=on|off --remote`. Either way the team
is redeployed. A module that is off gives the assistant no tools, no
page in the chat and no mention in its instructions.

| Module | Default | What it gives | Needs | User guide |
|---|---|---|---|---|
| site | always on | Hugo websites, proposals, preview, publication | — | [Website](../user/website.md) |
| `code` | on | the code workspace: a VM in the browser | — | [Code workspace](../user/code-workspace.md) |
| `runner` | off | the server machine, for scheduled and background tasks | `code`; server CPU and memory | same |
| `runner_chat` | off | the server machine in conversations too | `runner` | same |
| `mail` | off | the team's mailboxes (IMAP/SMTP) | `[[mail.accounts]]`, passwords | [Mail](../user/business-modules.md#mail) |
| `compta` | off | Dolibarr accounting | `[compta] url`, API key | [Accounting](../user/business-modules.md#accounting-dolibarr) |
| `dns` | off | DNS zones (Infomaniak) | `[dns]`, token | [DNS](../user/business-modules.md#dns) |
| `procedures` | off | the invoice reminder procedure | `mail` and `compta` | [Procedures](../user/business-modules.md#procedures-chasing-an-unpaid-invoice) |
| `routines` | off | read-only routines run without the model | — | [Routines](../user/business-modules.md#routines) |
| `browser` | off | the interactive browser on listed sites | `[browser] sites` | [Web access](../user/web.md) |
| `telegram` | off | the team's Telegram bot: chat and notifications | the bot's token | [Notifications](../user/tasks-and-activity.md#notifications) |
| `voice` | off | dictation in the composer (on the AI credit) | — | [Chat](../user/chat.md#dictation) |
| `api` | off | personal API tokens, `wgd-chat` | — | [API access](../user/api-access.md) |
| `mqtt` | off | device messages as task triggers (read only) | `[mqtt]`, password | [Devices](../user/business-modules.md#devices-mqtt) |
| `trajectories` | off | « Évaluation »: export conversations for model evaluation | — | [Team administration](../user/team-admin.md) |
| `shot` | off | screenshots of the team's pages | wgd-shot running on the server | [Website](../user/website.md) |

Not modules but `customer.toml` settings with the same effect:

- `[agent] skills = "catalog" | "import"`: the « Skills » page
  ([Skills](../user/skills.md)).
- `[agent] memory = "cards"`: memory as cards ([Memory](../user/memory.md)).
- The team's own GitHub (`[github]`, set from the team page): pull
  requests ([Connectors and GitHub](../user/connectors-and-github.md)).
- Connectors are turned on per team by its admins, from wagudesk's
  catalogue; no module needed.

How each module is wired (environment, containers, tools) is in the
[technical reference](../PROJECT.md#4-the-customer-stack).

# Concepts

The few ideas everything else in wagudesk builds on. Each one links to
where it is explained in full.

## A team, its assistant, its stack

A **team** is one company or organisation: a few people, each with a
role, **admin** or **member**. Each team has its own assistant (named
Wagu by default) and its own **stack** on the server: its own containers,
database, private network and keys. Nothing is shared between two teams'
stacks, so one team's data or credentials can never reach another's.

People sign in once (Infomaniak, Google, or a login and password) at the
central sign-in, then reach their team's chat at
`chat-<team>.<domain>`. See [Getting started](user/getting-started.md).

## Conversations and runs

You talk to the assistant in **conversations**. Each time it works on
something (answers, calls tools, writes) that is a **run**. A run can go
on with the page closed: it is then a **task** you follow in
« Activité ». A run can start **sub-agents** for parts of the work, and a
**scheduled task** starts runs by itself at set times. See
[Chat](user/chat.md) and [Tasks and activity](user/tasks-and-activity.md).

## Tools, and the servers that hold the keys

The assistant acts through **tools**: publish a page, send a mail, add a
DNS record, run a command. Tools come from small servers (MCP servers)
inside the team's stack. Those servers, not the assistant, hold the
company's credentials (the mailbox password, the DNS token, the
accounting key) and check who is asking. The assistant only ever acts
with the rights of the person it is working for.

```mermaid
flowchart LR
  P["People<br/>(admins, members)"] -->|chat| A["The team's assistant"]
  A -->|"tool calls, with<br/>the person's rights"| S["Tool servers (MCP)<br/>hold the keys"]
  S --> X["Outside services<br/>mail, DNS, accounting"]
  S -->|"pages, memory:<br/>commits"| W[("Workspace<br/>(git)")]
  W -.->|"memory, read<br/>at each answer"| A
```

## Confirmations

Anything that publishes, sends, spends or changes something outside
waits for a person's yes: a **confirmation** card in the conversation
shows exactly what will happen. The team's admins choose some of the
rules; a few can never be removed. Sensitive actions are written to the
team's **journal**: who asked, who approved, what happened. See
[Confirmations](user/confirmations.md).

## Memory and skills

The assistant remembers what you teach it, in two places: the **team's
memory** (shared facts, house rules) and **your own** (your preferences).
Memory is kept as small **cards** (facts, preferences, notes) plus
**skills** (step-by-step methods) and **scheduled tasks** (teams on the
card format, `[agent] memory = "cards"`; others still use the older
files format). A member's
change to the team's memory is a **proposal** an admin accepts. Every
change is kept with its history and can be undone. See
[Memory](user/memory.md) and [Skills](user/skills.md).

## The workspace: everything is a git commit

Each team has a private git repository, its **workspace**: its websites
(Hugo), its memory, its settings (`customer.toml`) and its encrypted
secrets. Every change — a published page, a memory card, a setting
changed on the team page — is a commit, with its author. That gives the
history, the audit and the undo. See the
[technical reference](PROJECT.md#9-the-customer-workspace).

## Modules

Besides the website, which every team has, capabilities are switched on
per team as **modules**: code workspace, server machine, mail,
accounting, DNS, web browser, procedures, Telegram, dictation, routines,
API access, devices (MQTT), trajectories, page screenshots. A module that is off has no tools, no
page and no mention to the assistant. See
[Modules](operations/modules.md).

## AI credit and models

Each team has a monthly **AI credit** (shown as « Crédit IA » in the chat)
and can buy extra credit that is kept until used. An admin can pick the
team's **model** from a curated list, or the operator can plug the team's
own model. See [AI credit and models](user/credit-and-models.md).

## Operator, superadmin, control plane

The **operator** runs the server with `wgd`, the control plane command.
On the server, **wgd-cp** does the same work for the web pages: the
**superadmin** page (all teams) and each **team page** (its admins). See
[Operations](operations/README.md).

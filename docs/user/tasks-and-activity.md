# Tasks and activity

## Work that goes on without you

Every piece of work the assistant does is a **task**. A conversation's
run keeps going if you close the page: come back later, or follow it in
« Activité ». The assistant can also:

- **start a background task** for long work (« fais-le en fond »): it gets
  its own conversation and you are told when it ends;
- **split the work into sub-agents** that work in parallel and report
  back; a sub-agent's work is visible under its parent;
- run **scheduled tasks** at set times (below).

By default at most two background tasks of the team run at once; others
wait their turn (« En file »).

A task goes through these states (as « Tâches » names them):

```mermaid
stateDiagram-v2
  [*] --> queued: background, limit reached
  [*] --> running
  queued --> running: a place frees up
  running --> waiting: an action needs a yes
  waiting --> running: answered
  running --> done
  running --> failed: error, credit used up
  running --> cancelled: stopped
  running --> interrupted: server restart
  interrupted --> running: resumed once
  done --> [*]
  failed --> [*]
  cancelled --> [*]
  queued: « En file »
  running: « En cours »
  waiting: « À confirmer »
  done: « Finie »
  failed: « Échec »
  cancelled: « Annulée »
  interrupted: « Interrompue »
```

## « Activité »

The page, from the sidebar, has five tabs:

| Tab | Shows |
|---|---|
| « Aperçu » | what waits for you (confirmations), what runs, what is new |
| « Tâches » | all tasks, with filters (state, kind) |
| « Notifications » | the ends of tasks, invitations, follow-ups; push and Telegram settings |
| « Planifiées » | the scheduled tasks you own or that are shared with you, and the server machine's background commands |
| « Journal » | sensitive actions: who asked, who approved, what happened |

A badge on « Activité » counts what waits for you.

![« Activité », « Aperçu » tab: a confirmation waiting for you](../images/activity.png)

## Scheduled tasks

Ask the assistant: « Chaque lundi à 8 h, fais-moi le résumé des factures
échues ». It writes a task card in memory: yours (it runs as you), or the
team's (an admin's; a member's is a proposal) with an owner it runs as.

A task has:

- **when**: a repeating schedule (at most hourly) or a single date and
  time (« at »), in the team's time zone or a zone of its own, shown with
  its name;
- **what**: the instructions, written like a message;
- optional: a title, a model, a maximum number of steps, on or off.

In « Planifiées » each task shows its next and last runs. Its page lets
you « Lancer maintenant », pause or resume, edit the instructions, see
past runs (« Passages »), and [share](sharing.md) it. A scheduled run
works with its owner's rights and memory; its confirmations wait for the
owner. A minute missed while the server was down is not caught up.

```mermaid
flowchart LR
  W["Its schedule<br/>or « at » date"] --> R["A run as the owner<br/>(rights and memory)"]
  N["« Lancer maintenant »"] --> R
  R --> Q{"Needs<br/>a yes?"}
  Q -->|yes| O["Waits for<br/>the owner"]
  O --> E
  Q -->|no| E["Ends: notification,<br/>listed in « Passages »"]
```

With the devices module, a task can also start on a **device message**
(MQTT) instead of a time: see [business modules](business-modules.md#devices-mqtt).

## Notifications

You are told when a task you asked for ends, when someone shares a
conversation or a task with you, or hands you its follow-up.

- **On this page**: a toast at the top right and the « Notifications »
  tab.
- **Push**: in « Notifications », turn on notifications for this device
  (the browser asks for permission). Each device is set on its own.
- **Telegram** (module): « Telegram » in « Notifications » gives a
  one-time code and a link to the team's bot; send `/start <code>` to
  link your Telegram account. Then:
  - you receive notifications there (title, state, link — never the
    content);
  - you can write to the assistant from Telegram: it works in a
    « Telegram » conversation with your rights, and answers with a link
    (or the text, if you tick « Le texte des réponses (sinon un lien) »);
  - a confirmation is never answered from Telegram: the link opens it in
    wagudesk;
  - commands: `/taches`, `/nouveau`, `/delier` (unlink).

## Journal

« Activité » › « Journal » lists the sensitive actions: site
publications, mails sent, DNS changes, accounting writes, model and
credit changes, web requests other than reads, forms sent from the
browser, pull requests, exports. For each: the requester, the approver,
where it came from (conversation, scheduled task, sub-agent), the target,
and the outcome.

- An **admin** sees the whole team's journal.
- A **member** sees what she asked for or approved, what happened in her
  conversations and tasks, and in conversations shared with her while
  they are shared.

Filter by type, state, person and dates; « Exporter (CSV) » downloads
what the filters show, ready for a spreadsheet. Entries are kept 365 days.
Message bodies, codes and secrets are never written in the journal.

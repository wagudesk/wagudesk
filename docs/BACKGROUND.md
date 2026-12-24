# Background tasks, sub-agents, scheduled tasks (design)

Status: **design approved on 2026-12-10** (D1 to D6, §8); **lot 1 coded**
(durable runs, « Tâches » (Tasks), per-member events: `agent/src/tasks.rs`),
**lot 3 coded on 2026-12-11** without scripts (scheduler, `tasks/*.md`
definitions in memory, « Planifiées » (Scheduled) inside « Tâches »:
`agent/src/schedule.rs`, docs/PROJECT.md §4), **lot 2 coded on 2026-12-11**
(sub-agents: `agent/src/subtasks.rs`), **lot 4 coded on 2026-12-12** (server VM: `runner/`, without scripts). Memory itself: docs/MEMORY.md. This groups six TODO.md entries:
"let it run in the background", "background agents", "run an agent via
bun run (schedules, VM available)", "Workspace: full memory, past and
recurring tasks, scripts, scheduler", "Lot 3: memory" (the part that is
left), "interface to inspect the config". The **Decisions** are made
(§8).

## 1. What already exists

- **A run already runs on the server.** `api.rs` starts `run::run` with
  `tokio::spawn`: closing the tab stops nothing, the conversation is
  saved message by message (`wgd_agent.messages`) and is read back on
  return. "Let it run in the background" is therefore half done; what is
  missing:
  1. **Surviving a restart**: the live state (`run::Live`: running,
     cancellation, partial message) is only in memory. A redeploy in the
     middle of a run leaves a half-finished thread, without saying so.
  2. **Notifying**: nothing signals "finished" or "waiting for your
     confirmation" (a pending gate blocks the run until the person comes
     back).
  3. **The VM**: the `vm_*` tools go through the tab (`vm/hub.rs`,
     `NO_TAB`). With no tab open, no VM.
- **One run per thread**, started by a message from the person. No
  sub-task, nothing scheduled.
- **Memory** (`agent/src/memory.rs`): the team's (repo `workspace`:
  `assistant/`, `skills/`) and each member's (`user-<login>`:
  `context.md`, `skills/`, notes), in mcp-git.
- **unkernel also runs in Node/Bun** (`unkernel/node`: file disk
  `FileDisk`, WISP network, `attachPty`) with the same Alpine image as
  the browser. This is what makes a VM without a tab possible.

## 2. The model: everything is a task

A **task** = a thread with a kind and a status. The current chat becomes
the special case "interactive task".

| Field | Values |
|---|---|
| `kind` | `chat` (today), `background` (started then left alone), `sub` (started by the agent), `scheduled` (started by the scheduler) |
| `parent` | the thread that started it (`sub`), the scheduled definition (`scheduled`) |
| `status` | `queued`, `running`, `waiting` (a gate is waiting), `done`, `failed`, `cancelled`, `interrupted` |
| `summary` | the result in a few lines (end of run), what the parent or the list shows |
| `max_turns` | max model turns for this task (no price cap for now, D4) |

Storage: columns on `wgd_agent.threads` (+ a table `wgd_agent.runs`:
start, end, status, reason, cumulative usage). Postgres stays the source;
scheduled definitions live in git memory (§5).

## 3. Lot 1: durable, visible runs ("let it run in the background")

- **Durable runs**: each run has its row in `wgd_agent.runs`. When the
  agent starts, `running` runs become `interrupted`; the agent
  **restarts** them from the saved conversation (oi-kit reloads the
  session: `SessionLoader`), once, and says so in the thread. A tool call
  cut off mid-flight is not replayed blindly: it gets an "interrupted"
  error reply, and the model decides.
- **Notifying**: an event stream per member (`/api/v1/events`, SSE) in
  addition to the thread's: `task` (status, summary), `gate` (waiting for
  a confirmation). The interface shows a badge and a « Tâches » list.
  Outside the interface: D1 (§8).
- **Gates with nobody there**: the run goes `waiting`, the person is
  notified, the confirmation is given from the task list as well as from
  the thread. Nothing confirms itself (D2).
- **Limits**: at most 2 background runs at the same time per team
  (`queued` beyond that), a max number of turns per task; no price cap
  per task (D4). No team credit left = clean stop (`failed`, reason
  "credit exhausted").
- **« Tâches » interface**: running / waiting / finished, for each one
  the current step (tool running, number of calls, credit used), open
  the thread, cancel. Plugs into the side panel (done elsewhere, TODO
  "chat ergonomics").

## 4. Lot 2: sub-agents

- Agent tools: `task_start(title, instructions, tools?, max_turns?)`
  creates a `sub` task for the same member (their rights, their bearer:
  never more), started right away (or `queued`); `task_status(id)`;
  `task_wait(ids, timeout)` returns the summaries; `task_cancel(id)`.
- The sub-agent starts from a fresh thread: the persona, the memory, its
  instructions, not the parent's history (short context, controlled
  cost). Tools can be restricted (`tools`), never widened.
- Its gates go up to the person like the others (§3).
- Depth 1 (a sub-agent does not start one) and N children max per run:
  enough to parallelise, no cost explosion.
- The interface shows the children under the message that started them,
  with their progress and the link to their thread.

**Done (2026-12-11).** As coded (`agent/src/subtasks.rs`, tools in
`builtin.rs`):
- `task_start(title, instructions, tools?, max_turns?)` returns the id
  right away; `task_status(ids?)` (status, full answer of finished ones);
  `task_wait(ids?, timeout_s?)` (by default those started in this run and
  those still running; 180 s by default, 600 at most; a sub-agent waiting
  for a confirmation counts as stopped); `task_cancel(id)` (also a
  waiting sub-agent: its gates are closed);
- thread `kind = 'sub'`, columns `parent` and `tools` on
  `wgd_agent.threads`, title « ↳ … », in the member's « Tâches »; first
  message: its instructions and "you do not see the original
  conversation, end with a full report";
- tools: the member's, without memory writes (M9), without the code
  workspace, without `task_*`; `tools` (servers or `server__tool`)
  restricts further, an unknown name is refused; the `agent` server is
  always kept;
- limits: `AGENT_MAX_SUBS` per parent run (5), `AGENT_MAX_RUNS_SUB` at
  the same time for the team (5, separate pool: a scheduled parent
  waiting in "background" does not block its children), `AGENT_SUB_TURNS`
  turns by default (20);
- stopping the parent's run stops its sub-agents; when the last sub-agent
  of a run finishes after that run has ended, and the parent has not read
  its answer (`reported_at`), the parent resumes once with their answers
  (« Mes sous-agents ont fini : je reprends » (My sub-agents are done:
  resuming), run `subagents`, 3 in a row at most);
- interface: a « Sous-agent » (Sub-agent) card under the message (live
  status, link to its thread).
- not yet: a cost cap per sub-agent (D4: only credit stops it).

## 5. Lot 3: scheduled tasks and full memory

- **Definitions in git memory**, next to the skills:
  `tasks/<name>.md` in `workspace` (team tasks) or in `user-<login>`
  (one's own). TOML/YAML header: `schedule` (cron), `owner` (on whose
  behalf it runs: their rights), `enabled`, `max_turns`, `notify`; the
  body = the instructions. The agent reads and writes them with the
  memory tools (a team task goes through the gate, like the rest of team
  memory). History, review and rollback: git (D5).
- **Scheduler** in wgd-agent: a loop every minute (crate `cron`), re-reads
  the definitions (snapshots per commit, already in place for memory),
  creates a `scheduled` task, records the last run in the database (no
  double start on restart: unique key `(definition, due time)`).
- **Scripts**: `scripts/` in the same repos, run in the server VM (§6). A
  scheduled task can be just a script (no inference, no credit) or
  instructions for the agent.
- **Past tasks**: the database (`scheduled`/`background` threads and
  their summaries); memory keeps only the definitions and what the agent
  chooses to remember (notes). No automatic log in git.
- **Interface**: the list of scheduled tasks (next run, last result,
  enable/disable, run now), and a read-only « Configuration » view of
  `assistant.toml`, `context.md`, skills, tasks (team and personal);
  editing = go through the agent or through a proposal (like memory), not
  a second editor. The « Configuration » view is the « Mémoire » (Memory)
  page (MEMORY.md lot 4); tasks will come there with lot 3.

**Done (2026-12-11).** As coded (`agent/src/schedule.rs`):
- header between two `---` lines: `schedule` (five-field cron, names
  `mon`/`jan` accepted, `@daily`…), `owner` (required for the team,
  absent or equal to the member for one's own), `title`, `enabled`,
  `max_turns` (1 to 200). **A single minute** in the minute field: at
  most once an hour (each run costs credit). `notify` is not there: the
  « Tâches » badge notifies (D1, in-app first);
- checked on every memory write (clear refusal if the definition would
  not run, or if `owner` is not a member); an invalid definition that
  arrived another way (GitHub, code workspace) is shown as "not running"
  in the prompt and on the page;
- team time: `AGENT_TZ` (default Europe/Zurich); a minute skipped by the
  clock change is skipped; a minute missed during downtime is not caught
  up (the loop is at most 4 minutes late);
- « Lancer maintenant » (Run now): one run right away (`trigger`
  `manual`); « Couper / Réactiver » (Disable / Re-enable): a commit on
  the `enabled` line (one's own; the team's: an admin);
- not yet: scripts (`scripts/` is writable, nothing runs it: lot 4), D2
  (pre-approved actions), the admin who **opens** the thread of a team
  task running on behalf of a member (she sees the last run and its
  summary). *Done on 2026-12-12: she opens it read-only (thread, events,
  images; no writing, no replying, no stopping).*

**One-off tasks and time zone (BACKLOG.md 05, done on 2026-12-12).**
- `at: 2026-12-18 09:00` instead of `schedule`: only once, at that local
  date and time. It starts as soon as the time has come, with a
  **10-minute grace period** (`ONCE_GRACE_MINUTES`: a restart, the loop
  step); beyond that (server stopped), it is not caught up. Never twice:
  same unique key `(task, due time)`. It then stays listed (« Passée »
  (Past)) with its run in its page's history. Writing (or moving) a
  one-off task to a date already past is refused; a past one-off task
  that is only edited (instructions, disable) is still accepted.
- `tz: Europe/Zurich` (optional): the task's time zone, recurring or
  one-off; without it, the team's (`AGENT_TZ`). Existing tasks, without
  `tz`, keep their schedule. The loop walks UTC minutes and reads each one
  in the task's time zone: 09:00 in Zurich stays 09:00 after the clock
  change (the UTC time moves).
- Clock changes, **never interpreted silently**: a one-off time that does
  not exist (clocks go forward) or that happens twice (clocks go back) is
  **refused** on write, with a time that works ("for example 03:30"). A
  recurring task keeps the earlier rule, now **shown before saving**
  (preview and task page, over the next twelve months): the minute that
  does not exist is skipped, the one that repeats runs only once, the
  first time.
- « Modifier l'horaire » (Edit schedule): « Une seule fois » (Only once)
  (date and time) in addition to the rhythms, and the time zone (the
  team's by default); the preview
  (`/api/v1/schedules/preview?at=…&tz=…`) shows the local date and time,
  or why they do not work. The assistant knows `at:` and `tz:` (« Ta
  mémoire » instruction), writes the time as it is said, without
  converting it to UTC.

**Business event (BACKLOG.md 04, done on 2026-12-12).** A task whose
header has `event: facture-echue` (with `mailbox:` and, if needed,
`subject:`) goes through the same scheduler, the same
`(task, due time)` key, the same `scheduled` thread and the same "one run
at a time". The run does not call the model: wgd-agent
(`agent/src/dunning.rs`) itself calls mcp-compta
(`compta_overdue_invoices`) and mcp-mail (`mail_accounts`, `mail_draft`)
with the `owner`'s token. Its report is the thread's answer.
- one first-reminder draft per invoice: register
  `wgd_agent.reminders` `(invoice, reminder)`; the invoice is re-read
  just before the draft; nothing is ever sent;
- `failed` with the reason when the mailbox is missing or not accessible,
  or when accounting or mail do not answer; `done` otherwise; no
  notification when nothing is new (`Outcome::quiet`);
- after a restart, this thread is not resumed by the model: its drafts in
  progress become `uncertain` (to check, never redone on their own). The
  next run starts again from the register.

## 6. Lot 4: a VM without a tab ("bun run")

A **`vm-runner`** service per stack (Bun or Node + `unkernel/node`, same
Alpine image) that starts a VM on demand per member, for tasks without a
tab (and scheduled scripts).

- **Same tool interface**: `vm/hub.rs` becomes a host choice: the tab if
  it is connected (interactive), otherwise the runner (background). The
  `vm_*` tools do not change.
- **Disk**: one ext4 file per member in a volume (`FileDisk`), separate
  from the browser's OPFS disk. The two meet through git
  (`git.internal`, already there) and through `vm_put`/`vm_get` (in
  progress, TODO "VM") (D3).
- **Network**: the same WISP and the same egress policy
  (`vm/policy.rs`): the runner connects to the agent's WISP; it has no
  direct access to the stack's network.
- **Isolation**: this is running arbitrary code on the server. The runner
  runs without privileges, without capabilities, read-only except its
  volume, with cgroup limits (CPU, memory, pids), one VM per member at
  most, stopped after X minutes without activity. The VM adds a layer
  (Linux emulated in WebAssembly), not a proven security boundary: the
  real limit is the container.
- **Cost**: server CPU and RAM, the opposite of the "free" browser VM:
  reserved for tasks that need it, capped per team.

**Implementation (2026-12-12, branch `wip/vm-runner`).** Checked first:
unkernel 0.3 boots the browser image (`alpine-dev.erofs`) under Node 24
in 0.9 s, on a file disk per member (created from the embedded template,
4 GiB sparse, 2 MiB actually used at first); files persist from one boot
to the next once `sync` is done.
- **Who uses what**: a `scheduled` or `background` task uses the server
  VM, always (not the tab even if open: two disks at random would be
  incomprehensible); a conversation (`chat`) keeps its tab's VM, as
  today (D3: no server VM for interactive use); a sub-agent has no code
  workspace (M9).
- **`vm-runner` service** (`runner/runner.mjs`, Bun 1.3 alpine image +
  unkernel + `ops.js` shared with the browser frame): one WebSocket to
  the agent (`/vm/runner`, key `RUNNER_KEY` separate from
  `INTERNAL_KEY`: a compromised runner cannot forge mcp-git tokens),
  multiplexed by login; one VM per member started on the first call,
  stopped after `RUNNER_IDLE_S` without a call (600; not while a
  background command is running, `RUNNER_MAX_S` at most),
  `RUNNER_MAX_VMS` at the same time (2); `sync` every 2 s and on stop.
  The VM image: downloaded from the agent at startup
  (`/vm/alpine-dev.erofs`, the same as the browsers), kept in the volume.
- **Network**: the agent's WISP (`/vm/wisp/`, the same egress policy; the
  runner's key in a header), nothing else: the container reaches only the
  agent.
- **Container**: non-root user, read-only root, volume `/data` (disks and
  image), `cap_drop: ALL`, `no-new-privileges`, CPU, memory and pids
  limits. Turned on per team (`[modules] runner`, off by default: it
  costs the server CPU and RAM).
- **Next**: the `scripts/` of scheduled tasks (a `script:` in the header:
  run in the server VM without a model, the output in the thread).
- **Done (2026-12-12)**, tested: `tests/vm-runner.mjs` (18/18, a real VM
  under Bun: boot, files kept after a stop and a runner restart,
  background task, private address refused, `vm_get`, idle stop, key
  required on `/vm/runner` and the WISP), then the local stack (image,
  read-only root, network: only the agent reachable, neither mcp-git nor
  Postgres nor the Internet; a scheduled task with the real model ran
  `vm_exec`: Alpine aarch64 booted in 1.9 s). Turned on per team:
  `[modules] runner = true` (superadmin page « VM serveur » (Server VM)),
  off everywhere for now. Left: the `scripts/`.

## 6b. Browser VM or server VM, as you choose (decided on 2026-12-19)

Revisits D3 for the teams that want it: a conversation can use the server
VM instead of the browser's, and switch at will.

- **Superadmin option**: `[modules] runner_chat = true` (superadmin page
  « VM serveur dans les conversations » (Server VM in conversations),
  `wgd team <id> set --module runner_chat=on`). Requires `runner` (and
  `code`). Off by default: it is server CPU and RAM for interactive use.
  wgd-cp passes it to the agent (`AGENT_VM_SERVER_CHAT=on`).
- **Who chooses**: each member has a default machine for their
  conversations (« Navigateur » (Browser) unless chosen otherwise,
  `wgd_agent.member_prefs.vm_host`); each conversation can change it
  (`wgd_agent.threads.vm_host`, empty: the member's default), through the
  selector in the Terminal drawer, at any time. Scheduled and background
  tasks: always the server, as before. Without the option: always the
  browser, both settings are ignored.
- **Separate disks**, nothing is copied: each machine keeps its files,
  you move from one to the other through git (and `vm_put`/`vm_get`).
  After a switch, the conversation's first `vm_*` call starts with a note
  to the model ("this conversation has moved to the server machine:
  different files…").
- **Terminal**: the drawer shows the conversation's machine. Server: a
  separate frame page (`/vm/server.html`, the same xterm) connected to
  `/vm/server/console` (WebSocket, signed-in member, same origin); the
  agent relays to the runner over its WebSocket (`pty_open`, `pty_in`,
  `pty_resize`, `pty_close`; `pty_out` back, base64). One shell per
  member on their server machine, kept when the drawer is closed; the
  last 64 KiB of screen are replayed on reopening. « Fichiers » (Files)
  tab: the same operations, through `POST /api/v1/vm/server/op` (read,
  list, write, git status only). « Réglages » (Settings): the server size
  is fixed (shown); « Réinitialiser » (Reset) erases the server disk.
- **Idle stop**: an open console where someone types counts as activity;
  `RUNNER_MAX_S` applies only to machines without a console.
  `RUNNER_MAX_VMS` (2 by default) stays the cap: beyond it, the drawer and
  the tool say so clearly. Since #50 (2026-12-20): the drawer's console
  says it in French (when a machine frees up, `RUNNER_IDLE_S` after its
  last use, and « Navigateur » as a fallback),
  `POST /api/v1/vm/server/op` answers 429 `{error (French), code: "full"}`
  (no longer 502), and `GET /api/v1/vm/server` announces it before trying
  (`machine.full`, `machine.max_vms`). The tool keeps the English text for
  the model.
- **Done (2026-12-19, branch `feat/vm-switch`)**, tested:
  `tests/vm-runner.mjs` 55/55 (a real VM under Bun: conversation on the
  server, note to the model only once after a switch, member default,
  refusal for a scheduled task or an unknown conversation, « Fichiers »
  through `/vm/server/op`, console: typing, size, replayed screen, new
  shell, refusal from another origin; then the drawer in Chromium with
  `XTERM_DIR`), `cargo test` (agent 112, wgd 28), `tests/agent.mjs`
  858/858.
- **Background commands on the server (2026-12-19, docs/BACKLOG.md 17)**:
  a `vm_exec_background` on the server machine keeps going with the page
  closed, its time limit shortened to the machine's maximum age; its end
  is notified; its status, output and retention (14 days) are in
  « Machine serveur » (Server machine) (`agent/src/vm/jobs.rs`).

## 7. Order and dependencies

1. **Lot 1** (durable runs, status, notifying, Tasks UI): useful right
   away, prerequisite for everything else.
2. **Lot 2** (sub-agents).
3. **Lot 3** (scheduler, definitions in memory, config UI): can start
   without the server VM (agent tasks without `vm_*`).
4. **Lot 4** (VM runner): the most expensive and the most sensitive.

Dependencies on work in progress: "send now" and the side panel (chat
ergonomics), `vm_exec_background`, `vm_put`, `vm_get` (VM),
OpenTelemetry (the agent's lot 3, TODO.md: one trace per task).

## 8. Decisions (made on 2026-12-10)

| | Question | Choice |
|---|---|---|
| D1 | notifying outside the interface | in-app first; then Web Push (PWA, already a manifest); mail via mcp-mail as an option per task |
| D2 | a gate in a task with nobody there | always wait and notify; later, a list of pre-approved actions per scheduled task (written by an admin) |
| D3 | VM for background tasks | separate server VM, separate disk, exchange through git and vm_put/get; no server VM for interactive use (cost); **revisited on 2026-12-19 (§6b)**: chosen per conversation if the superadmin gives `runner_chat` to the team |
| D4 | limits | 2 background runs at the same time per team, 5 sub-agents per run, max turns per task, adjustable per team; **no price cap per task for now** (only the team's credit stops it) |
| D5 | where scheduled tasks live | in git memory (`tasks/*.md`), not in the database: history, review, the agent can write them |
| D6 | who creates a team task | admins (gate, like team memory); a member proposes, an admin accepts |

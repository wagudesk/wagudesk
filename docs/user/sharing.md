# Sharing

## Share a conversation

From the top bar's « Partager la conversation » icon, or the side
panel's « Partage », invite a member of your team:

- **read** (« Lire »): she follows the conversation live, opens its
  files, but cannot write (« Lecture seule : conversation partagée par
  … »);
- **take part** (« Participer »): she can also write and attach files.

A warning reminds you that she will see the whole conversation, past
included. Conversations shared with you appear under « Partagées avec
vous » in the sidebar. Once a conversation is shared, each message shows
who wrote it.

**Whose run is it?** When a participant writes, the assistant works for
**her**: with her rights, her memory and the team's, never the owner's.
Its confirmations wait for her, and only she can answer them. The owner
can stop any run.

```mermaid
flowchart LR
  O["Owner writes"] --> RO["Run with the owner's<br/>rights and memory"]
  Pa["Participant writes"] --> RP["Run with her rights,<br/>her memory and the team's"]
  Re["Reader"] -.->|"follows live,<br/>cannot write"| C["The conversation"]
  RO --> C
  RP --> C
  RO -.->|"confirmations"| O
  RP -.->|"confirmations"| Pa
```

**Follow-up** (« Suivi »): give the follow-up to yourself or to an
invitee; that person is told when a run someone else asked for ends.

**Taking it back**: remove an invitation at any time; an invitee can
leave (« Quitter la conversation »). From then on she loses access
at once: her open page closes the conversation, her run there stops,
and a confirmation waiting for her is refused. Her messages stay,
signed with her name.

Only the owner can delete, share or hand over the follow-up.

## Share a task

A scheduled task's page has its own « Partage » box. Sharing a task
shares its instructions and every run of it, past and future. The task
still runs as its owner. For a team task, an admin can share on the
owner's behalf; the owner sees and can take back that invitation.

Deleting a task removes its shares. A new task with the same name starts
shared with no one.

## What sharing never does

- It never gives access to someone outside your team.
- It never lets the invitee act with your rights.
- A sub-agent's work is visible to whoever can open its parent
  conversation, read only.

# Code workspace

A Linux machine (Alpine, with bash, git, ripgrep, Hugo, nano…) the
assistant uses to run commands, clone repositories, build and test code.
You see it and type in it from the « Terminal » drawer.

## Two kinds of machine

| | Browser machine (« Navigateur ») | Server machine (« Serveur ») |
|---|---|---|
| Runs | in your browser tab (WebAssembly) | on wagudesk's server |
| Its disk | kept in this browser, per account | kept on the server |
| Page closed | stops | keeps running background commands |
| Used by | your conversations | scheduled and background tasks; your conversations if your team has the option |

The server machine is a module; using it in conversations is an extra
option your superadmin turns on. The two disks are separate: nothing is
copied between them. Move work between them with git, or by attaching
and downloading files.

```mermaid
flowchart LR
  Conv["Your conversations"] --> B["Browser machine<br/>disk in this browser"]
  Conv -.->|"if the option is on"| S["Server machine<br/>disk on the server"]
  T["Scheduled and<br/>background tasks"] --> S
  B <-->|"push / pull"| G[("Git repository")]
  S <-->|"push / pull"| G
```

## The « Terminal » drawer

- Opens under the conversation, which stays visible above. Drag its top
  edge to resize (double-click: 45 %). It stays open as you switch
  conversations.
- « **Terminal** »: a shell on the machine. On the server machine your
  shell is kept when you close the drawer, and its recent screen comes
  back when you reopen it.
- « **Fichiers** »: browse, open, edit and save files (« Enregistrer »).
- The « Navigateur » / « Serveur » switch (when the option is on): which
  machine this conversation uses.
- « **Réglages** »: the browser machine's size (processors, memory,
  disk; applied at its next start) and, when the option is on, your
  default machine for your conversations.
- « **Réinitialiser** »: erase the machine's disk and start fresh (asks
  first).

![The « Terminal » drawer under the composer: tabs, the machine switch, its state, « Réglages » and « Réinitialiser »](../images/terminal.png)

## What the assistant does with it

Ask « clone ce dépôt et lance les tests », « installe jq », « génère un
CSV de… ». It starts the machine when needed, installs packages, clones
public repositories and the team's own repositories (with git access
as you) into `~/work`, runs commands, reads and writes files,
and runs long commands in the background. A file it produces can be put
in the conversation for you to download; a file you attach can be put on
the machine.

After a switch between machines, the assistant is told that the files
are different.

## Good to know

- **Browser machine**
  - Its files survive a reload and later sessions until « Réinitialiser »;
    running programs do not survive a reload.
  - A private window, or a second tab while the first holds the machine,
    gets a **temporary machine** (« Machine temporaire (…) · rien n'est
    gardé »).
  - With two tabs open, the assistant works in the tab where the machine
    runs; if that tab is asleep, it says so rather than waiting.
- **Server machine**
  - The server runs a limited number of machines at once (2 by
    default). When they are all busy, the drawer says so in plain French
    and offers the browser machine.
  - Background commands keep running with the page closed; you are told
    when they end, and their output is kept 14 days (« Activité » ›
    « Planifiées » › « Machine serveur »).
- **Network**: the machine reaches public internet addresses only, never
  wagudesk's internal services (apart from the team's own git server, for
  its repositories). Sending mail (port 25) is blocked.

# Developing wagudesk from wagudesk

Design, decided 2026-12-24. Goal: the wagulu team's assistant works on
wagudesk itself, as a developer would: it reads and changes the code,
gets the tests run, opens a pull request, merges it after a person's
yes, and puts the result in production after a person's yes.

## Decisions

| Question | Decision |
|---|---|
| Who may do it | the wagulu team only (`customer.toml` `[agent] develop = true`, set by the operator), and for the merge and the release, a member who is also a wagudesk **superadmin** |
| Where code is edited | the code workspace (server machine), on a branch of the `wagudesk` repository held by the team's git server (mcp-git) |
| Where heavy builds and tests run | a **GitHub Actions self-hosted runner** on the production server (quizz-vps), as a systemd service **capped** so production keeps priority (2 CPUs, 2 GiB of memory, low CPU and I/O weight, one job at a time) |
| Who merges | **the assistant, after the person's yes**, only with every check green |
| Who releases | **the assistant, after the superadmin's yes**: a release of a commit of `main` whose checks are green |
| Image registry | GHCR (private) chosen; with the runner on the server itself the images are built in the server's own Docker, so pushing them is optional (see Lot 3) |

The rule « the server never builds » changes for the CI runner only:
builds run there under the caps above. A release from the operator's
machine (`wgd release`) works as before.

## The flow

```mermaid
sequenceDiagram
  participant P as Superadmin (wagulu)
  participant A as Assistant (wagulu)
  participant G as mcp-git + GitHub
  participant R as CI runner (quizz-vps)
  participant C as wgd-cp
  P->>A: « Corrige #61 »
  A->>G: branch, commits (code workspace, git push)
  G->>R: push → workflow « ci »
  R-->>G: checks
  A->>G: draft pull request (asks)
  A->>P: checks green: « Merger ? »
  P->>A: yes
  A->>G: merge into main
  A->>P: « Mettre en production <commit> ? » (preview: teams, changes)
  P->>A: yes
  A->>G: workflow « release » (commit)
  R->>C: release on the server
  R-->>A: result (teams, checks)
```

## Lots

### Lot 1: the repository in wagulu's git server

- The wagudesk GitHub App installed on the `wagudesk` organisation from
  wagulu's team page (« GitHub de l'équipe »), the repository
  `wagudesk` added (`[[git.repos]]` with `owner = "wagudesk"`,
  `writers = "admin"`, `main` protected: nothing pushes to it from
  mcp-git).
- The App's permissions gain what the next lots need (below); the
  organisation accepts them once.

### Lot 2: CI on a self-hosted runner

- `scripts/ci.sh <suite…>`: the one place that knows how to run each
  test suite (cargo, ui, cp, git-mcp, vm-runner, auth-logout,
  auth-password, admin-page, team-page, site-tools, shot, agent), from a
  clean checkout, inside `nix develop`. Suites needing Docker-in-Docker
  (mail, backup) are left out of CI.
- `.github/workflows/ci.yml`: on every push and pull request, on
  `runs-on: [self-hosted, wagudesk]`, one job per group of suites; the
  `target/` and `node_modules` caches stay on the runner.
- `wgd ci install` (operator, once): the runner (official
  `actions/runner` release, version and SHA-256 pinned) under its own
  Unix user, registered for the repository with a registration token
  from the API, as a systemd unit with `CPUQuota=200%`,
  `MemoryMax=2G`, `MemorySwapMax=2G`, `CPUWeight=20`, `IOWeight=20`,
  `Nice=10`; `wgd ci status`, `wgd ci remove`.

**Done (2026-12-24)**: `scripts/ci.sh` (docs/PROJECT.md §13),
`.github/workflows/ci.yml` (jobs cargo, then control-plane, sites,
vm-runner, agent; one concurrency group per ref, cancel in progress; fork
pull requests skipped), `wgd ci install|status|remove` (cp/src/ci.rs,
docs/PROJECT.md §8; runner 2.339.1), tested in tests/cp.mjs with a fake
GitHub Actions API and stand-ins for ssh, sudo, systemctl and the user
commands. Left, for the operator: give the `[github] token_gopass` token
**Administration: write** on the `wagudesk` repository, then `wgd ci
install` once, `wgd ci status` (unit active, runner online). The server's
nix must allow flakes for every user (`experimental-features = nix-command
flakes` in /etc/nix/nix.conf): scripts/ci.sh uses `nix develop`. If config.sh
complains of missing libraries (libicu…), `sudo
/opt/gh-runner/bin/installdependencies.sh` on the server, by hand.

Default choices, to confirm:

- The runner **updates itself** (GitHub's default): the pinned version and
  SHA-256 are for the first install; with `--disableupdate` GitHub stops
  sending jobs to a runner a few releases behind, and CI would stop until
  the constant is bumped.
- Labels: `--labels wagudesk` only; GitHub adds `self-hosted`, `Linux`,
  `X64` itself (passing `self-hosted` again is not needed).
- The runner's name is `wagudesk-server`; a second install keeps the
  existing registration (`wgd ci remove` first to register again).
- `installdependencies.sh` (apt) is not run automatically: no packages
  installed on the production server without the operator.
- `docker build` steps run in dockerd, outside the unit's cgroup: the caps
  do not cover them. Only vm-runner's image (`build/Dockerfile --target
  vm-disk`, cached by Docker) is built that way today.
- On a pull request from a fork the jobs do not run (`if:` on the first
  job), even though the repository is private.

### Lot 3: merge from the chat

Done (2026-12-24): `[agent] develop` (cp `AgentSettings`,
`AGENT_DEVELOP`, `me.develop`), the agent's token with Contents and
Actions write for such a team (`gh_app.rs` `DEVELOP_PERMISSIONS`), the
tool `github_pr_merge(repo, number, sha)` (`agent/src/merge.rs`) and its
gate preview (`MergePreview.svelte`); reference in docs/PROJECT.md
« Merging a pull request from the chat ». Left: the operator adds
Contents: write and Actions: write to the App and the wagudesk
organisation accepts them (Lot 1), then sets `develop = true` in
wagulu's `customer.toml`.

Default choices, to confirm:
- Who may merge: an **admin of the team** (as asked for this lot), not
  only a wagudesk superadmin as the Decisions table says; to tighten to
  superadmins, `merge.rs` `tool_merge` would check `app.superadmins`.
- `sha` is a third argument of the tool (the full head commit from
  `github_pr_status`), so that the person approves that exact commit.
- Only merges into the repository's default branch, from a branch of
  the same repository (no fork), not protected.
- A draft GitHub will not mark ready is refused (nothing merged).
- A team that develops without Contents or Actions write granted gets
  no agent token at all (pull requests off), as for the other missing
  permissions.
- The merged branch is deleted on GitHub only; mcp-git keeps its copy.

- Tool `github_pr_merge(repo, number)` (built-in server `agent`,
  `ALWAYS_ASK`, journaled « Merge d'une pull request »): refused unless
  the pull request is open, not a draft (or made ready first), its head
  is the commit shown in the confirmation, and every check is green;
  squash merge through the GitHub API, the branch deleted after.
- The confirmation shows the server's preview (repository, title,
  `head → base`, files, commits, checks), never the model's words.
- The agent's installation token gains `contents: write` for teams with
  `[agent] develop = true` (it still never pushes: only the merge call
  uses it).

### Lot 4: release from the chat

- Tool `wagudesk_release(commit)` (built-in server `agent`, only with
  `[agent] develop = true` and for a superadmin member, `ALWAYS_ASK`,
  journaled « Mise en production »): refused unless the commit is on
  `main` with every check green. The confirmation shows the commit, the
  changes since the commit in production, and the teams.
- It starts the workflow `release.yml` (`workflow_dispatch`, input
  `commit`) on the runner; the agent's token gains `actions: write`.
- `release.yml` runs `wgd release` **on the server itself** (server
  mode): images built in the server's Docker under the runner's caps,
  wgd-cp updated by a small root-owned helper (`sudo` for that one
  command), then wgd-auth, the docs, each team, checked, stopping at the
  first failure, as from the operator's machine.
- The assistant follows the run (`github_pr_status`-like card: steps and
  result) and reports.

## Safety

- Nothing reaches `main` or production without a person's explicit yes
  on a card showing exactly what will happen, and green checks.
- The release is a superadmin's act; the team flag alone is not enough.
- The runner runs only workflows of the wagudesk repository's branches
  pushed by its members (no pull requests from forks: the repository is
  private).
- The runner's caps keep production responsive; a build that exceeds
  memory is killed, not production.

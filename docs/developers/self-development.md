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
- Who may merge: an admin of the team who is also a wagudesk superadmin
  (`merge.rs` `tool_merge`), as the Decisions table says.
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

**Done (2026-12-24)**: tools `wagudesk_release` / `wagudesk_release_status`
(agent `release_tool.rs`, the gate's preview `ReleasePreview.svelte`, the
card `ReleaseRun.svelte`), `.github/workflows/release.yml`, `wgd release
--server` and its helper (`cp/src/release.rs`, `wgd server install
release`); tests in `tests/agent.mjs` (L4) and `tests/cp.mjs`. Reference:
docs/PROJECT.md (« wagudesk released from the chat », and the wgd command
`release --server`). Left: the operator's steps below, and the first real
release on the server.

How the release on the server is protected: the runner runs the CI of
every branch, including the branches the assistant pushes, so its user
must not be able to release by itself. It may run one command as wgd-cp's
user, the root-owned helper `/usr/local/lib/wagudesk/wgd-release <commit>
<run id>`, which runs the wgd **already installed** for wgd-cp (never a
binary the runner built). That wgd asks GitHub, with the server's own
token, whether the run is the workflow `release.yml` in progress on
`main` for that commit, fetches `main` itself and refuses a commit that
is not on it. A job of another workflow calling the helper is refused.

Default choices, to confirm:

- The release workflow does not build wgd: the release runs the wgd
  installed on the server (above). A new release logic is used from the
  release after the one that installs it. The very first time, the
  operator runs `wgd release` from their machine (it installs a wgd that
  knows `--server`), then `wgd server install release`.
- The commit in production is the newest **successful** run of
  `release.yml` (its run name `release <sha>`). A release from the
  operator's machine is not seen there: the preview then says
  « inconnu ».
- The preview names the steps (wgd-cp, wgd-auth, the docs, each team
  deployed on the server) but not the teams by name: the agent cannot see
  the server's list. The job's summary on GitHub lists them.
- The docs step runs only if the server has `npm`, else it says so (the
  operator runs `wgd docs`).
- The release tools are listed only for a superadmin (not shown to other
  members), and `wagudesk_release` is never a sub-agent's.
- The workflow's own check runs (job `release`) are left out of a
  commit's checks, so a failed release does not block the next one.
- Builds of a server release happen in the server's Docker daemon, which
  the runner's systemd caps do not cover (only the processes of the job
  are capped). To watch on the first releases.

What the operator does once (none of it is done by the code):

1. `[release] runner_user = "<the runner's Unix user>"` (default
   `gh-runner`, the user `wgd ci install` makes) and, if needed, `repo = "owner/name"` (default
   `<[github] org>/wagudesk`) in the operator's `wagudesk.toml`; `wgd
   server install config` (the server's copy), then `wgd release` (a wgd
   with `--server` on the server), then `wgd server install release`
   (the helper, and `/etc/sudoers.d/wgd-release`, checked by `visudo`).
2. The server's GitHub token (`[github] token_gopass`, in the server's
   vault) gets **Actions: read** and **Contents: read** on the wagudesk
   repository (it checks the run and fetches `main`).
3. On GitHub, the repository variable `WGD_CP_USER` = wgd-cp's Unix user
   (the SSH user), used by `release.yml` for `sudo -u`.
4. The wagudesk GitHub App's permission **Actions: read and write** for
   the agent's token (Lot 3 adds it in `cp/src/gh_app.rs` for teams with
   `[agent] develop`), accepted by the organisation.

## Safety

- Nothing reaches `main` or production without a person's explicit yes
  on a card showing exactly what will happen, and green checks.
- The release is a superadmin's act; the team flag alone is not enough.
- The runner runs only workflows of the wagudesk repository's branches
  pushed by its members (no pull requests from forks: the repository is
  private).
- The runner's caps keep production responsive; a build that exceeds
  memory is killed, not production.

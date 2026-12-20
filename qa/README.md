# QA kit

Everything an AI tester (or a person) needs to check wagudesk for real,
on the deployed `qa` team. The agent definition is `.claude/agents/qa.md`.

```
qa/
  ENV.md            URLs, accounts, modules, budget, tools  <- read first
  charters/NN-*.md  what to test per area (checklists, with doc/issue refs)
  lib/browser.mjs   puppeteer: sign in, chat via the page's API, screenshots, log
  scripts/          the tester's scripts (smoke.mjs: the kit itself works)
  templates/        issue.md, report.md
  runs/<QA_RUN>/    per run: log.md, shots/, report.md (git-ignored)
```

## Run

```sh
# the kit works (both accounts sign in, the model answers):
QA_RUN=smoke QA_LOGIN=qa-tN env -u LD_LIBRARY_PATH nix shell nixpkgs#nodejs -c node qa/scripts/smoke.mjs
```

Then, in Claude Code: « lance l'agent qa sur les chartes 01 à 05 » (or all).
Several testers can run in parallel on different charters: give each its
own `QA_RUN` (e.g. `2026-12-20-c05`) and charters that do not touch the
same things (05 and 06 both use the server machine: not together).

## Rules for the tester

1. Only the `qa` team. Never wagulu, lagouttedor or any other team; on the
   server, read-only commands only.
2. Confirm before reporting: reproduce twice (or explain why once is
   enough), check it is not already an open `qa` issue
   (`gh issue list --label qa --state open`).
3. One GitHub issue per bug, from `templates/issue.md`, label `qa` plus
   one of `P0`/`P1`/`P2` (P0: data loss, security, a feature unusable;
   P1: wrong behaviour with a workaround; P2: minor, cosmetic). In French,
   like the other issues.
4. No secrets anywhere (issues, logs, screenshots, reports). The repo's
   issues may be read by others.
5. Clean up what you created, unless it is evidence for an issue (then say
   where it is in the issue).
6. Stay within the budget in ENV.md. Never fix code: report.
7. End every run with `runs/<QA_RUN>/report.md` from `templates/report.md`.

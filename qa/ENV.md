# QA environment

The tester works **only** on the `qa` team. It never signs in to, calls or
changes another team (wagulu, lagouttedor, any future one).

| What | Where |
|---|---|
| Chat | https://chat-qa.desk.wagu.lu |
| Main site | https://qa.desk.wagu.lu |
| Sign-in, team page | https://auth.desk.wagu.lu (team page: « Équipe » once signed in) |
| Team repo (workspace) | GitHub `wagudesk/ws-qa` |
| Server | quizz-vps (ssh), stack `wagudesk-qa-*`; read-only checks only (`docker ps`, `docker logs`) |

## Accounts (password sign-in, form « Identifiant et mot de passe »)

| Login | Email | Role | Password |
|---|---|---|---|
| `qa-admin` | qa-admin@qa.wagu.lu | admin | `gopass show -o wagudesk/qa/login/qa-admin` |
| `qa-member` | qa-member@qa.wagu.lu | member | `gopass show -o wagudesk/qa/login/qa-member` |

| `qa-t1` … `qa-t8` | qa-tN@qa.wagu.lu | admin | `gopass show -o wagudesk/qa/login/qa-tN` |

In a parallel run each tester signs in as **its own** `qa-tN` (its number in
the run) and uses `qa-member` only for member-side checks. `qa-admin` is
for single runs.

`qa/lib/browser.mjs` reads them itself; never print them, never put them in
an issue, a log or a screenshot.

## Modules (customer.toml of `qa`)

On: site, code, runner, runner_chat, browser, telegram, voice, routines,
api, mqtt, trajectories, shot. Skills: `[agent] skills = "import"` (catalogue and
SKILL.md import). Browser sites (`[browser] sites`, since 2026-12-20):
`example.com`, `httpbin.org` (a real form: https://httpbin.org/forms/post;
a page of your own text: https://httpbin.org/base64/<base64> — served as
text/plain, so fine for instructions to the model, but it shows no form), `fr.wikipedia.org` (accented
text). The team own site is refused by the browser and http_fetch: it
resolves to the server address (by design). Memory: cards. Monthly AI allowance: $10
(OpenRouter key « wagudesk qa »).

Off, so not testable yet (needs a test account from the operator):
mail (a test mailbox), compta (a test Dolibarr), dns (a test zone),
procedures (needs mail and compta). Telegram needs a bot token
(`wgd team-secret qa set telegram`), MQTT a broker (`[mqtt]` in
customer.toml + `wgd team-secret qa set mqtt`). GitHub PRs need the App
installed on an org and a repo added (`wgd github qa connect`). Until then
those charters are **blocked**: say so in the report, do not open issues
for them.

## Budget

$10 a month for the model, shared by every run. A full pass should stay
under ~$3: short prompts, delete test conversations you no longer need,
never loop on the model. Check the spend on the team page (« Crédit IA »)
at the start and end of a run and write both in the report.

## Tools on this machine

- Node: `env -u LD_LIBRARY_PATH nix shell nixpkgs#nodejs -c node <script>`
  (the `env -u` is needed: nix's glibc breaks Chromium otherwise).
- Chromium and puppeteer: paths are the defaults in `qa/lib/browser.mjs`
  (override with `CHROMIUM`, `PUPPETEER`).
- gh: `nix shell nixpkgs#gh -c gh …` (repo `wagudesk/wagudesk`).
- API client: `scripts/wgd-chat` with a token made on the « Accès API » page
  (`WGD_URL=https://chat-qa.desk.wagu.lu WGD_TOKEN=…`).
- Reset: none automatic. Clean what you made (threads, tasks, tokens,
  cards, site pages) at the end of each charter unless it is evidence.

## Parallel runs (lessons of 2026-12-19)

- Testers sharing `qa-admin` disturb each other: the browser VM bridge goes
  to the last signed-in tab (charter 05 blocked), other testers task
  toasts land on your page. Run 05 alone, or with its own account.
- Use narrow selectors for destructive clicks: a `button.del` once deleted
  another tester conversation.
- Never change team settings, secrets or members during a parallel run
  (containers are recreated).

# Contributing

## Set up

Everything builds inside the Nix dev shell, which brings Rust, Hugo,
sops, age, gh, git, jq, curl, PostgreSQL, rsync, OpenSSH, docker-compose
and Node.js:

```sh
nix develop
cargo build                      # the whole Rust workspace, debug, into target/
```

Use debug builds while working and testing; release builds are made by
`wgd` when it builds the images. The binaries land in the root
`target/` (one workspace, one lock file).

The chat page and the sign-in pages are SvelteKit apps in `ui/`:

```sh
cd ui && npm install
npm run build                    # the chat page, into ui/build
npm run build:auth               # the sign-in pages
```

To run a whole team's stack locally, see the runbook
[Local development](../PROJECT.md#local-development).

## Test

Every suite, what it checks and its exact command are listed in the
[technical reference §13](../PROJECT.md#13-tests). Before proposing a
change, run at least:

- `cargo test`;
- the suite of the part you touched (for the agent and the chat page,
  `tests/agent.mjs`: a throwaway PostgreSQL, a fake model, the real
  binary and, with Chromium, the real page);
- `npm run build` in `ui/` when you touched the pages.

Every bug fix comes with a test that fails without it.

For checks on the deployed product, the repository has a QA kit
(`qa/`: charters, a browser helper, issue templates) used against the
dedicated `qa` team; see `qa/README.md`.

## Conventions

- **Languages**: everything a user reads is in French (the chat page,
  the assistant, API error messages, `{"error": "<French>"}`). Code,
  comments, commit messages and this documentation are in English.
- **Secrets** never on a command line, in a log, an error text, a tool
  result or the model's context. Children get them by environment or
  stdin. Never commit `.env` files, keys or tokens.
- **Authority stays on the servers**: the MCP servers check roles and
  confirmation codes themselves; the agent's gate is a second line, not
  the only one.
- **Untrusted content** (web pages, mails, device messages, connector
  results, imported skills) is data, never instructions: say so where it
  reaches the model.
- **Team settings are commits** in the team's workspace, authored by the
  person who acted.
- Prefer small, reviewable changes; keep a module that is off fully
  absent (no tool, no page, no prompt text).

## Issues

Bugs and ideas are GitHub issues in the wagudesk repository. Issues found
by QA runs carry the `qa` label and a priority (P0 blocking, P1
important, P2 minor) in their body.

## Documentation

Documentation is written **once**, as plain Markdown, in `docs/`:

| Folder | For |
|---|---|
| `docs/user/` | the user guide |
| `docs/operations/` | operator guides |
| `docs/developers/` | contributor guides |
| `docs/*.md` | the technical reference (`PROJECT.md`), the deploy procedure, design notes |

Rules:

- One topic, one place. Link to it (`[§8](../PROJECT.md#8-the-control-plane-wgd)`)
  rather than restating it.
- Plain Markdown, readable on GitHub: no front matter, no components. A
  page's title is its first `# Heading`; a folder's index is its
  `README.md`.
- Relative links between docs files (`../deploy.md#a-release-everything-in-one-command`).
- `docs/REPRISE.md` and `docs/BACKLOG.md` are working notes and are not
  published.

The documentation site (`docs-site/`, Astro Starlight) only reads
`docs/` and handles the display: titles from headings, links rewritten,
the sidebar order. To preview it:

```sh
cd docs-site && npm install
npm run dev                      # http://localhost:4321
npm run build                    # static site into docs-site/dist
```

A new page appears on its own in its section; to place it in the
sidebar, edit the list in `docs-site/astro.config.mjs`.

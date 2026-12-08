# PoC plan

Decisions (2026-12-08): MCP servers in Rust (`rmcp`, Streamable HTTP — IronClaw
rejects stdio MCP), sites in Hugo, customer workspaces as private GitHub repos,
secrets with sops + age, everything local with Docker for the PoC.

## Steps

Each step on its own branch, tested before merge.

1. **Go/no-go: multi-user in one instance.** IronClaw 1.4.1 (static musl
   release, sha256-checked) in a container with Postgres; 3 users created via
   `POST /api/webchat/v2/admin/users`; check that threads, memory and extension
   credentials are separated, and what roles `owner`/`admin`/`member` allow.
   Open question: does `hosted-single-tenant` allow several users, or is
   `production` needed?
2. **Control plane + template**: `cp new-customer <id>` creates the private
   GitHub repo from `template/workspace`, an age key, the stack config.
3. **`mcp-site` + preview + skill `update-site`**: e2e "add an article" →
   branch + Hugo build → preview URL in the chat → "publish" (approval) →
   merge → deploy to a local SFTP server.
4. **`mcp-compta`** (Dolibarr REST, container) and **`mcp-mail`** (IMAP/SMTP,
   GreenMail for tests).
5. **`mcp-dns`** (dry-run, then Cloudflare), docs.

## Open questions

- Does an MCP server receive the calling user's identity (audit, "only admin
  may publish")?
- Seeding identity files (`AGENTS.md`, `SOUL.md`…) and skills by script.
- `production` profile: undocumented beyond one line.

## Findings

(filled as steps complete)

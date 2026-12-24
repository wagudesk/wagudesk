# API access

With the API module, you can drive **your own** conversations from a
terminal, a script or an editor, with a personal token.

## Tokens: « Accès API »

- « Accès API » in the sidebar: create a token with a name and a lifetime
  (7, 30 or 90 days). It is shown **once**: copy it then.
- The list shows each token's name, last 4 characters, dates, last use
  and state; revoke one at any time. At most 10 live tokens per person.
- A token works only on your conversations, with your rights, and only
  for: your profile, listing and opening conversations, sending
  messages, following a run, answering a confirmation, stopping a run,
  your tasks. Everything else (memory, sharing, settings, tokens, the
  journal) is refused, for admins too.
- Leaving the team revokes your tokens. A token keeps working after you
  sign out of the page: revoke it to stop it.

## The `wgd-chat` client

The repository ships `scripts/wgd-chat` (bash, curl, jq):

```sh
export WGD_URL=https://chat-<team>.desk.wagu.lu
export WGD_TOKEN=wgdp_…            # better: read it from a file or a secret store
wgd-chat me                         # who am I
wgd-chat new                        # a new conversation, prints its id
wgd-chat send -t <ID> "Résume les factures échues"   # streams the answer
wgd-chat threads | tasks | show <ID> | follow <ID>
wgd-chat answer <ID> <CALL> oui|non # answer a confirmation
wgd-chat stop <ID>
```

It exits with code 3 when a confirmation waits for you.

## Raw HTTP

Send `Authorization: Bearer wgdp_…` to
`https://chat-<team>.desk.wagu.lu/api/v1/…`: `GET /me`, `GET /threads`,
`PUT|GET /threads/{id}`, `POST /threads/{id}/messages` (`{id, text}`,
the id makes retries safe), `GET /threads/{id}/events` (server-sent
events), `POST /threads/{id}/gates/{call}`, `POST /threads/{id}/cancel`,
`GET /tasks`, `GET /events`. Errors come back as JSON
`{"error": "<message in French>"}`. Creating and revoking tokens is
journaled.

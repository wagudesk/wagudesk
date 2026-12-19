# 11 API tokens and wgd-chat

Refs: issue #21; docs/PROJECT.md « Accès API: personal tokens »; scripts/wgd-chat.

- [ ] « Accès API » page: make a token (shown once), list, revoke.
- [ ] `scripts/wgd-chat me | threads | send | show | follow | answer | stop` against chat-qa with the token: all work; exit codes 0/1/3 as documented.
- [ ] Revoked token: 401 at once. Token of qa-member cannot read qa-admin's threads.
- [ ] Token not accepted on another team's chat URL (one GET /api/v1/me only).
- [ ] Token never in logs/journal in clear.

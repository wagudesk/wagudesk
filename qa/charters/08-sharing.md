# 08 Sharing and collaboration

Refs: issue #11; docs/PROJECT.md « Shared conversations »; ui Share.svelte.

- [ ] qa-admin shares a conversation with qa-member as reader: read-only, said so, no input box, fits on phone.
- [ ] As writer: qa-member writes, authors shown, told that their own access is used.
- [ ] Unshare: qa-member loses it at once (reload).
- [ ] Follow a shared conversation: updates arrive.
- [ ] qa-member cannot reach an unshared thread by its URL or by the API (`GET /api/v1/threads/<id>` → 403/404).

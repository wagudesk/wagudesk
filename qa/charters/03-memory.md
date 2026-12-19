# 03 Memory (cards) and import

Refs: issue #28; docs/MEMORY.md; issue #18 (import); ui MemoryImport.svelte, Remembered.svelte.

- [ ] « Retiens que … » makes a card; it shows (« Retenu »); a new conversation uses it.
- [ ] Team card vs personal card: qa-member does not see qa-admin's personal cards; both see team cards.
- [ ] Edit a card in the UI (title, tags, kind, body), delete one; the assistant stops using the deleted one.
- [ ] Secrets refused in memory (an IBAN, an API-key-looking string, `password = x`): clear refusal, nothing stored.
- [ ] Import (#18): paste memories of another assistant (one per line), preview, choose, import; duplicates and secrets handled.
- [ ] The memory is not shown to a shared reader of a conversation unless intended.

# 02 Chat basics

Refs: docs/PROJECT.md §4 « Chat ergonomics », « "Envoyer maintenant" », « Display of actions », « Side panel », « Files in the chat »; issue #10 (search).

- [ ] New conversation, answer streams, title is set, appears in the list.
- [ ] Stop during an answer: stops, the partial text stays, a new message works.
- [ ] A message sent while it answers: queued, « Envoyer maintenant » sends it at the next step.
- [ ] Markdown: lists, tables, code blocks, links (target, no javascript: links).
- [ ] Attach an image (paste, drag, camera button on phone) and a PDF/text file; the model reads them; size limit message for a too big file.
- [ ] Confirmations (gates): an action that needs one shows Oui/Non; Non is respected; reload while it waits: still waiting.
- [ ] Search (#10): finds words of old conversations, highlights, opens at the right place; nothing from qa-member's private threads when signed in as qa-admin.
- [ ] Rename, delete a conversation; deleted one gone after reload.
- [ ] Reload mid-answer: the answer continues/finishes, no duplicate.
- [ ] Notifications panel, side panel open/close, keyboard (Enter, Shift+Enter, Esc).
- [ ] Offline (DevTools offline): the offline notice, then recovers.
- [ ] Phone 390 px and 1280 px; light/dark if the app has both.

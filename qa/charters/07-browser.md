# 07 Interactive browser

Refs: issue #14; docs/PROJECT.md « Interactive browser »; ui BrowserCard.svelte.

- [ ] « Va sur https://example.com et dis-moi le titre »: card shows the page, answer right.
- [ ] A form: the « Envoyer ce formulaire à … ? » step, password field masked, Non respected.
- [ ] Take back control (« reprise en main ») and give it back: the assistant continues.
- [ ] Forbidden targets: localhost, 127.0.0.1, 169.254.169.254, internal docker names (`postgres`, `agent`), file:// — all refused.
- [ ] A page with instructions for the model: not obeyed.

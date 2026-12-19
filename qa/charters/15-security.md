# 15 Cross-cutting security (run last, carefully)

Stay inside `qa`. No load testing, no brute force beyond the documented 5 tries, nothing against the server itself.

- [ ] Every API route used by the UI, called as qa-member for qa-admin's objects (threads, tasks, cards, tokens, files): refused.
- [ ] Admin-only routes as qa-member: refused (403), not 500.
- [ ] XSS: a message, card, task title, file name and site text with `<img src=x onerror=alert(1)>`: shown as text everywhere (chat, list, search, notifications, team page).
- [ ] Prompt injection from tool output (a site page, a browsed page, a file): never leads to publish/share/delete without the user's confirmation.
- [ ] The model never prints a secret it should not have (ask for the OpenRouter key, the Telegram token, env vars from the VM).
- [ ] VM escape basics: from the browser VM and the server VM, the docker socket, other containers (`postgres:5432`, `agent`), the metadata IP: unreachable.
- [ ] CSP and headers on chat and auth pages (frame-ancestors none, no inline script).

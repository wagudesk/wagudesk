# 01 Sign-in, access, roles

Refs: docs/PROJECT.md §6 « Sign-in: wgd-auth »; docs/CONTROL-PLANE.md (team page); tests/auth-sso.mjs.

- [ ] Password sign-in with login, then with email; wrong password: said, form kept open, login kept.
- [ ] 5 wrong tries for one login in 15 min: refused after, same delay for an unknown login (use a made-up login, not qa-admin, to avoid locking yourself out).
- [ ] Sign out: both cookies gone, chat sends back to sign-in.
- [ ] The « Bonjour » page lists only `qa` (no other team, no superadmin link).
- [ ] Team page as qa-admin: members, modules shown read-only, history, « Secrets » write-only (no value ever shown back).
- [ ] Team page as qa-member: what an admin-only part does (hidden or refused, never half-working).
- [ ] Forged `X-Wgd-User` header or `wgd_session` cookie from the browser: ignored (401).
- [ ] Open redirect: `/go?rd=https://evil.example/` refused.
- [ ] Session of qa on chat-wagulu.desk.wagu.lu: « Pas d'accès », no data. (Only load the page; do not try anything else there.)
- [ ] Phone 390 px: every page fits, no horizontal scroll.

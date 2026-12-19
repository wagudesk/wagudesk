# 05 Code workspace: VM in the browser and on the server

Refs: docs/PROJECT.md §11c; docs/BACKGROUND.md §6b (switch); issue #27 (Files editor), #19 (jobs); ui Terminal.svelte, Editor.svelte, ServerMachine.svelte.

- [ ] Terminal drawer opens, browser VM boots, `uname -a`, `apk add jq` works (OpenSSL fix: no « BAD signature »), `sudo apk update` works.
- [ ] Files (#27): tabs, git state markers, diff view, save; a file changed by the model shows up.
- [ ] The model runs code in the VM (« écris et lance un script qui… »), shows output.
- [ ] Switch Navigateur ↔ Serveur (runner_chat) per conversation: the model gets one note after a switch, disks are separate (a file made in one is not in the other).
- [ ] Default machine in Réglages for the member; a new conversation uses it.
- [ ] Server console: interactive (vim/top work), resize, reconnect after closing the drawer, replay of recent output.
- [ ] Two members on the server at once; the cap (RUNNER_MAX_VMS=2): a third gets a clear message, not a hang.
- [ ] Reset of the server machine: confirmation, then a fresh disk.
- [ ] Phone: the drawer is usable or clearly not offered.

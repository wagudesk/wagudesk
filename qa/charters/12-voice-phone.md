# 12 Voice and phone app

Refs: issues #22 (dictation, audio answers), #23 (PWA, device capabilities); ui voice.js, device.js, PushSettings.svelte.

- [ ] Dictation button: with a fake microphone (Chromium `--use-fake-device-for-media-stream --use-fake-ui-for-media-stream`), transcription arrives in the box; refused permission: clear message.
- [ ] Audio answer (if offered): plays, can be stopped.
- [ ] PWA: manifest valid, installable (Lighthouse-like checks: icons, start_url, service worker registered), offline page.
- [ ] Push notifications settings: subscribe/unsubscribe flow without errors (actual delivery may not be testable headless: say so).

# wagu-ui-poc — POC d'UI de chat (SvelteKit)

Remplacer l'UI web d'IronClaw par la nôtre, **sans toucher au serveur** : on parle
le contrat WebChat v2 à travers la gateway existante. Le jour où l'on remplace
IronClaw par notre propre serveur, l'UI ne change pas — si les routes tiennent.

## Lancer

```sh
bun install        # ou : npm install
bun run dev        # ou : npm run dev
```

Puis http://localhost:5173 :

- **Base URL** : l'origine du stack, ex. `http://127.0.0.1:3101`.
  En dev, si la gateway bloque le CORS, viser directement IronClaw
  (`http://127.0.0.1:<port>`) avec un **token IronClaw** au lieu d'un `wgk_…`.
- **Token** : dans `sessionStorage`, comme l'UI actuelle.

## Build vérifié

`bun run build` passe : 147 modules, sortie statique dans `build/`
(`index.html` + `_app/`), adaptée à un service par Caddy.

Versions du build vérifié (2026-12-10) :

| Paquet | Version |
|---|---|
| bun | 1.4.5 |
| @sveltejs/kit | 3.5.2 |
| svelte | 5.60.2 |
| vite | 8.4.2 |
| @sveltejs/vite-plugin-svelte | 7.3.3 |
| @sveltejs/adapter-static | 4.0.1 |

## Trois pièges de SvelteKit 3 (rencontrés pour de vrai)

1. **Plus de `svelte.config.js`** : `config_file_unsupported`. La config passe
   par le plugin — `sveltekit({ adapter: adapter({ fallback: 'index.html' }) })`.
2. **Le plugin vient de `@sveltejs/kit/vite`**, pas de
   `@sveltejs/vite-plugin-svelte` (qui n'exporte pas `sveltekit`).
3. **`$lib` a été retiré** au profit de `#lib`, et `#lib` exige une carte dans
   `package.json` :
   ```json
   "imports": { "#lib/*": "./src/lib/*" }
   ```

`$app/stores` et `$page` fonctionnent encore en 3.5.2 (utilisés ici).

## Ce que fait le POC

| Écran | Appels |
|---|---|
| Connexion | `GET /api/health`, `GET /session` |
| Conversations | `GET /threads`, `POST /threads` |
| Conversation | `GET /threads/{id}/timeline` (poll 1,5 s), `POST /channels/web-app/messages` |

Chaque message et chaque thread porte un `client_action_id`
(`crypto.randomUUID()`) : sans ça, un retry réseau envoie deux fois le message —
et donc deux propositions de publication.

Chaque écran affiche la **réponse brute** du serveur dans un `<details>` : c'est
l'outil de travail de l'étape 0 (`PROBE.md`). Il disparaîtra ensuite.

## Ce qui n'est pas là (assumé)

- Pas de dialogue d'approbation (`code` + `confirmed`) — l'étape d'après.
- Pas d'aperçu de site en iframe (`proposal_preview`).
- Pas d'écran d'admin (utilisateurs, extensions).
- Pas de tiroir VM : à reprendre de `mcp/vm/web` via `/__wgd/vm.js`.
- Pas de style de marque : c'est une coquille, l'identité vient après.

## Mise en production du POC

Build statique (SPA), servi par la gateway :

```caddy
handle @api { reverse_proxy ironclaw:3000 }   # l'API reste chez IronClaw
handle       { reverse_proxy ui:8000 }         # page + /assets/* viennent d'ici
```

`stack/gateway/brand/ui.js` (131 lignes d'injection) disparaît alors.

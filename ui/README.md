# ui/ : l'interface de chat de wgd-agent (SvelteKit, Svelte 5)

Une page statique (SPA) qui parle l'API de `wgd-agent` (`docs/PROJECT.md`
§4, « Agent container ») sur la même origine. La passerelle connecte les gens (wgd-auth) et
ajoute qui parle (`X-Wgd-User`, `X-Wgd-Gateway-Key`) : la page ne porte
aucun jeton.

## Lancer en local

L'agent local d'abord (`.data/agent-dev/run.sh`, port 3190), puis :

```sh
cd ui
nix shell nixpkgs#bun -c bun install
nix shell nixpkgs#bun -c bun run dev     # http://localhost:5173
```

Le proxy de vite (`vite.config.js`) joue la passerelle : `/api` part vers
l'agent avec la clé de `.data/agent-dev/gateway-key` et `X-Wgd-User:
esteban`. Réglages : `AGENT_URL`, `AGENT_GATEWAY_KEY`, `AGENT_USER`.
`/__wgd/credit` et `/__wgd/auth/mode` n'existent pas en local : pas de
pastille de crédit ni de déconnexion, c'est normal.

`bun run build` sort la page dans `build/` (`index.html` en repli).
`UI_BASE=/chemin` la place sous ce chemin (l'image de l'agent la sert à la racine,
`build/Dockerfile`, shard agent). Les chemins viennent alors de
`$lib/base.js`. La CSP est une balise meta.

## Ce que fait la page

- **Fils** à gauche, groupés par date (aujourd'hui, hier, 7 jours, plus
  ancien), avec le point « en cours », la suppression, et sur mobile un
  tiroir.
- **Conversation** : texte streamé mot à mot (SSE) et rendu Markdown,
  réflexion repliable, outils repliables (libellés en français, état,
  arguments, résultat), erreurs.
- **Confirmations (`gate`)** : une carte « Autoriser / Refuser ». Écrire
  un autre message vaut refus.
- **Images** : bouton, coller, glisser-déposer (4 au plus, 5 Mo chacune).
  Seulement si `/api/v1/me` dit `images` : le modèle les voit
  (`LLM_VISION`), ou l'agent les passe à `image_read` de mcp-site
  (`AGENT_ATTACH_DIR`).
- **Fichiers** (tout type, si `/me` dit `files`) : même bouton (trombone),
  coller, glisser-déposer ; 8 au plus, 20 Mo chacun. Envoyés d'abord au
  fil (`POST …/files`), puis nommés par le message ; affichés en puces
  téléchargeables (docs/PROJECT.md §4, « Chat ergonomics »).
- **Envoyer maintenant** : pendant une réponse, le bouton Envoyer reste à
  côté de Stop ; le message part tout de suite et l'agent le lit à sa
  prochaine étape (après le résultat d'un outil, ou à la fin de sa
  réponse). En attendant, il est affiché à part, en pointillés.
- **Affichage des actions** : ouvert (détails toujours ouverts), normal,
  compact (une ligne pour une suite d'actions et de réflexions, qu'un clic
  déplie). Choisi dans le panneau, gardé par login (`lib/prefs.svelte.js`,
  localStorage).
- **Panneau latéral** (`Panel.svelte`, bouton en haut à droite ; sur
  mobile dans la barre du haut, en tiroir) : état de la réponse (outil en
  cours, accords attendus avec un lien vers chacun, messages en attente),
  crédit IA, liens de la conversation (aperçus marqués), fichiers du fil,
  mode d'affichage.
- **Reprise** : flux perdu → relecture du fil puis nouveau flux ; un run
  en cours se retrouve avec son texte partiel.
- **Terminal** (espace de code, si `/api/v1/me` dit `code`) : la VM de
  l'utilisateur, dans un tiroir sous la conversation. Elle tient le pont
  avec les outils vm_* de l'agent. Elle reste allumée d'un fil à l'autre,
  et ses fichiers sont gardés dans le navigateur
  (`lib/vm.svelte.js`, `Terminal.svelte` ; le cadre est servi par l'agent
  sous `vm/`, docs/PROJECT.md §11c).
- Thème sombre seulement, palette Nord (jetons `--wg-*` dans `src/app.css`, géométrie de `ui-respecs.md`) ; l'accent bleu givre pour les actions et l'assistant, le vert pour « fait »
  (`static/brand`, polices Inter et Space Grotesk auto-hébergées, OFL).
- **« Wagu travaille »** : à la place des trois points, un point perdu dans
  un cercle invisible (`PanicDot.svelte`, moteur `lib/panicdot.js`). Il trace
  une humeur (triangle, carré, cercle, pentacle plus rare, infini, perdu,
  perplexe) avec 1 à 4 points aussi écartés que possible (1 point 18 % du
  temps, 4 points 40 %), glisse calmement d'une humeur à l'autre, et panique
  parfois : la même poussée pour tous les points, de force tirée en 1/x² (plus
  c'est fort, plus c'est rare). Une seule boucle `requestAnimationFrame`,
  arrêtée onglet caché ; avec `prefers-reduced-motion`, une dérive lente.

Fichiers : `src/lib/Chat.svelte` (un fil : chargement, événements,
envoi, affichage), `Tool.svelte` (un appel d'outil et sa confirmation),
`Composer.svelte` (la saisie), `PanicDot.svelte` (l'indicateur de travail), `Panel.svelte` (le panneau latéral),
`md.js` (Markdown), `api.js`, `state.svelte.js` (moi, mes fils, le
crédit), `prefs.svelte.js` (réglages par personne), `tools.js`
(libellés).

## Markdown : repris de chat-ui

Le rendu suit celui de Hugging Face chat-ui (Apache-2.0,
`src/lib/utils/marked.ts`, `parseIncompleteMarkdown.ts`) :

- `remend` referme ce que le flux laisse ouvert (gras, liens, blocs de
  code), pour que ça ne clignote pas en texte brut ;
- `marked` (GFM) rend le Markdown ;
- `highlight.js` (cœur et quelques langages) colore le code.

Leurs composants Svelte ne sont pas repris : ils dépendent de Tailwind et
de leurs stores.

Le rendu est plus strict que le leur :

- le HTML brut s'affiche en texte ;
- les liens ne sont gardés qu'en http(s) et mailto ;
- pas d'images distantes ;
- DOMPurify repasse sur le résultat.

## Pièges de SvelteKit 3

1. Plus de `svelte.config.js` : la config passe par le plugin,
   `sveltekit({ adapter: adapter({ fallback: 'index.html' }) })`.
2. Le plugin vient de `@sveltejs/kit/vite`.
3. `$lib` est remplacé par `#lib`, qui demande sa carte dans
   `package.json` : `"imports": { "#lib/*": "./src/lib/*" }`.
4. Après de gros changements, si vite sert un composant périmé, supprimer
   `node_modules/.vite` et relancer.

## À faire

- **Les tests du navigateur** pour l'espace de code : les fichiers gardés
  après un rechargement, et un push git depuis la VM.
- **La mémoire de l'agent** (le « workspace ») : à concevoir.

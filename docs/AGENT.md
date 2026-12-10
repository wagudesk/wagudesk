# Remplacer IronClaw : inventaire et esquisse

État : inventaire fait ; serveur `agent/` : lot 1 fait (pas encore déployé), lot 2 à venir.

Pourquoi : IronClaw a peu de chances d'être maintenu. On le remplace par
notre propre serveur d'agent en Rust, en s'inspirant de la pile de goose
(`rmcp`, `agent-client-protocol`, axum, tokio, reqwest, schemars,
opentelemetry).

## 1. Ce qu'IronClaw fait pour nous aujourd'hui

Pour chaque élément : ce qu'on utilise, et ce que ça nous coûte.

| # | Fonction | Ce qu'on utilise | Ce que ça coûte aujourd'hui |
|---|---|---|---|
| 1 | Boucle d'agent | LLM via OpenRouter (provider `openrouter`, `reasoning_details` conservé), modèle = preset par équipe `@preset/wagudesk-team-<id>`, appels d'outils, streaming | impossible d'ajouter des champs au corps de la requête (d'où les presets) ; **pas d'images** dans l'adaptateur OpenRouter |
| 2 | Client MCP | serveurs MCP « hébergés » : mcp-site, git, vm, compta, mail, dns, llm, chacun avec un bearer par utilisateur, enregistrés par l'API (`register-hosted-mcp`, `install`, `setup`) | **https public obligatoire**, IP privées refusées en dur : chaque appel d'outil sort par l'IP publique et revient par le Caddy de l'hôte (hairpin), alors que les serveurs sont sur le même réseau docker ; `connect-mcp` doit se connecter *en tant que* chaque utilisateur |
| 3 | Multi-utilisateur | comptes `admin`/`member`, un jeton d'API par utilisateur (`POST /admin/users`), fils de discussion par utilisateur | aucune isolation entre entreprises dans une instance : une instance par équipe ; jetons à synchroniser (`sync-users`, gopass, `users.caddy`) |
| 4 | Stockage | Postgres + pgvector (fils, messages, comptes, secrets), TLS obligatoire et vérifié | conteneur `pki` juste pour ça ; le « resource governor » est un singleton : jamais deux processus |
| 5 | WebUI | chat (fils, timeline, événements SSE), pièces jointes, réglages | patchée par la passerelle avec des remplacements de texte dans le JS minifié : la marque, le titre, le panneau TEE, **un bug SSE** (reconnexion jusqu'à 30 s, PR amont non fusionnée) ; tout casse en silence à la prochaine version |
| 6 | Scripts ajoutés | `boot.js` (jeton), `vm.js` (onglet code de mcp-vm), `brand/ui.js` (marque, pastille de crédit) | injectés dans `<head>` par la passerelle ; ils dépendent du DOM d'IronClaw |
| 7 | Persona | `SYSTEM.md` rendu par `wgd persona` et installé dans IronClaw | — |
| 8 | Pièces jointes | fichier dans le volume `home`, et le message dit « lis-le là » | `read_file` échoue sur les images : on passe par l'outil `image_read` de mcp-site |
| 9 | Validation des outils | `auto_approve_tools: true` partout | la confirmation « publier ? » est faite par le persona, pas par l'interface |
| 10 | Non utilisé | projets partagés (cachés), skills, routines, `thread-scrape` | — |

La connexion n'est pas dans la liste : elle est déjà à nous. wgd-auth
gère la connexion, et la passerelle injecte le jeton IronClaw de
l'utilisateur.

## 2. Ce qu'on gagne à le refaire

- **Les MCP en direct sur le réseau interne** : plus de hairpin, plus de
  https public obligatoire. Plus besoin de `connect-mcp` en tant que
  chaque utilisateur : le serveur d'agent sait qui parle (la passerelle le
  lui dit) et passe l'identité aux serveurs MCP.
- **Plus de jetons IronClaw** : l'identité vient de la passerelle
  (`X-Wgd-User` signé, comme pour mcp-vm). `sync-users` se réduit à la
  liste des membres.
- **Des images natives** : contenu multimodal envoyé tel quel à OpenRouter.
- **Des champs libres dans la requête** (`provider`, `reasoning`…) : les
  presets deviennent optionnels.
- **Des validations d'outils dans l'interface** : un bouton « Publier » et
  non une promesse du modèle.
- **Les traces OpenTelemetry** : une trace par message, avec un span par
  appel LLM et par appel d'outil.
- **Une interface à nous** : plus de patchs sur du JS minifié ; la marque,
  la pastille de crédit, l'onglet code et le lien vers la page d'équipe
  y sont prévus d'entrée.

## 3. `wgd-agent` : le serveur (`agent/`)

Un conteneur par équipe, à la place d'`ironclaw` (même adresse `.12`).
Point de départ : la spec `docs/AGENT-SPEC.md` (oi-kit, un process par
équipe, le `gate` comme confort et l'autorité dans les MCP). Mais **on
fait mieux** que le contrat d'IronClaw (`docs/webchat-v2.md`) au lieu de
le recopier.

- **Moteur** : oi-kit (`oi-kit-agent`, `oi-kit-providers`,
  `oi-kit-provider-types`, version figée `=0.1.0-alpha.16`). C'est une
  machine à états faite d'opérations (inférence, outils…) dont les effets
  sont persistés, et qui reprend depuis l'état sauvé.
- **LLM** : le fournisseur `openrouter` d'oi-kit, en streaming. Les
  paramètres libres (`provider`, `reasoning`) passent par
  `configured_parameters` : les presets deviennent optionnels.
- **HTTP** : axum.
- **Stockage** : Postgres de la stack, schéma `wgd_agent` (à côté
  d'IronClaw pendant la bascule, et dans les sauvegardes `pg_dump`).
  Chaque message est rangé tel qu'oi-kit le produit (JSON), dans l'ordre ;
  la conversation se rejoue en les fusionnant.
- **Identité** : la passerelle seule. Elle envoie `X-Wgd-User` (le login)
  et `X-Wgd-Gateway-Key` (secret partagé de la stack). Les membres
  viennent d'un fichier écrit par `wgd` (`login, email, name, role`).
  **Plus de jetons par utilisateur.**
- **Persona** : le `SYSTEM.md` rendu par `wgd persona`, relu s'il change.
- **Outils** (lot 2) : `rmcp` vers les mcp-* de la stack, en direct sur
  le réseau interne.
- **Télémétrie** : `tracing` ; oi-kit ouvre déjà des spans `gen_ai.*`
  (OpenTelemetry au lot 3).

## 4. L'API (`/api/v1`)

| Méthode | Chemin | Rôle |
|---|---|---|
| GET | `/health` | 200 `ok` |
| GET | `/api/v1/me` | `{login, name, email, role, assistant}` |
| GET | `/api/v1/threads` | mes fils, du plus récent : `[{id, title, updated_at, running}]` |
| PUT | `/api/v1/threads/{id}` | crée le fil `{id}` (UUID choisi par le client) ; idempotent |
| GET | `/api/v1/threads/{id}` | `{thread, messages, running, partial}` |
| DELETE | `/api/v1/threads/{id}` | supprime le fil |
| POST | `/api/v1/threads/{id}/messages` | `{id, text}` (UUID du client) → 202 `{run: true}` ; idempotent sur `id` ; 409 si un run tourne déjà |
| POST | `/api/v1/threads/{id}/cancel` | arrête le run en cours |
| GET | `/api/v1/threads/{id}/events` | flux SSE du fil (ci-dessous) |

Un **message** :

```json
{"id":"…","role":"user|assistant","created":1765338970,
 "parts":[{"type":"text","text":"…"},{"type":"thinking","text":"…"},
          {"type":"tool_call","id":"…","name":"…","args":{}},
          {"type":"tool_result","id":"…","ok":true,"text":"…"},
          {"type":"error","text":"…"}]}
```

Le **flux** est fait pour être simple à reprendre :

- **Reconnexion** : le client relit `GET /threads/{id}` puis rouvre le
  flux. Pas de curseur à garder.
- **À l'ouverture** : si un run tourne, un événement `partial` donne le
  message en cours, avec tout le texte déjà reçu.

Les événements :

| Événement | Données | Quand |
|---|---|---|
| `run` | `{status: "running"\|"done"\|"failed"\|"cancelled", error?}` | début et fin d'un run |
| `delta` | `{message_id, parts}` | morceaux du message en cours, mot à mot |
| `message` | un message complet | quand il est enregistré |
| `partial` | un message en cours | à l'ouverture du flux |
| `ping` | — | toutes les 15 s |

Plus tard :

- `gate` (validation demandée) et `POST /threads/{id}/gates/{gate}`, au lot 2 ;
- pièces jointes et images ;
- `PUT /api/v1/admin/members` si on préfère que `wgd` pousse les membres
  plutôt que d'écrire le fichier.

## 5. Lots

1. **Le tuyau** (fait, `tests/agent.mjs` 33/33) :
   - santé, identité par la passerelle, membres, fils ;
   - un message, et sa réponse streamée en SSE depuis OpenRouter ;
   - persona, stockage Postgres ;
   - aucun outil.
2. **Les outils** :
   - `rmcp` vers mcp-site, git, vm, compta, mail, dns, llm ;
   - événements des outils ;
   - `gate` persisté (reprise après redémarrage) et images.
3. **Le confort** : OpenTelemetry, pièces jointes, mémoire, et la bascule
   (`chat2-<id>` à côté, puis équipe par équipe).

L'interface (`ui/`, SvelteKit, reprise du POC) suit l'API au fur et à
mesure.

## 6. Questions ouvertes

- **L'historique IronClaw** : le reprendre (lecture de leur Postgres) ou
  repartir à neuf ?
- **La bascule** : côte à côte sur `chat2-<id>`, puis équipe par équipe ?

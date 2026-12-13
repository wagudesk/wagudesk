# Remplacer IronClaw : inventaire et esquisse

> **Historique.** Document de conception du remplacement d'IronClaw (décembre 2026).
> C'est fait : wgd-agent (`agent/`) a remplacé IronClaw le 2026-12-10. L'état
> actuel est dans `docs/PROJECT.md` ; ce qui reste dans `TODO.md`.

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
fait mieux** que le contrat d'IronClaw (relevé dans `docs/webchat-v2.md`, supprimé depuis : voir l'historique git) au lieu de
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
- **Outils** (lot 2, `tools.rs`) : les mcp-* de la stack, en direct sur le
  réseau interne (`http://mcp-site:8000/mcp`…), par le client MCP
  d'oi-kit (`ExtensionManager`, un jeu de connexions par membre). Chaque
  appel porte le bearer du membre qui parle : les serveurs savent qui
  appelle, comme aujourd'hui, sans rien changer chez eux. Les outils
  sont nommés `<serveur>__<outil>`.
  - Fichiers écrits par `wgd` : `AGENT_MEMBERS` gagne `bearer` ;
    `AGENT_TOOLS` liste les serveurs et les règles de confirmation.
  - **Confirmation (`gate`)** : la règle `proposal_publish` fait attendre
    l'appel ; `mail_send+code` seulement l'appel qui porte un `code`
    (le second des outils en deux temps). Liste par défaut : publier, la
    compta qui ne se défait pas, et la confirmation de mail, DNS et LLM.
    La demande est un message de la conversation : elle survit à un
    redémarrage. Les serveurs gardent l'autorité (rôles, codes).
  - **Images** : envoyées au modèle si `LLM_VISION=1` (un preset cache le
    modèle : `wgd` le sait, pas oi-kit). Sinon, avec `AGENT_ATTACH_DIR`
    (le volume où mcp-site lit les pièces jointes), l'image y est rangée
    et une note que seul le modèle voit lui dit d'appeler `image_read`
    (le modèle d'images de `[llm]`), comme avec IronClaw.
- **Télémétrie** : `tracing` ; oi-kit ouvre déjà des spans `gen_ai.*`
  (OpenTelemetry au lot 3).

## 4. L'API (`/api/v1`)

| Méthode | Chemin | Rôle |
|---|---|---|
| GET | `/health` | 200 `ok` |
| GET | `/api/v1/me` | `{login, name, email, role, assistant, images}` (`images` : le modèle voit les images, LLM_VISION) |
| GET | `/api/v1/threads` | mes fils, du plus récent : `[{id, title, updated_at, running, shared, follow}]`, puis ceux partagés avec moi (`shared_by`, `shared_by_name`, `role`) (docs/BACKLOG.md 09) |
| PUT | `/api/v1/threads/{id}` | crée le fil `{id}` (UUID choisi par le client) ; idempotent |
| GET | `/api/v1/threads/{id}` | `{thread, origin, messages, gates, running, partial, access, via, thread_owner, shares, follow, names, gates_for, actor}` (`gates` : les confirmations en attente ; `gates_for` : qui doit y répondre ; `access` : owner, write, read, team ; `via` pour une invitée : share, task (un passage d'une tâche partagée), parent (le sous-agent d'un fil partagé, en lecture) ; `origin` d'un passage : `{scope, of, path, trigger}`, `of` : la tâche personnelle d'un autre membre ; chaque message a son `author`) ; 404 pour qui n'y a pas accès |
| DELETE | `/api/v1/threads/{id}` | supprime le fil (son créateur seulement : 403 pour une invitée) |
| GET | `/api/v1/threads/{id}/shares` | le partage (docs/BACKLOG.md 09, agent/src/share.rs) : `{owner, owner_name, role, via, follow, shares: [{login, name, role, shared_by, at}], members, manage, task}` (`task` : la tâche dont le fil est un passage, `{scope, of, path}`) ; une conversation ou un passage de tâche se partage, pas un sous-agent (il se lit avec son parent) |
| PUT | `/api/v1/threads/{id}/shares/{login}` | `{role: read\|write, acknowledged}` : invite (ou change le droit) ; le créateur seulement ; une nouvelle invitation demande `acknowledged: true` (l'avertissement de la page), sinon 422 |
| DELETE | `/api/v1/threads/{id}/shares/{login}` | retire l'invitation (le créateur, ou l'invitée elle-même) : le fil, ses sous-agents, ses résultats, sa recherche, ses notifications partent pour elle (sauf si un partage de la tâche les lui donne encore) ; 422 pour quitter un fil ouvert par sa tâche (on quitte la tâche) |
| PUT | `/api/v1/threads/{id}/follow` | `{login\|null}` : qui assure le suivi (le créateur ou une invitée) ; le créateur seulement |
| POST | `/api/v1/threads/{id}/messages` | `{id, text, images?: [{mime, data}], files?: [{id, name, mime}]}` (UUID du client ; images en base64, png/jpeg/webp/gif, 4 au plus, 5 Mo chacune) → 202 `{run: true}` ; idempotent sur `id` ; 409 si un run tourne déjà. Écrire pendant qu'une confirmation attend la refuse (le modèle le sait) |
| POST | `/api/v1/threads/{id}/gates/{call}` | `{allow: true\|false}` : la réponse à une confirmation → 202, le run reprend ; 404 si rien n'attend pour cet appel |
| GET | `/api/v1/threads/{id}/messages/{mid}/images/{n}` | la `n`-ième image du message |
| POST | `/api/v1/threads/{id}/files?name=…` | joint un fichier au fil (corps brut, 20 Mo au plus) → `{file: {id, name, mime, size, author}}` ; le créateur et une invitée qui participe (gardé dans le dossier du fil, avec son auteur) ; 403 en lecture seule |
| GET | `/api/v1/threads/{id}/files` | les fichiers du fil `{files: [{id, name, mime, size, at, author}]}` ; le créateur et ses invitées |
| GET | `/api/v1/threads/{id}/files/{file}` | un fichier du fil ou que l'assistant a remis (`vm_get`), en téléchargement ; le propriétaire du fil et ses invitées (docs/PROJECT.md §11c) |
| GET | `/api/v1/schedules/task?scope=…&path=…&of=…` | la page d'une tâche planifiée ; `of` : la tâche personnelle d'un autre membre, partagée avec moi (sinon 404) ; `sharing: {manage, shares, members, mine, owner_name}`, `history` (je vois ses passages) |
| PUT | `/api/v1/schedules/shares` | `{scope, path, login, role: read\|write, acknowledged}` : partage une tâche (sa page, ses instructions, tous ses passages qui ont tourné au nom de cette personne, passés et à venir) ; la personne au nom de qui elle tourne seulement (403 sinon, même une admin) ; nouvelle invitation : `acknowledged: true`, sinon 422 |
| DELETE | `/api/v1/schedules/shares` | `{scope, path, login, of?}` : retire l'invitation (la personne qui l'a faite) ou la quitte (l'invitée elle-même, `of` pour la tâche personnelle d'un autre) : ses passages, leurs sous-agents, sa recherche, ses notifications partent pour elle |
| POST | `/api/v1/threads/{id}/cancel` | arrête le run en cours |
| GET | `/api/v1/threads/{id}/events` | flux SSE du fil (ci-dessous) |
| GET | `/api/v1/search?q=…&limit=…` | recherche plein texte dans le texte de mes messages et des fils partagés avec moi (docs/BACKLOG.md 08, 09) : `{results: [{thread, title, kind, message, role, at, snippet: [{text, hit}], shared_by}], names}`, meilleurs d'abord ; 422 sans un mot |
| GET | `/api/v1/journal` | le journal des actions sensibles (agent/src/journal.rs, BACKLOG 10), du plus récent : `{entries: [{id, at, kind, tool, action, target, reference, requester, approver, asked, origin, state, detail, decided_at, ended_at, thread, thread_title}], more, admin, people, names}` ; filtres `kind` (site, mail, dns, compta, llm, web, github), `state` (refused, executed, failed, unknown, approved, running, ou `pending`), `person`, `from`, `to`, `before` (RFC 3339), `limit` (100 au plus). Une admin lit celui de l'équipe, un membre les actions qui le concernent (demandées ou approuvées par lui, faites dans ses fils, dans un fil partagé avec lui tant qu'il l'est, ou par une tâche d'équipe dont il est responsable : son `owner:`) ; `thread` seulement pour qui peut ouvrir le fil (propriétaire, invitées tant que partagé) |
| GET | `/api/v1/journal.csv` | le même journal en fichier CSV (`Content-Disposition: attachment`), mêmes filtres (sauf `limit`) et mêmes règles de lecture, les 10 000 plus récentes : UTF-8 avec BOM, `;`, en-têtes français (Date, Action, Type, Cible, Référence, Demandé par, Origine, Approuvé ou refusé par, Confirmation demandée, État, Détail, Décidé le, Terminé le, Conversation), dates dans le fuseau de l'équipe ; chaque cellule entre guillemets, une cellule qui commence par `=` `+` `-` `@` (ou tabulation, retour chariot) précédée d'une apostrophe (pas de formule dans un tableur) |
| GET | `/api/v1/connectors` | les connecteurs du catalogue (agent/src/connectors.rs, BACKLOG 11) : `{connectors: [{id, name, publisher, description, host, access, permissions, data, tools: [{name, description, listed}], dropped, credential: null\|{label, help, set}, state: on\|off\|down, detail, checked_at, down_since, enabled_by, enabled_by_name, enabled_at}], editable}` ; réservé aux admins de l'équipe (403 pour un membre, décidé le 2026-12-13 ; leur assistant utilise quand même les connecteurs actifs), `editable` toujours vrai. Jamais l'identifiant lui-même |
| PUT | `/api/v1/connectors/{id}` | `{credential?, acknowledged}` : une admin l'active (nouvelle activation : `acknowledged: true`, la page a montré ce qu'il lit et envoie) ou change son identifiant ; le serveur est d'abord joint (avec l'identifiant) : 422 s'il ne répond pas, refuse l'identifiant ou ne propose aucun outil approuvé (rien n'est changé) ; 403 pour un membre, 404 hors catalogue |
| DELETE | `/api/v1/connectors/{id}` | une admin le désactive : plus aucun appel dès maintenant, identifiant effacé |
| POST | `/api/v1/connectors/{id}/check` | une admin le vérifie (liste ses outils de nouveau) : « en panne » ou de nouveau actif ; 409 s'il est inactif |
| GET | `/api/v1/github` | les pull requests (agent/src/github.rs, BACKLOG 13) : `{configured, editable, repos: [{name, github, base, protected, description, allowed, changed, added_by, added_at}]}` : les dépôts de l'équipe qui sont sur GitHub (mcp-git `/internal/repos`) et ceux qu'une admin a autorisés ; `configured: false` sans jeton GitHub sur le serveur (`me.github` aussi) |
| PUT, DELETE | `/api/v1/github/repos/{name}` | une admin autorise (avec son nom GitHub du moment) ou retire un dépôt ; 403 pour un membre, 404 pour un dépôt qui n'est pas sur GitHub ; répond comme `GET /api/v1/github` |
| GET | `/api/v1/github/pr?repo=…&branch=…` | l'aperçu de la confirmation et la carte : `{repo, github, base, head, files: [{status, path}], files_total, commits: [{commit, subject}], pr: null \| {number, url, title, draft, state (open, closed, merged), base, head, head_sha, synced, checks: {state, label, items: [{name, state, label, url}]}}}` ; états `pending` (en attente), `running` (en cours), `success` (réussi), `failure` (échoué), `none` (aucun test) ; 422 avec la raison en français (dépôt non autorisé ou pointé ailleurs, branche principale ou protégée, branche inconnue) |

Un **message** :

```json
{"id":"…","role":"user|assistant","created":1765338970,
 "parts":[{"type":"text","text":"…"},{"type":"thinking","text":"…"},
          {"type":"image","mime":"image/png","n":0},
          {"type":"tool_call","id":"…","name":"site__site_read","args":{}},
          {"type":"tool_result","id":"…","ok":true,"text":"…"},
          {"type":"gate","id":"<call>","name":"site__proposal_publish","args":{},"answer":null},
          {"type":"error","text":"…"}]}
```

Un outil se lit en trois temps, tous dans des messages :

1. le `tool_call` dans le message de l'assistant ;
2. le `gate` éventuel, avec `answer` à `null`, puis `"allow"` ou `"deny"` ;
3. le `tool_result` avec le même `id`, dans un message `user` : c'est le
   format d'oi-kit, à afficher sous l'appel.

Le **flux** est fait pour être simple à reprendre :

- **Reconnexion** : le client relit `GET /threads/{id}` puis rouvre le
  flux. Pas de curseur à garder.
- **À l'ouverture** : si un run tourne, un événement `partial` donne le
  message en cours, avec tout le texte déjà reçu.

Les événements :

| Événement | Données | Quand |
|---|---|---|
| `run` | `{status: "running"\|"done"\|"waiting"\|"failed"\|"cancelled", error?, gates?}` | début et fin d'un run ; `waiting` : une confirmation attend (`gates`) |
| `delta` | `{message_id, parts}` | morceaux du message en cours, mot à mot |
| `message` | un message complet | quand il est enregistré |
| `gate` | `{id, answer}` | une confirmation vient d'être répondue |
| `partial` | un message en cours | à l'ouverture du flux |
| `ping` | — | toutes les 15 s |

Plus tard :

- pièces jointes autres que les images (lot 3) ;
- `PUT /api/v1/admin/members` si on préfère que `wgd` pousse les membres
  plutôt que d'écrire le fichier.

## 5. Lots

1. **Le tuyau** (fait, `tests/agent.mjs` 33/33) :
   - santé, identité par la passerelle, membres, fils ;
   - un message, et sa réponse streamée en SSE depuis OpenRouter ;
   - persona, stockage Postgres ;
   - aucun outil.
2. **Les outils** (fait, `tests/agent.mjs` 68/68 avec un faux serveur MCP ;
   essayé en local sur les vrais mcp-* de wagulu) :
   - les mcp-* en direct, avec le bearer du membre ;
   - appels et résultats dans les messages ;
   - `gate` persisté (reprise après redémarrage), refus, ou refus en
     écrivant autre chose ;
   - images envoyées par l'utilisateur.

   Reste : le persona ne doit plus demander « tu confirmes ? » dans le
   texte pour ce que le `gate` demande déjà.
3. **L'espace de code dans l'agent** (fait, `tests/agent.mjs` 82/82) :
   ce qu'était mcp-vm vit dans `src/vm/` (docs/PROJECT.md §11c).
   - Les outils vm_* restent un serveur MCP (`/mcp/vm`), appelé en local
     par le client de l'agent avec le bearer du membre (le serveur
     `code`).
   - Le pont vers la page, le réseau de la VM (WISP) et les fichiers du
     cadre sont sous `/v2/vm/`, derrière la connexion de la passerelle.
   - Le tiroir Terminal est dans `ui/`.
   - Un conteneur de moins ; l'interface d'IronClaw perd son Terminal.
4. **Le confort** : OpenTelemetry, pièces jointes, mémoire, puis la
   bascule (`/` passe à l'agent, IronClaw s'en va).

L'interface (`ui/`, voir `ui/README.md`) parle `/api/v1` : fils, flux,
outils, confirmations, images, et le Terminal de l'espace de code.

### Côte à côte : `/v2/`

wgd-auth connaît une origine par équipe. L'agent vit donc sur le même
hôte que le chat, sous `/v2/`, et IronClaw garde le reste. Essayé sur la
stack locale de wagulu : page, fils, outils, image par `image_read`,
pastille de crédit.

- **Image** (shard `agent` de `build/Dockerfile`, généré depuis `stack/shards.toml`) :
  - l'interface est construite avec `UI_BASE=/v2` (contexte `uisrc` =
    `ui/`) et servie par l'agent lui-même (`AGENT_UI_DIR`, repli sur
    `index.html`) ;
  - `/_app/immutable` est en cache long, le reste en `no-cache` ;
  - la CSP de la page est dans une balise meta (empreintes du script de
    SvelteKit).
- **Compose** (service `agent`) : le Postgres de la stack (schéma
  `wgd_agent`), le persona, `AGENT_DIR` en lecture seule, et le volume
  `home` (sous-chemin `workspace`) monté en `/attach` pour les images
  que mcp-site lit.
- **Passerelle** : `handle_path /v2/*`, derrière la même connexion.
  - Elle ajoute `X-Wgd-User` et `X-Wgd-Gateway-Key`, en remplaçant ceux
    du navigateur.
  - Elle retire `Authorization` et `Cookie`.
  - Elle répond 404 si `AGENT` n'est pas `on`.
- **`wgd`** (`cp/src/agent.rs`) :
  - le module `agent` de `customer.toml` (oui par défaut) ;
  - la clé de la passerelle dans gopass, `<id>/agent-gateway-key` ;
  - deux fichiers dans `customers/<id>/agent/` : `members.json` (avec
    les bearers de `wgd connect-mcp`) et `tools.json` (les mcp-* des
    modules). `up` et `connect-mcp` les réécrivent, `deploy` les pousse.

## 6. Questions ouvertes

- **L'historique IronClaw** : le reprendre (lecture de leur Postgres) ou
  repartir à neuf ?
- **La bascule** : quand `/v2/` aura fait ses preuves, `/` passe à
  l'agent. Équipe par équipe ?

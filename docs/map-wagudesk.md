wagudesk · main @ e18fb5a · 2026-12-10 · en prod : wagulu, lagouttedor

# Comment marche wagudesk

Chaque équipe a sa stack : une passerelle qui vérifie qui parle, son assistant (wgd-agent) et des serveurs MCP qui seuls détiennent les accès de l'entreprise. Vue d'ensemble d'abord ; cliquez un bloc pour son détail.

[Connexion](#connexion) [Dans wgd-agent](#agent) [Cycle d'une tâche](#taches) [Outils et confirmations](#outils) [Espace de code](#vm) [Modifier le site](#site) [Déploiement](#deploy) [Qui détient quoi](#secrets)

## Vue d'ensemble

Trait plein bleu : le chemin d'un message. Pointillé ocre : vers l'extérieur. Tous les blocs mènent à leur détail.

## Connexion et chemin d'une requête

[↑ vue d'ensemble](#top)

```mermaid
sequenceDiagram
  autonumber
  participant N as Navigateur
  participant E as Edge (Caddy hôte)
  participant P as Passerelle équipe
  participant A as wgd-auth
  participant G as wgd-agent
  N->>E: GET chat-ID.desk.wagu.lu
  E->>P: vers l'adresse .10 de l'équipe
  P->>A: cette session vaut pour l'équipe ?
  alt pas de session
    A-->>N: page de connexion (Infomaniak, Google, mot de passe)
    N->>A: se connecte
    A-->>N: ticket à usage unique
    N->>P: /__wgd/auth/callback?ticket=…
    P-->>N: cookie wgd_session (cet hôte seulement)
  end
  A-->>P: oui : login
  P->>G: requête + X-Wgd-User + clé passerelle (sans Cookie ni Authorization)
  G-->>N: page, API, flux SSE
```

- L'edge public sert quatre noms par équipe : le site (`ID.desk…`), les aperçus, le chat, et `auth.desk…`. Aucun ne mène aux serveurs MCP.
- La passerelle demande à wgd-auth **à chaque requête** : retirer quelqu'un de l'équipe le déconnecte aussitôt.
- L'identité est posée par la passerelle, jamais prise du navigateur ; l'agent vérifie la clé de la passerelle.
- En local (`wgd up`), même stack derrière un edge local en authentification basique.

## Dans wgd-agent

[↑ vue d'ensemble](#top)

```mermaid
flowchart LR
  subgraph API["API /api/v1"]
    th["threads, messages, cancel"]
    ev["events : fil et membre (SSE)"]
    fl["files, images"]
    pm["permissions, tasks"]
  end
  subgraph RUN["Runs et tâches"]
    tk["tasks.rs : statut, limites, reprise"]
    rn["run.rs : machine oi-kit"]
  end
  subgraph PR["Prompt"]
    ps["persona AGENT.md"]
    me["mémoire équipe + membre, skills"]
  end
  subgraph TL["Outils"]
    gt["gate (confirmations)"]
    bi["/mcp/agent : list_tools, http_fetch, improvement_note"]
    mm["/mcp/memory"]
    vm["/mcp/vm → onglet"]
    ex["serveurs MCP de la stack"]
  end
  th --> tk --> rn
  rn --> PR
  rn --> gt --> bi & mm & vm & ex
  rn --> llm(["OpenRouter"])
  rn --> db[("Postgres")]
  tk --> ev
```

- Un message lance un **run** côté serveur ; fermer l'onglet ne l'arrête pas.
- Chaque tour : le prompt est reconstruit (persona, nom et ton de l'équipe, contexte équipe et membre, index des skills), puis inférence, puis outils, jusqu'à 40 tours.
- Les outils passent d'abord par le **gate** ; ceux qui demandent une confirmation attendent le bouton.
- Trois serveurs MCP vivent dans l'agent lui-même (mémoire, outils de base, VM), appelés en local avec le bearer du membre, comme les autres.

## Cycle d'une tâche

[↑ vue d'ensemble](#top)

```mermaid
stateDiagram-v2
  [*] --> queued: message (limite atteinte)
  [*] --> running: message
  queued --> running: une place se libère
  running --> waiting: outil à confirmer
  waiting --> running: Confirmer / Refuser
  running --> done: réponse finie (résumé)
  running --> failed: erreur, crédit épuisé
  running --> cancelled: Arrêter
  running --> interrupted: redémarrage de l'agent
  interrupted --> running: repris une fois
  done --> [*]
  failed --> [*]
  cancelled --> [*]
```

- Un fil est une **tâche** : genre (`chat` aujourd'hui), statut, résumé. Chaque run est une ligne de `runs` (début, fin, raison, appels, usage).
- Au démarrage, les runs coupés passent `interrupted` et sont relancés une fois depuis la conversation enregistrée ; un appel d'outil coupé reçoit une erreur « interrompu », il n'est pas rejoué.
- La page suit tout par `/api/v1/events` : pastille et vue « Tâches », confirmation possible depuis la liste.
- Limites : runs en parallèle par genre, tours par tâche. Pas de plafond en prix ; seul le crédit de l'équipe arrête.
- À venir (docs/BACKGROUND.md) : tâches de fond, sous-agents, tâches planifiées, VM côté serveur.

## Outils et confirmations

[↑ vue d'ensemble](#top)

```mermaid
flowchart TD
  M["Le modèle appelle un outil"] --> G{"Une règle du gate ?"}
  G -- non --> C["Appel direct"]
  G -- oui --> B["Bouton Confirmer / Refuser"]
  B -- Refuser --> R["Rien n'est fait, le modèle est prévenu"]
  B -- Confirmer --> C
  C --> S["Serveur MCP, avec le bearer du membre"]
  S --> V{"Le serveur vérifie : rôle, code des appels en deux temps"}
  V -- ok --> X["Dolibarr, mail, DNS, git, site, crédit"]
  V -- refus --> E["Erreur expliquée au modèle"]
```

- **Règles par défaut** : publier le site, écrire en compta, envoyer un mail, changer le DNS, changer de modèle, acheter du crédit.
- **Toujours** (non modifiable) : changer la mémoire de l'équipe, `http_fetch` autre que GET.
- Les admins ajustent les règles sur la page **Confirmations** ; elles vivent dans `assistant/permissions.toml` du dépôt de l'équipe.
- La persona ne redemande pas « tu confirmes ? » : le bouton est la seule confirmation. L'autorité reste dans les serveurs.
- Serveurs : site, git (dont la mémoire), compta, mail, dns, llm. Chacun ne voit que le SHA-256 des bearers.

## Espace de code (la VM)

[↑ vue d'ensemble](#top)

```mermaid
sequenceDiagram
  participant M as Modèle
  participant A as wgd-agent (/mcp/vm)
  participant H as Pont (WebSocket)
  participant T as Onglet du membre
  participant V as VM Alpine (WASM)
  participant W as WISP (agent)
  M->>A: vm_exec / vm_put / vm_get …
  A->>H: opération + arguments
  H->>T: vers le dernier onglet ouvert
  T->>V: exécute dans la VM
  V->>W: réseau sortant
  W-->>V: public seulement (+ git.internal → mcp-git)
  V-->>T: résultat
  T-->>A: réponse (fichiers en base64)
  A-->>M: résultat de l'outil
```

- La VM tourne **dans le navigateur** : disque dans l'OPFS, rien côté serveur. Sans onglet ouvert, pas de VM.
- Outils : exec, read, write, replace, put (une pièce jointe vers la VM), get (un fichier vers le membre, téléchargeable), exec_background et job (commandes longues), git_clone.
- Le réseau de la VM passe par le WISP de l'agent : adresses publiques seulement ; `git.internal` mène aux dépôts de l'équipe.
- Dans la page : terminal, éditeur de fichiers, taille de la machine (CPU, RAM) au prochain démarrage.

## Modifier le site

[↑ vue d'ensemble](#top)

```mermaid
flowchart LR
  A["proposal_start"] --> B["branche wagu/ID dans le dépôt workspace"]
  B --> C["page_edit, piece_upsert, file_replace, src_apply"]
  C --> D{"hook : le site se construit ?"}
  D -- non --> C
  D -- oui --> E["proposal_preview → preview-ID.desk…"]
  E --> F{"une admin publie ?"}
  F -- plus tard --> C
  F -- oui, confirmé --> G["merge sur main → nouveau r-TIME → live"]
  G --> H["miroir GitHub ws-ID"]
  G -.-> I["publication_revert : même chemin à l'envers"]
```

- Une proposition est un brouillon privé : une branche, rien de visible des visiteurs. Tout membre peut en préparer.
- Chaque commit est vérifié par mcp-git et mcp-site : le site doit se construire (Hugo), seuls les fichiers du site changent.
- L'aperçu s'ouvre par un lien à jeton, qui pose un cookie ; le site est servi tel quel par l'edge.
- Publier : admins seulement, confirmé dans l'interface. Revenir en arrière passe par une proposition, comme le reste.

## Déploiement

[↑ vue d'ensemble](#top)

```mermaid
flowchart TD
  A["wgd deploy ID (laptop)"] --> B["images.yml : tag = hash des sources + plateforme"]
  B --> C{"déjà construite ici ?"}
  C -- non --> D["docker build (une fois)"]
  C -- oui --> E
  D --> E{"le serveur l'a déjà ?"}
  E -- non --> F["docker save | zstd | ssh docker load"]
  E -- oui --> G
  F --> G["config, secrets (stdin), fichiers 0600"]
  G --> H["docker compose up (sans build)"]
  H --> I["edge régénéré, rechargé"]
  I --> J["ménage : garde les tags en usage + les N derniers"]
```

- Le serveur ne construit plus rien : une image dont les sources n'ont pas bougé garde son tag, n'est ni reconstruite ni renvoyée, et sert à toutes les équipes.
- Pas de registre : rien de plus à faire tourner ni à sécuriser sur le serveur.
- Les secrets passent par l'entrée standard de SSH, jamais sur une ligne de commande.
- Premier vrai déploiement fait aujourd'hui pour wagulu et lagouttedor.

## Qui détient quoi

[↑ vue d'ensemble](#top)

| Secret ou donnée | Où | Qui l'utilise |
| --- | --- | --- |
| Clé OpenRouter de l'équipe | `secrets.env` (0600) sur le serveur, gopass | wgd-agent (inférence), mcp-site (vision) |
| Bearer MCP d'un membre | gopass ; l'agent l'a dans `members.json` ; les serveurs n'ont que son SHA-256 | l'agent, au nom du membre |
| Accès Dolibarr, mail, DNS | gopass → le serveur MCP concerné | mcp-compta, mcp-mail, mcp-dns seulement |
| Clé de la passerelle | gopass | la passerelle la pose, l'agent la vérifie |
| Deploy keys GitHub | une par dépôt (0600) | mcp-git (miroir) |
| Clé age de l'équipe | gopass ; la publique sur le serveur | sauvegardes chiffrées |
| Mémoire, règles de confirmation | dépôts `workspace` et `user-LOGIN` (mcp-git) | l'agent ; les admins pour l'équipe |
| Fichiers du chat | volume `attach` ; Postgres pour ceux remis par vm_get | le propriétaire du fil seulement |

Tiré du code de wagudesk/wagudesk (main @ e18fb5a, 2026-12-10). Détails complets : docs/PROJECT.md, docs/BACKGROUND.md, docs/deploy.md.
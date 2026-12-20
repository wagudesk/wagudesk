# Tâches en fond, sous-agents, tâches planifiées (conception)

État : **conception validée le 2026-12-10** (D1 à D6, §8) ; **lot 1 codé**
(runs durables, « Tâches », événements par membre : `agent/src/tasks.rs`),
**lot 3 codé le 2026-12-11** sans les scripts (planificateur, définitions
`tasks/*.md` en mémoire, « Planifiées » dans « Tâches » :
`agent/src/schedule.rs`, docs/PROJECT.md §4), **lot 2 codé le 2026-12-11**
(sous-agents : `agent/src/subtasks.rs`), **lot 4 codé le 2026-12-12** (VM serveur : `runner/`, sans les scripts). La mémoire elle-même : docs/MEMORY.md. Regroupe six entrées de TODO.md :
« laisser tourner en fond », « background agents », « exécuter un agent via
bun run (schedules, VM dispo) », « Workspace : mémoire complète, tâches
passées et récurrentes, scripts, scheduler », « Lot 3 : mémoire » (la part
qui reste), « interface pour inspecter la config ». Les **Décisions** sont
prises (§8).

## 1. Ce qui existe déjà

- **Un run tourne déjà côté serveur.** `api.rs` lance `run::run` avec
  `tokio::spawn` : fermer l'onglet n'arrête rien, la conversation est
  enregistrée message par message (`wgd_agent.messages`) et se relit au
  retour. « Laisser tourner en fond » est donc à moitié fait ; ce qui
  manque :
  1. **Survivre à un redémarrage** : l'état vivant (`run::Live` : en cours,
     annulation, message partiel) n'est qu'en mémoire. Un redéploiement en
     plein run laisse un fil à moitié fini, sans le dire.
  2. **Prévenir** : rien ne signale « fini » ou « attend ta confirmation »
     (un gate en attente bloque le run jusqu'au retour de la personne).
  3. **La VM** : les outils `vm_*` passent par l'onglet (`vm/hub.rs`,
     `NO_TAB`). Sans onglet ouvert, pas de VM.
- **Un seul run par fil**, lancé par un message de la personne. Pas de
  sous-tâche, rien de planifié.
- **Mémoire** (`agent/src/memory.rs`) : celle de l'équipe (dépôt
  `workspace` : `assistant/`, `skills/`) et celle de chaque membre
  (`user-<login>` : `context.md`, `skills/`, notes), dans mcp-git.
- **unkernel tourne aussi dans Node/Bun** (`unkernel/node` : disque
  fichier `FileDisk`, réseau WISP, `attachPty`) avec la même image Alpine
  que le navigateur. C'est ce qui rend possible une VM sans onglet.

## 2. Le modèle : tout est une tâche

Une **tâche** = un fil (thread) avec un genre et un état. Le chat actuel
devient le cas particulier « tâche interactive ».

| Champ | Valeurs |
|---|---|
| `kind` | `chat` (aujourd'hui), `background` (lancée puis laissée), `sub` (lancée par l'agent), `scheduled` (lancée par le planificateur) |
| `parent` | le fil qui l'a lancée (`sub`), la définition planifiée (`scheduled`) |
| `status` | `queued`, `running`, `waiting` (un gate attend), `done`, `failed`, `cancelled`, `interrupted` |
| `summary` | le résultat en quelques lignes (fin du run), ce que le parent ou la liste affiche |
| `max_turns` | tours de modèle max pour cette tâche (pas de plafond en prix pour l'instant, D4) |

Stockage : colonnes sur `wgd_agent.threads` (+ une table `wgd_agent.runs` :
début, fin, état, raison, usage cumulé). Postgres reste la source ; les
définitions planifiées vivent en mémoire git (§5).

## 3. Lot 1 : des runs durables et visibles (« laisser tourner en fond »)

- **Runs durables** : chaque run a sa ligne dans `wgd_agent.runs`. Au
  démarrage de l'agent, les runs `running` deviennent `interrupted` ;
  l'agent les **relance** depuis la conversation enregistrée (oi-kit
  recharge la session : `SessionLoader`), une fois, et le dit dans le fil.
  Un appel d'outil coupé en plein vol n'est pas rejoué à l'aveugle : il
  reçoit une réponse d'erreur « interrompu », le modèle décide.
- **Prévenir** : un flux d'événements par membre (`/api/v1/events`, SSE)
  en plus de celui du fil : `task` (état, résumé), `gate` (attend une
  confirmation). L'interface montre une pastille et une liste « Tâches ».
  Hors de l'interface : D1 (§8).
- **Gates sans personne** : le run passe `waiting`, la personne est
  prévenue, la confirmation se donne depuis la liste des tâches comme
  depuis le fil. Rien ne se confirme tout seul (D2).
- **Limites** : au plus 2 runs de fond en même temps par équipe (file
  `queued` au-delà), un nombre de tours max par tâche ; pas de plafond en
  prix par tâche (D4). Plus de crédit d'équipe = arrêt propre (`failed`,
  raison « crédit épuisé »).
- **Interface « Tâches »** : en cours / en attente / finies, pour chacune
  l'étape courante (outil en cours, nombre d'appels, crédit consommé),
  ouvrir le fil, annuler. Se branche sur le panneau latéral (fait par
  ailleurs, TODO « ergonomie du chat »).

## 4. Lot 2 : sous-agents

- Outils de l'agent : `task_start(title, instructions, tools?, max_turns?)`
  crée une tâche `sub` du même membre (ses droits, son bearer : jamais
  plus), lancée tout de suite (ou `queued`) ; `task_status(id)` ;
  `task_wait(ids, timeout)` rend les résumés ; `task_cancel(id)`.
- Le sous-agent part d'un fil neuf : la persona, la mémoire, ses
  instructions, pas l'historique du parent (contexte court, coût
  maîtrisé). Les outils peuvent être restreints (`tools`), jamais élargis.
- Ses gates remontent à la personne comme les autres (§3).
- Profondeur 1 (un sous-agent n'en lance pas) et N enfants max par run :
  assez pour paralléliser, pas d'explosion de coût.
- L'interface montre les enfants sous le message qui les a lancés, avec
  leur avancement, et le lien vers leur fil.

**Fait (2026-12-11).** Tel que codé (`agent/src/subtasks.rs`, outils dans
`builtin.rs`) :
- `task_start(title, instructions, tools?, max_turns?)` rend l'id tout de
  suite ; `task_status(ids?)` (état, réponse complète des finis) ;
  `task_wait(ids?, timeout_s?)` (par défaut ceux lancés dans ce run et
  ceux qui tournent encore ; 180 s par défaut, 600 au plus ; un sous-agent
  qui attend une confirmation compte comme arrêté) ; `task_cancel(id)`
  (aussi un sous-agent qui attend : ses gates sont fermés) ;
- fil `kind = 'sub'`, colonnes `parent` et `tools` sur `wgd_agent.threads`,
  titre « ↳ … », dans « Tâches » du membre ; premier message : ses
  instructions et « tu ne vois pas la conversation d'origine, termine par
  un compte rendu complet » ;
- outils : ceux du membre sans écriture en mémoire (M9), sans espace de
  code, sans `task_*` ; `tools` (serveurs ou `serveur__outil`) restreint
  encore, un nom inconnu est refusé ; le serveur `agent` reste toujours ;
- limites : `AGENT_MAX_SUBS` par run du parent (5), `AGENT_MAX_RUNS_SUB`
  en même temps pour l'équipe (5, pool à part : un parent planifié qui
  attend dans « background » ne bloque pas ses enfants), `AGENT_SUB_TURNS`
  tours par défaut (20) ;
- arrêter le run du parent arrête ses sous-agents ; quand le dernier
  sous-agent d'un run finit après la fin de ce run, sans que le parent
  ait lu sa réponse (`reported_at`), le parent reprend une fois avec
  leurs réponses (« Mes sous-agents ont fini : je reprends », run
  `subagents`, 3 de suite au plus) ;
- interface : une carte « Sous-agent » sous le message (état en direct,
  lien vers son fil).
- pas encore : un plafond de coût par sous-agent (D4 : seul le crédit
  arrête).

## 5. Lot 3 : tâches planifiées et mémoire complète

- **Définitions en mémoire git**, à côté des skills :
  `tasks/<nom>.md` dans `workspace` (tâches de l'équipe) ou dans
  `user-<login>` (les siennes). En-tête TOML/YAML : `schedule` (cron),
  `owner` (au nom de qui elle tourne : ses droits), `enabled`, `max_turns`,
  `notify` ; le corps = les instructions. L'agent les lit et les écrit
  avec les outils mémoire (une tâche d'équipe passe par le gate, comme le
  reste de la mémoire d'équipe). Historique, revue et retour arrière :
  git (D5).
- **Planificateur** dans wgd-agent : une boucle par minute (crate `cron`),
  relit les définitions (instantanés par commit, déjà en place pour la
  mémoire), crée une tâche `scheduled`, note le dernier passage en base
  (pas de double lancement au redémarrage : clé `(définition, échéance)`
  unique).
- **Scripts** : `scripts/` dans les mêmes dépôts, exécutés dans la VM
  serveur (§6). Une tâche planifiée peut n'être qu'un script (pas
  d'inférence, pas de crédit) ou des instructions pour l'agent.
- **Tâches passées** : la base (fils `scheduled`/`background` et leurs
  résumés) ; la mémoire ne garde que les définitions et ce que l'agent
  choisit d'en retenir (notes). Pas de journal automatique dans git.
- **Interface** : la liste des tâches planifiées (prochain passage, dernier
  résultat, activer/couper, lancer maintenant), et une vue « Configuration »
  en lecture de `assistant.toml`, `context.md`, skills, tâches (équipe et
  perso) ; modifier = passer par l'agent ou par une proposition (comme la
  mémoire), pas un deuxième éditeur. La vue « Configuration » est la page
  « Mémoire » (MEMORY.md lot 4) ; les tâches y viendront avec le lot 3.

**Fait (2026-12-11).** Tel que codé (`agent/src/schedule.rs`) :
- en-tête entre deux lignes `---` : `schedule` (cron à cinq champs, noms
  `mon`/`jan` acceptés, `@daily`…), `owner` (obligatoire pour l'équipe,
  absent ou égal au membre pour la sienne), `title`, `enabled`,
  `max_turns` (1 à 200). **Une seule minute** dans le champ minute : au
  plus une fois par heure (chaque passage coûte du crédit). `notify` n'est
  pas là : la pastille « Tâches » prévient (D1, in-app d'abord) ;
- vérifié à chaque écriture de mémoire (refus clair si la définition ne
  tournerait pas, ou si `owner` n'est pas membre) ; une définition
  invalide arrivée autrement (GitHub, espace de code) est montrée « ne
  tourne pas » dans le prompt et la page ;
- heure de l'équipe : `AGENT_TZ` (défaut Europe/Zurich) ; une minute que
  le changement d'heure saute est sautée ; une minute ratée pendant un
  arrêt n'est pas rattrapée (au plus 4 minutes de retard de la boucle) ;
- « Lancer maintenant » : un passage tout de suite (`trigger` `manual`) ;
  « Couper / Réactiver » : un commit sur la ligne `enabled` (les siennes ;
  celles de l'équipe : une admin) ;
- pas encore : les scripts (`scripts/` est écrivable, rien ne l'exécute :
  lot 4), D2 (actions pré-approuvées), l'admin qui **ouvre** le fil d'une
  tâche d'équipe qui tourne au nom d'un membre (elle voit le dernier
  passage et son résumé). *Fait le 2026-12-12 : elle l'ouvre en lecture
  seule (fil, événements, images ; ni écrire, ni répondre, ni arrêter).*

**Ponctuelles et fuseau horaire (BACKLOG.md 05, fait le 2026-12-12).**
- `at: 2026-12-18 09:00` à la place de `schedule` : une seule fois, à
  cette date et heure locales. Elle part dès que l'heure est venue, avec
  une **marge de 10 minutes** (`ONCE_GRACE_MINUTES` : un redémarrage, le
  pas de la boucle) ; au-delà (serveur arrêté), elle n'est pas rattrapée.
  Jamais deux fois : même clé `(tâche, échéance)` unique. Elle reste
  ensuite listée (« Passée ») avec son passage dans l'historique de sa
  page. Écrire (ou déplacer) une ponctuelle à une date déjà passée est
  refusé ; une ponctuelle passée qu'on ne fait que modifier (instructions,
  couper) reste acceptée.
- `tz: Europe/Zurich` (facultatif) : le fuseau de la tâche, récurrente
  ou ponctuelle ; sans lui, celui de l'équipe (`AGENT_TZ`). Les tâches
  existantes, sans `tz`, gardent leur horaire. La boucle parcourt les
  minutes UTC et lit chacune dans le fuseau de la tâche : 09:00 à Zurich
  reste 09:00 après le changement d'heure (l'heure UTC bouge).
- Changement d'heure, **jamais interprété en silence** : une heure
  ponctuelle qui n'existe pas (on avance l'heure) ou qui a lieu deux fois
  (on recule) est **refusée** à l'écriture, avec une heure qui convient
  (« par exemple 03:30 »). Une récurrente garde la règle d'avant, désormais
  **affichée avant d'enregistrer** (aperçu et page de la tâche, sur les
  douze mois à venir) : la minute qui n'existe pas est sautée, celle qui
  se répète ne tourne qu'une fois, à la première.
- « Modifier l'horaire » : « Une seule fois » (date et heure) en plus des
  rythmes, et le fuseau (celui de l'équipe par défaut) ; l'aperçu
  (`/api/v1/schedules/preview?at=…&tz=…`) montre la date et l'heure
  locales, ou pourquoi elles ne vont pas. L'assistant connaît `at:` et
  `tz:` (consigne « Ta mémoire »), écrit l'heure telle qu'on la dit, sans
  la convertir en UTC.

**Événement métier (BACKLOG.md 04, fait le 2026-12-12).** Une tâche dont
l'en-tête porte `event: facture-echue` (avec `mailbox:` et, si besoin,
`subject:`) passe par le même planificateur, la même clé
`(tâche, échéance)`, le même fil `scheduled` et le même « un seul passage
à la fois ». Le passage n'appelle pas le modèle : wgd-agent
(`agent/src/dunning.rs`) appelle lui-même mcp-compta
(`compta_overdue_invoices`) et mcp-mail (`mail_accounts`, `mail_draft`)
avec le jeton de `owner`. Son compte rendu est la réponse du fil.
- un brouillon de premier rappel par facture : registre
  `wgd_agent.reminders` `(facture, rappel)` ; la facture est relue juste
  avant le brouillon ; rien n'est jamais envoyé ;
- `failed` avec la raison quand la boîte manque ou n'est pas accessible,
  ou quand la comptabilité ou la messagerie ne répondent pas ; `done` sinon ;
  aucune notification quand rien n'est neuf (`Outcome::quiet`) ;
- après un redémarrage, ce fil n'est pas repris par le modèle : ses
  brouillons en cours deviennent `uncertain` (à vérifier, jamais refaits
  seuls). Le passage suivant repart du registre.

## 6. Lot 4 : une VM sans onglet (« bun run »)

Un service **`vm-runner`** par stack (Bun ou Node + `unkernel/node`, même
image Alpine) qui démarre une VM à la demande par membre, pour les tâches
sans onglet (et les scripts planifiés).

- **Même interface d'outils** : `vm/hub.rs` devient un choix d'hôte :
  l'onglet s'il est connecté (interactif), sinon le runner (fond). Les
  outils `vm_*` ne changent pas.
- **Disque** : un fichier ext4 par membre dans un volume (`FileDisk`),
  distinct du disque OPFS du navigateur. Les deux se rejoignent par git
  (`git.internal`, déjà là) et par `vm_put`/`vm_get` (en cours, TODO
  « VM ») (D3).
- **Réseau** : le même WISP et la même politique de sortie
  (`vm/policy.rs`) : le runner se connecte au WISP de l'agent ; il n'a
  aucun accès direct au réseau de la stack.
- **Isolation** : c'est exécuter du code arbitraire sur le serveur. Le
  runner tourne sans privilège, sans capability, en lecture seule sauf
  son volume, avec des limites cgroup (CPU, mémoire, pids), une VM par
  membre au plus, arrêtée après X minutes sans activité. La VM ajoute une
  couche (Linux émulé en WebAssembly), pas une frontière de sécurité
  éprouvée : la limite réelle est le conteneur.
- **Coût** : CPU et RAM du serveur, le contraire de la VM « gratuite » du
  navigateur : réservé aux tâches qui en ont besoin, plafonné par équipe.

**Mise en œuvre (2026-12-12, branche `wip/vm-runner`).** Vérifié d'abord :
unkernel 0.3 démarre l'image du navigateur (`alpine-dev.erofs`) sous Node
24 en 0,9 s, sur un disque fichier par membre (créé depuis le modèle
embarqué, 4 Gio creux, 2 Mio réels au départ) ; les fichiers restent d'un
démarrage à l'autre une fois `sync` fait.
- **Qui prend quoi** : une tâche `scheduled` ou `background` utilise la VM
  serveur, toujours (pas l'onglet même ouvert : deux disques au hasard
  seraient incompréhensibles) ; une conversation (`chat`) garde la VM de
  son onglet, comme aujourd'hui (D3 : pas de VM serveur pour
  l'interactif) ; un sous-agent n'a pas d'espace de code (M9).
- **Service `vm-runner`** (`runner/runner.mjs`, image Bun 1.3 alpine +
  unkernel + `ops.js` partagé avec le cadre du navigateur) : une
  WebSocket vers l'agent (`/vm/runner`, clé `RUNNER_KEY` à part
  d'`INTERNAL_KEY` : un runner compromis ne fabrique pas de jetons
  mcp-git), multiplexée par login ; une VM par membre démarrée au premier
  appel, arrêtée après `RUNNER_IDLE_S` sans appel (600 ; pas tant qu'une
  commande de fond tourne, `RUNNER_MAX_S` au plus), `RUNNER_MAX_VMS` en
  même temps (2) ; `sync` toutes les 2 s et à l'arrêt. L'image de la VM :
  téléchargée chez l'agent au démarrage (`/vm/alpine-dev.erofs`, la même
  que les navigateurs), gardée dans le volume.
- **Réseau** : le WISP de l'agent (`/vm/wisp/`, la même politique de
  sortie ; la clé du runner en en-tête), rien d'autre : le conteneur ne
  joint que l'agent.
- **Conteneur** : utilisateur non root, racine en lecture seule, volume
  `/data` (disques et image), `cap_drop: ALL`, `no-new-privileges`,
  limites CPU, mémoire et pids. Allumé par équipe (`[modules] runner`,
  éteint par défaut : il coûte du CPU et de la RAM au serveur).
- **Ensuite** : les `scripts/` des tâches planifiées (un `script:` dans
  l'en-tête : lancé dans la VM serveur sans modèle, la sortie dans le fil).
- **Fait (2026-12-12)**, testé : `tests/vm-runner.mjs` (18/18, une vraie VM
  sous Bun : démarrage, fichiers gardés après un arrêt et un redémarrage du
  runner, tâche de fond, adresse privée refusée, `vm_get`, arrêt au repos,
  clé exigée sur `/vm/runner` et le WISP), puis la stack locale (image,
  racine en lecture seule, réseau : l'agent seul joignable, ni mcp-git ni
  Postgres ni Internet ; une tâche planifiée du vrai modèle a lancé
  `vm_exec` : Alpine aarch64 démarrée en 1,9 s). Allumé par équipe :
  `[modules] runner = true` (page superadmin « VM serveur »), éteint
  partout pour l'instant. Reste : les `scripts/`.

## 6b. VM du navigateur ou VM serveur, au choix (décidé le 2026-12-19)

Revient sur D3 pour les équipes qui le veulent : une conversation peut
utiliser la VM serveur au lieu de celle du navigateur, et changer à
volonté.

- **Option du superadmin** : `[modules] runner_chat = true` (page
  superadmin « VM serveur dans les conversations », `wgd team <id> set
  --module runner_chat=on`). Exige `runner` (et `code`). Éteinte par
  défaut : c'est le CPU et la RAM du serveur pour de l'interactif. wgd-cp
  la passe à l'agent (`AGENT_VM_SERVER_CHAT=on`).
- **Qui choisit** : chaque membre a une machine par défaut pour ses
  conversations (« Navigateur » sauf choix contraire,
  `wgd_agent.member_prefs.vm_host`) ; chaque conversation peut la changer
  (`wgd_agent.threads.vm_host`, vide : le défaut du membre), par le
  sélecteur du tiroir Terminal, à tout moment. Tâches planifiées et de
  fond : toujours le serveur, comme avant. Sans l'option : toujours le
  navigateur, les deux réglages sont ignorés.
- **Disques séparés**, rien n'est copié : chaque machine garde ses
  fichiers, on passe de l'une à l'autre par git (et `vm_put`/`vm_get`).
  Après un changement, le premier appel `vm_*` de la conversation commence
  par une note au modèle (« cette conversation est passée sur la machine
  serveur : autres fichiers… »).
- **Terminal** : le tiroir montre la machine de la conversation. Serveur :
  une page de cadre à part (`/vm/server.html`, le même xterm) reliée à
  `/vm/server/console` (WebSocket, membre connecté, même origine) ;
  l'agent relaie vers le runner sur sa WebSocket (`pty_open`, `pty_in`,
  `pty_resize`, `pty_close` ; `pty_out` en retour, base64). Un shell par
  membre sur sa machine serveur, gardé quand on ferme le tiroir ; les 64
  derniers Kio d'écran sont rejoués à la réouverture. Onglet « Fichiers » :
  les mêmes opérations, par `POST /api/v1/vm/server/op` (lecture, liste,
  écriture, état git seulement). « Réglages » : la taille du serveur est
  fixe (affichée) ; « Réinitialiser » efface le disque serveur.
- **Arrêt au repos** : une console ouverte où l'on tape compte comme une
  activité ; `RUNNER_MAX_S` ne s'applique qu'aux machines sans console.
  `RUNNER_MAX_VMS` (2 par défaut) reste le plafond : au-delà, le tiroir et
  l'outil le disent clairement. Depuis #50 (2026-12-20) : la console du
  tiroir le dit en français (quand une machine se libère, `RUNNER_IDLE_S`
  après son dernier usage, et « Navigateur » en repli),
  `POST /api/v1/vm/server/op` répond 429 `{error (français), code: "full"}`
  (plus 502), et `GET /api/v1/vm/server` l'annonce avant d'essayer
  (`machine.full`, `machine.max_vms`). L'outil garde le texte anglais pour
  le modèle.
- **Fait (2026-12-19, branche `feat/vm-switch`)**, testé :
  `tests/vm-runner.mjs` 55/55 (une vraie VM sous Bun : conversation sur
  le serveur, note au modèle une seule fois après un changement, défaut du
  membre, refus pour une tâche planifiée ou une conversation inconnue,
  « Fichiers » par `/vm/server/op`, console : frappe, taille, écran rejoué,
  nouveau shell, refus d'une autre origine ; puis le tiroir dans Chromium
  avec `XTERM_DIR`), `cargo test` (agent 112, wgd 28), `tests/agent.mjs`
  858/858.
- **Commandes de fond sur le serveur (2026-12-19, docs/BACKLOG.md 17)** :
  un `vm_exec_background` sur la machine serveur continue page fermée,
  sa durée limite raccourcie à l'âge maximal de la machine ; sa fin
  notifiée ; son état, sa sortie et sa conservation (14 jours) dans
  « Machine serveur » (`agent/src/vm/jobs.rs`).

## 7. Ordre et dépendances

1. **Lot 1** (runs durables, état, prévenir, UI Tâches) : utile tout de
   suite, prérequis de tout le reste.
2. **Lot 2** (sous-agents).
3. **Lot 3** (planificateur, définitions en mémoire, UI config) : peut
   démarrer sans VM serveur (tâches d'agent sans `vm_*`).
4. **Lot 4** (VM runner) : le plus coûteux et le plus sensible.

Dépendances avec le travail en cours : « envoyer maintenant » et le
panneau latéral (ergonomie du chat), `vm_exec_background`, `vm_put`,
`vm_get` (VM), OpenTelemetry (lot 3 d'AGENT.md : une trace par tâche).

## 8. Décisions (prises le 2026-12-10)

| | Question | Choix |
|---|---|---|
| D1 | prévenir hors de l'interface | in-app d'abord ; puis Web Push (PWA, déjà un manifest) ; mail via mcp-mail en option par tâche |
| D2 | un gate dans une tâche sans personne | toujours attendre et prévenir ; plus tard, une liste d'actions pré-approuvées par tâche planifiée (écrite par une admin) |
| D3 | VM des tâches de fond | VM serveur à part, disque à part, échange par git et vm_put/get ; pas de VM serveur pour l'interactif (coût) ; **revu le 2026-12-19 (§6b)** : au choix par conversation si le superadmin donne `runner_chat` à l'équipe |
| D4 | limites | 2 runs de fond en même temps par équipe, 5 sous-agents par run, tours max par tâche, réglables par équipe ; **pas de plafond en prix par tâche pour l'instant** (seul le crédit de l'équipe arrête) |
| D5 | où vivent les tâches planifiées | en mémoire git (`tasks/*.md`), pas en base : historique, revue, l'agent peut les écrire |
| D6 | qui crée une tâche d'équipe | les admins (gate, comme la mémoire d'équipe) ; un membre propose, une admin accepte |

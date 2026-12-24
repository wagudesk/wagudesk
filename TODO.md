# TODO

## Fait (2026-12-10)

- [x] Login refait : wgd-auth central (SSO Infomaniak, Google, mot de passe en parallèle), superadmin esteban@sotil.io
- [x] Metrics et logs (otel -> Grafana Cloud) : logs des conteneurs, metrics Caddy par hôte
- [x] MCP LLM (mcp-llm + wgd-llm) : usage, liste des modèles, changer de modèle, crédit en plus gardé jusqu'à épuisement
- [x] Crédit IA en plus payant : packs Stripe en CHF (superadmins gratuits)
- [x] Titre de la fenêtre du chat : `<équipe> - WaguDesk`
- [x] Page superadmin (`auth.<domaine>/admin`) : équipes à gauche, une équipe à droite, offrir du crédit, changer le modèle
- [x] Page d'équipe (`auth.<domaine>/team/<id>`) pour les admins : acheter un pack, changer le modèle, achats, membres (lecture), historique
- [x] Sauvegardes : code fait (age par équipe, S3 Infomaniak, timer quotidien), **pas en ligne**

## À faire

- [x] Rendre le system.md (directive globales), utiles et donner des pistes pour utiliser au mieux les tool de base a dispo de l agent (fait : `invariants.md` en français, conditionnel au module code, `list_tools`, `http_fetch`, calculs ; modules éteints dits tels quels)
  - ajouter une section continus improvments qui est un directive de relever les points douloureux de l'agents et de propser des idee pour ameliorer l'agent en cointinu (desactivable si besoin), L'agent mentionne quand il y a des chemins difficile ou manqunt ou ameliorable
  > a mettre dans une box particuliere et proposer a l'utilisateur de le publier sous forme d issue github.
  - [x] fait : outil `improvement_note` -> carte « Idée d'amélioration » (lien d'issue GitHub pré-rempli, `[github] issues_repo`), `improvements = false` dans assistant.toml l'éteint ; à faire : relire le ton avec `tests/run-persona.sh`
- [x] ui/ui-respecs.md (thème sombre et géométrie appliqués : jetons `--wg-*`, bulles, carte technique, avatar, champ de saisie ; captures vérifiées)
- [x] list_tools() donne la liste des tools une description et le chemin pour acceder a leur doc d utilisation (fait : `list_tools`, `tool=` pour la doc d'un outil, `server=` pour un serveur)
- [ ] ajouter les fonctions d'ergonomie du chat:
  - [x] reqwest wrappe pour l'agent direct (fait : `http_fetch`, adresses publiques seulement, GET libre, le reste confirmé)
  - [x] laisser tourner en fond (lot 1 de docs/BACKGROUND.md : runs durables, reprise après redémarrage, « Tâches », événements par membre)
  - [x] envoyer le texte maintenant (steer : lu à la prochaine étape du run, docs/PROJECT.md §4)
  - [x] mode ouvert tout le temps (details de tools toujours ouvert)
  - [x] mode normal (comme actuel)
  - [x] mode compact (ne montre qu'une ligne, avec actions et reflexions faites d'affilee jusquau prochain message) ; modes choisis dans le panneau, gardés par login
  - [x] panneau lateral montrant des info utiles comme des etats, des liens clickable (par ex. assets)
  - [x] ajout de fichier binaire dans le chat (en plus de fichier image) ; chemin pour vm_put/vm_get : docs/PROJECT.md §4
  - [x] vm_put(binaryfile, path) (pièce jointe du chat ou base64, 16 Mo)
  - [x] vm_get(path, name) (lien de téléchargement, le propriétaire du fil seulement)
  - [x] vm_exec_background(description ,command, outpath, ?timeout=300s, ?filter: regex) (+ vm_job : état, sortie filtrée, arrêt)
- [x] vm config, petit interface ui pour configurer cpu ram et disk de la vm inbrowser (« Réglages » du terminal, par utilisateur dans ce navigateur, au prochain démarrage)
- [x] docker build une fois local et deploye en poussant les images sur le disque distant (`cp/src/images.rs`, `stack/images.yml` : tags = hash des sources, `docker save | zstd | ssh docker load` des seules images absentes, `wgd deploy --dry-run`, `--remote-build` en secours ; en prod depuis le 2026-12-10 : 132 Mio la première fois, rien ensuite)
- [x] interface de gestion des pemrission des outils agents (fait : page « Confirmations », règles de l'équipe dans `assistant/permissions.toml`, admins seulement)
- [ ] outil de gestion de calendrier / events (infomaniak calendar?)
- [x] background agents: un moyen de demarrer des sub agents, et une interface pour voir leur avancement (fait : `task_start`/`task_wait`, carte « Sous-agent », docs/BACKGROUND.md §4)
- [ ] Tâches en fond, sous-agents, tâches planifiées, VM serveur : conception validée dans docs/BACKGROUND.md (lots 1 à 4 faits, la VM serveur éteinte par défaut ; reste : les scripts des tâches planifiées)
- [x] Mémoire de l'agent (workspace : faits, préférences, notes, skills, tâches passées et récurrentes, scripts) : proposition dans docs/MEMORY.md, M1–M11 décidées, lots 1 (écritures sûres), 2 (index des notes, budget du prompt, skills communs), 3 (recherche `memory_search`, tâches passées `task_history`) et 4 (page « Mémoire », carte « Retenu » avec « Oublier », sous-agents en lecture seule) faits, puis 5 (membre parti) et 6 (tâches planifiées, protection de la mémoire sur GitHub) le 2026-12-11
- [x] executer un agent sans l'onglet du navigateur : VM serveur (vm-runner, docs/BACKGROUND.md §6, 2026-12-12) ; et au choix dans les conversations, navigateur ou serveur, si le superadmin donne `runner_chat` à l'équipe (§6b, 2026-12-19 : sélecteur du tiroir Terminal, défaut par membre, console serveur)
- [ ] Sauvegardes en ligne : créer le bucket Infomaniak, clés dans gopass `wagudesk/backup/s3` (`access_key`, `secret_key`), puis `[backup] enabled = true` et `wgd backup install`
- [ ] Premier vrai achat d'un pack (12 CHF) de bout en bout
- [ ] Lien depuis le chat (pastille de crédit) vers la page d'équipe pour les admins
- [ ] Traces OpenTelemetry dans wgd-agent
- [x] ajouter un vscode (web version) dans la meme idee que le terminal qui permet d'editer les fichiers de la vm. (CodeMirror 6, onglet « Fichiers » : VS Code ne tient pas dans la VM du navigateur, docs/PROJECT.md §11c)
- [x] ouvrir les fichier binaires aussi, principalent les images et fichiers medias via l interface a la vscode, avec une arborescence de fichier pas just kist file (fait : arborescence, images, sons, vidéos et PDF affichés, 16 Mo, « Télécharger » pour tout fichier)
- [x] interface qui permet d'inspecter la config workspace et user, et editer si possible aussi. (fait : page « Mémoire », lecture, historique, annuler, propositions ; modifier passe par l'agent, l'espace de code ou GitHub, M11 de docs/MEMORY.md)

### Libre-service (control plane : docs/CONTROL-PLANE.md ; D1–D6 décidées, phases 1–2 installées sur quizz-vps, phases 3–4 et le GitHub de l'équipe codés, à installer)

- [ ] Gérer les secrets de sa propre organisation (mail, DNS, hébergement ; écriture seule)
  - [x] Mail, DNS, compta : `wgd team-secret`, page d'équipe, coffre (pas sops) — testé en local (`tests/cp.mjs`), sur main, à installer
  - [ ] Hébergement : rien ne lit ce secret aujourd'hui (pas de déploiement vers un hébergement externe)
  - [ ] D3 avant les sauvegardes en ligne : `migrate` a mis `<id>/age` (clé des sauvegardes) dans le coffre du serveur (docs/CONTROL-PLANE.md §9)
- [ ] Notes de l'assistant sur le site (issues #3, #4) — codé le 2026-12-19, branche `feat/issue-3-4-site` (docs/PROJECT.md §11) : outil `page_check` de mcp-site (statut et en-têtes HTTP d'une page des sites de l'équipe seulement, lecture seule, sans proposition ) ; sources front-end (`.svelte`, `.vue`, `.ts`, `.scss`…) acceptées dans `sites/<site>/src/`, jamais publié. **Capture d'écran (#3)** codée le 2026-12-19, branche `feat/issue-3-screenshot` : outil `page_screenshot` (taille demandée, image lue par `image_read`, question possible), service de rendu **wgd-shot** unique par serveur (Chromium sans tête lancé pour une page puis tué, une page à la fois, 30 s, 768 Mio, seulement les sites de l'équipe, sans cookies ni stockage), module `shot` éteint par défaut. Reste : l'installer sur le serveur avec l'accord (docs/deploy.md « Page screenshots ») ; essayer `page_check` et `page_screenshot` en prod (le conteneur joint le Caddy de l'hôte par l'adresse publique ; sinon `SITE_CONNECT` / `SHOT_CONNECT`) ; hors MVP : l'image affichée dans le fil, la page entière, les aperçus. Choix par défaut, à confirmer : ce que la page charge d'un autre hôte (polices, CDN, outils tiers) est refusé et listé ; capture gardée un jour (30 au plus) ; plafond 768 Mio et 30 s ; Chromium sans son propre bac à sable dans le conteneur (le conteneur sert de bac à sable)
- [ ] Ajouter un site — codé (2026-12-11) : mcp-site multi-site, `wgd site <id> add|remove|list`, carte « Sites », limite par équipe (docs/CONTROL-PLANE.md §12.2) ; dans main, déployé avec les releases du 2026-12-12/13 ; reste : domaine propre (plus tard)
- [x] BYOK pour le service LLM (cache la pastille de crédit IA) — wgd byok, pages, wgd-cp installé
- [x] Ajouter ou retirer des membres, changer les rôles — wgd member, pages, wgd-cp installé (essayé en prod : ajout puis retrait)
- [ ] Config GitHub perso (et donc des projets perso)
  - [x] Le compte GitHub de chaque membre, invité sur le dépôt de l'équipe (écriture) et retiré quand il part — wgd member github, pages ; installé, essayé sur wagulu (westixy)
  - [ ] Le GitHub de l'équipe — l'App wagudesk, wgd github, page d'équipe ; codé et testé en local (faux GitHub), reste à créer l'App sur GitHub (docs/CONTROL-PLANE.md §11) puis installer
- [ ] Superadmin : créer, modifier, supprimer une organisation
  - [x] Créer, modifier (nom, modules, forfait IA) : `wgd team`, page superadmin — testé en local, sur main, à installer
  - [ ] Supprimer — décidé : le crédit restant reste, l'admin peut fermer la sienne (double validation), 404 ensuite, purge par le scheduler (plus tard) ; reste : archive finale, S3 (docs/CONTROL-PLANE.md §12)
- [ ] Accès invité — décidé : 0,10 $ puis 0,05 $/mois, 1 site remis à zéro chaque jour, jetables refusées, client = abonnement (mini ~17 CHF avec 11 $ d'IA) ; reste : budget total, inactivité (docs/CONTROL-PLANE.md §12)
- [ ] Pages légales (conditions d'utilisation, confidentialité) : à écrire avant l'accès invité
- [ ] Abonnements : à définir (idée du plus petit : 17 CHF/mois, 11 $ de crédit IA)
- [x] Choisir : control plane complet (2026-12-10), pas d'agent léger
- [x] Installer wgd-cp sur quizz-vps (docs/CONTROL-PLANE.md §10, `wgd server install`), 2026-12-10

## Backlog (docs/BACKLOG.md, ajouté le 2026-12-12)

Fiches détaillées (objectif, MVP, acceptation) dans docs/BACKLOG.md. Ici : où on en est.

### P0 — à faire en premier

- [x] 01. Notifications de tâches (S–M) — fait le 2026-12-12 (agent/src/notify.rs, page « Notifications ») : une par (run, état) pour son propriétaire (finie, échec, à confirmer, interrompue), lien vers le fil, lue à l'ouverture, gardée 30 jours, partie avec le fil ; pas pour une conversation à l'écran. Push fait aussi le 2026-12-12 (agent/src/push.rs, « Sur cet appareil » dans l'onglet Notifications) : Web Push chiffré et signé (VAPID), par appareil et par état, le titre et l'état seulement, jamais le contenu ; un essai, coupé à la déconnexion ; reste un essai sur un vrai téléphone après déploiement. Hors MVP : Slack, mail
- [x] 02. Gestion des tâches planifiées (M) — fait le 2026-12-12 : « Modifier l'horaire » (prochains passages en heure locale avant d'enregistrer), un seul passage à la fois (page et planificateur : verrou par tâche, refus avec lien vers le passage en cours)
- [x] 03. Suggestion de skill après une tâche réussie (S–M) — fait le 2026-12-12 (agent/src/suggest.rs, carte « Skill proposé » dans le fil) : l'outil `skill_suggest` en fin de tâche (aucune écriture), la personne modifie, ignore, enregistre pour elle, pour l'équipe (admin) ou propose à l'équipe (membre : sa proposition) ; secrets, e-mails et téléphones refusés ; un skill proche : sa mise à jour, pas un doublon ; une ouverte par skill, une ignorée pas refaite pendant 30 jours. Choix et coût dans docs/BACKLOG.md ; reste un essai avec un vrai modèle après déploiement (quand il propose, et pas trop souvent)
- [x] 04. Déclencheur Dolibarr : facture échue → brouillon de relance → notification (M–L) — fait le 2026-12-12 (agent/src/dunning.rs, outil `compta_overdue_invoices` de mcp-compta) : une tâche planifiée avec `event: facture-echue` et `mailbox:` est faite par wgd-agent sans le modèle (pas de crédit) ; un brouillon de premier rappel par facture (registre `wgd_agent.reminders`), facture relue juste avant, rien d'envoyé, la personne de `owner` notifiée (pas de notification quand rien de neuf) ; boîte absente ou inaccessible, client sans adresse : signalé, jamais deviné. Pas encore : un essai sur un vrai Dolibarr et une vraie boîte après déploiement ; hors MVP : nouveau mail, webhooks, relances multiples
- [x] 05. Tâches ponctuelles et fuseau horaire (S–M) — fait le 2026-12-12 : `at: 2026-12-18 09:00` (une seule fois, gardée dans l'historique, rattrapée au plus 10 minutes), `tz:` par tâche (défaut `AGENT_TZ`), « Une seule fois » et le fuseau dans « Modifier l'horaire » ; une heure ponctuelle qui n'existe pas ou existe deux fois est refusée, une récurrente suit une règle affichée avant d'enregistrer (sautée / une fois, à la première)

### P1 — après validation terrain

- [x] 06. Procédures en plusieurs étapes, avec pause et reprise (L) — fait le 2026-12-19, pas encore en prod (branche feat/issue-8-procedures) : agent/src/procedure.rs, table `wgd_agent.procedures`, outil `procedure_start` ; « relance d'une facture » en cinq étapes (vérifier, préparer, autoriser, envoyer, consigner) sans le modèle, son fil, ses runs, une confirmation habituelle liée à l'empreinte du message et des chiffres (modifié ou facture changée : nouvelle confirmation), au journal ; redémarrage : l'attente reste, l'envoi coupé passe en « résultat incertain », jamais retenté ; éteint par défaut, `[modules] procedures` (avec mail et compta). Reste : essai réel après déploiement, allumer pour une équipe
- [x] 07. Messagerie bidirectionnelle, un canal pilote (M) — fait le 2026-12-19, pas encore déployé (branche feat/issue-9-telegram, agent/src/telegram.rs) : Telegram, module d'équipe éteint par défaut, jeton du bot en secret d'équipe ; long polling (rien d'ouvert sur la passerelle) ; compte lié par un code à usage unique de la page ; message privé → sa conversation « Telegram » avec ses accès ; réponse en lien (texte sur choix) ; action sensible confirmée dans wagudesk seulement ; notifications (titre et état). Reste : créer le bot, l'allumer pour une équipe, essai réel
- [x] 08. Recherche plein texte des conversations (M) — fait le 2026-12-12, en prod (agent/src/search.rs, champ « Rechercher dans les messages » de la barre latérale, outil `conversation_search`) : le texte visible des messages (le vôtre et celui de l'assistant, pas les résultats d'outils), en français sans accents, mots, « expression exacte », -mot ; extraits tels qu'écrits avec les mots trouvés marqués, un clic ouvre le fil sur le message ; ses propres fils et ceux partagés avec soi (09). Pas encore : les fils d'une tâche d'équipe qu'une admin peut lire
- [x] 09. Sessions collaboratives (M–L) — fait le 2026-12-12, en prod : agent/src/share.rs, table `wgd_agent.shares` ; « Partage » dans le panneau Infos (avertissement avant d'inviter), « lire » ou « participer », suivi, auteur de chaque message, « Partagées avec vous » dans la barre latérale ; un participant agit avec **ses** accès et **sa** mémoire, jamais ceux du créateur ; une confirmation attend la personne dont la réponse l'a demandée ; révoquer (ou quitter l'équipe) retire le fil, ses résultats, la recherche et les notifications. Suites faites (2026-12-12/13) : tâches planifiées et leurs passages partagés (aussi par une admin), pièces jointes d'un participant, invitations des anciens propriétaires listées et retirables
- [x] 10. Journal des actions sensibles (M–L) — fait le 2026-12-12, en prod : agent/src/journal.rs, table `wgd_agent.journal`, « Activité » › « Journal » ; publications, envois de mail, DNS, écritures comptables, modèle et crédit, requêtes web non GET ; demandeur, approbateur, cible, référence, résultat ; refusé / exécuté / échoué / résultat inconnu ; ni secret ni corps de mail ; une admin voit celui de l’équipe, un membre ses actions. Suites faites : brouillons de mail notés, export CSV, un membre voit ce qui le concerne, 365 jours
- [x] 11. Connecteurs administrables, dont MCP (L) — fait le 2026-12-13, en prod (page pour les admins seulement) : agent/src/connectors.rs, catalogue `agent/connectors.toml` (premier : DeepWiki, lecture seule, sans identifiant — à confirmer), page « Connecteurs » ; une admin active (après avoir vu ce qu'il lit et envoie), identifiant chiffré et jamais montré au modèle, seuls les outils approuvés exposés, désactivation immédiate, « En panne » clair sans bloquer le reste ; pas au journal (lecture). Reste : choisir les vrais connecteurs du catalogue, l'essayer en vrai après déploiement
- [x] 12. Navigateur interactif avec reprise en main (L) — fait le 2026-12-19 (agent/src/browser.rs, carte « Navigateur ») : navigateur sans JavaScript dans wgd-agent (pas de Chromium : peu de mémoire, rien de partagé entre équipes), sites autorisés seulement (customer.toml `[modules] browser` + `[browser] sites`, éteint par défaut), l'assistant lit et suit les liens, jamais de formulaire ; la personne prend la main pour se connecter (l'assistant s'arrête), envoi confirmé et journalisé, rien de tapé gardé ni montré au modèle ; paiement et fichiers refusés ; session par membre et conversation, en mémoire, effacée après 30 min sans action ou 4 h. Reste : choisir le portail pilote, l'essai réel ; hors MVP : JavaScript (Chromium partagé, budget dans la fiche)
- [x] 13. Pull requests externes (M–L) — fait le 2026-12-13, en prod : agent/src/github.rs, outils `github_pr_open` (toujours confirmé, journalisé) et `github_pr_status`, page « Pull requests » (une admin autorise les dépôts de l’équipe sur GitHub), aperçu dans la confirmation, carte avec lien et tests (en attente, en cours, réussi, échoué, aucun test) ; brouillon seulement, jamais la branche principale, aucune fusion, pas de doublon. Jeton écrit par wgd-cp depuis l'App GitHub (`cp/src/gh_app.rs`). Reste : ajouter à l'App les permissions Pull requests, Checks, Commit statuses et les faire accepter par chaque installation (docs/CONTROL-PLANE.md §11), puis un essai réel

### P2 — en réserve

- [x] 14. Modèle par tâche ou sous-agent, fournisseur de secours (M–L) — fait le 2026-12-19, branche feat/issue-16-models (pas encore déployé) : agent/src/models.rs, `model:` dans l'en-tête d'une tâche planifiée et `model` de `task_start` (seulement un modèle de `[[llm.openrouter.models]]`, crédit de l'équipe), secours réglé par l'opérateur (`wgd team <id> set --llm-fallback <nom>`) pour les erreurs passagères seulement, dit dans le fil ; modèle utilisé et coût dans « Tâches » et sur la page d'une tâche. Reste : essai réel après déploiement ; secours réglable par une admin (hors MVP)
- [x] 15. Catalogue et import de skills (M–L) — fait le 2026-12-19 (branche feat/issue-17-skills, agent/src/skill_catalog.rs, page « Skills ») : catalogue vérifié `agent/skills.toml` (auteur, versions), import d'un SKILL.md relu (secrets, texte caché, consignes dangereuses refusés ; ce qu'il demande montré ; `allowed-tools`, scripts et annexes laissés de côté), installé par le circuit de la mémoire (admin sur main, membre en proposition), jamais de mise à jour silencieuse, retour à une version précédente ; éteint par défaut (`[agent] skills = "catalog"` ou `"import"`). Reste : relire le contenu du catalogue, l'allumer pour une équipe
- [x] 16. Import depuis un autre assistant (M) — fait 2026-12-19 (branche `feat/issue-18-import`) : Hermes, OpenClaw, fichiers de souvenirs, page « Mémoire » « Importer », mémoire en fiches seulement ; reste : essai avec de vrais exports
- [x] 17. Exécution persistante hors du navigateur (L) — fait 2026-12-19 (feat/issue-19-jobs) : un `vm_exec_background` sur la machine serveur (tâche, ou conversation passée sur le serveur avec `runner_chat`) continue page fermée ; durée limitée par `RUNNER_MAX_S`, arrêt, sortie, journal et conservation (14 jours) dans « Activité › Planifiées › Machine serveur », notification à la fin (docs/BACKLOG.md 17)
- [x] 18. Actions composées sans le modèle (L) — fait le 2026-12-19 (branche feat/issue-20-actions) : routines en lecture seule, catalogue `agent/routines.toml` (versionné) et `assistant/routines.toml` de l'équipe, `routine_list` / `routine_run`, sans le modèle entre les étapes, droits de la personne, mêmes confirmations et même journal, arrêt net à la première erreur ou limite (aucun fichier) ; éteint par défaut (`[modules] routines`)
- [x] 20. Voix et transcription (M) — dictée dans le champ de saisie, transcription à relire avant envoi, audio non gardé, module `voice` éteint par défaut (2026-12-19, #22) ; reste : essai réel, réponses audio hors MVP
- [x] 21. Application native (L) — fait le 2026-12-19 (branche feat/issue-23-app, pas mergée) : la PWA du chat, sans application de magasin (choix par défaut, à confirmer) ; installation (manifeste, icônes, écran de démarrage Android), page « Hors connexion », partage depuis Android (Web Share Target) vers un brouillon de nouvelle conversation, rien d’envoyé sans la personne ; « Prendre une photo » sur téléphone, rien demandé au chargement. iPhone : pas de partage vers WaguDesk (Safari). Reste un essai sur un vrai téléphone. Détail : docs/BACKLOG.md 21
- [x] 19. API et CLI de pilotage, IDE (M–L) — fait le 2026-12-19 (GitHub #21, branche `feat/issue-21-api`, pas encore en prod) : module `api` (éteint par défaut), page « Accès API » (jeton personnel montré une fois, haché, 30 jours par défaut, 90 au plus, révocable, journalisé), liste fermée de routes (ses conversations : envoyer, suivre, confirmer, arrêter ; ses tâches), client `scripts/wgd-chat`. docs/PROJECT.md §4 « Accès API ». Hors MVP : ACP ou MCP pour éditeurs (note dans la fiche)
- [ ] 22. Auto-hébergement, fournisseurs libres, modèles locaux (L) — existe : point d'accès OpenAI-compatible de l'équipe (`wgd byok set-endpoint`)
- [ ] 22. Auto-hébergement, fournisseurs libres, modèles locaux (L) — MVP « choix du modèle » fait (2026-12-19, `feat/issue-24-selfhost`) : `wgd byok set-endpoint` vérifie clé, modèle, appels d'outils, images ; http vers adresse privée (modèle local) ; pas de redirection ; coûts non comptés ; le chat dit où partent les messages ; docs/SELF-HOSTING.md. Reste : essai réel Ollama/vLLM, choix par l'admin, produit auto-hébergé
- [x] 23. Matériel et MQTT (L) — fait le 2026-12-19, pas encore déployé (branche feat/issue-25-mqtt, agent/src/mqtt.rs) : module d'équipe éteint par défaut, broker de l'équipe en lecture seule (le client ne publie jamais), sujets listés à la main, mot de passe en secret d'équipe ; une tâche `event: mqtt:<sujet>` notifie sans modèle (`action: notify`) ou lance l'assistant (`action: assistant`, message donné comme donnée) ; inattendu ignoré et noté ; pas de rafale (10 min par tâche, 30 messages/min, valeurs conservées ignorées) ; page « Connecteurs » pour les admins. Reste : un client pilote, essai réel avec un vrai broker (TLS)
- [x] 24. Export de trajectoires pour l'évaluation (M–L) — fait le 2026-12-19 (branche feat/issue-26-export, agent/src/trajectory.rs, page « Évaluation ») : format `wagudesk-trajectory/1` (JSON Lines, messages OpenAI, issue attendue), 5 cas standards synthétiques, export de conversations choisies (propriétaire, ou admin pour une tâche d'équipe) masqué sur le serveur (secrets toujours, e-mails et téléphones par défaut, résultats coupés), aperçu puis consentement à chaque fois, fichier téléchargé, journalisé ; `wgd-agent replay` rejoue un corpus contre un autre modèle, outils simulés ; éteint par défaut (`[modules] trajectories`). Reste : l'allumer pour une équipe, un essai de rejeu avec de vrais modèles

Premier lot recommandé : 01 + 02, puis 03 à l'essai, puis le pilote 04 ; 06 si le pilote montre des étapes perdues.

### Audit de l'interface, lot « Plus tard »

- [x] 7C. Éditeur complet (onglet « Fichiers ») — fait le 2026-12-12 (Editor.svelte) : plusieurs fichiers en onglets (gardés en passant au terminal, marque « non enregistré » par onglet, question avant d'en fermer un non enregistré) ; état git dans l'arborescence (M, A, ?, D barré, R, U ; point sur un dossier qui contient des changements), relu avec « ↻ Liste » et après un enregistrement ; « Différences » : le fichier ouvert comparé au dernier commit, changements non enregistrés compris. Le commit reste au terminal ou à l'assistant

### Issues GitHub (notes de l'assistant)

- [x] #29 + #2. Photos du site (2026-12-19, branche `feat/issue-29-photos`, pas encore en prod) : `photo_upload` met une photo jointe dans le chat dans une proposition (`static/images/`, chemin pour la page renvoyé ; images seulement, 5 Mo ; l'agent vérifie que le membre peut ouvrir le fil de la pièce jointe) ; `image_read` lit aussi `static/…` et une image publique du web (adresses publiques seulement, 10 Mo). docs/PROJECT.md §11 « Photos du site ». Hors MVP : réduire une photo trop lourde

## Side quest : notre propre agent (wgd-agent)

En Rust, en s'inspirant de la pile de goose (rmcp, agent-client-protocol, axum, tokio, reqwest, schemars, opentelemetry).

- [x] Inventaire et conception (docs/PROJECT.md §4 « Agent container »)
- [x] Lot 1 : le tuyau (fils, SSE, persona, Postgres) — 33/33
- [x] Lot 2 : outils MCP avec le bearer du membre, gate persisté, images — 68/68, essayé en local sur wagulu
- [x] Interface `ui/` sur `/api/v1` (fils, flux, outils, gates, images ; markdown repris de chat-ui)
- [x] Terminal (espace de code) dans `ui/`
- [x] mcp-vm intégré à wgd-agent (`agent/src/vm/`, toujours en MCP, plus de conteneur)
- [x] Retester sur la nouvelle page : fichiers gardés après rechargement, règles de push git — automatisé ce qui peut l'être : tests/agent.mjs (outils, git.internal par WISP), tests/vm-ops.mjs (ce que la VM exécute) ; les règles de push : tests/git-mcp.mjs
- [x] Vérifié dans un vrai navigateur (Chromium sans tête, tests/workspace-browser.sh, 30/30) : fichiers gardés après rechargement et « Réinitialiser », réglages appliqués au démarrage, l'éditeur, un vrai `git push` depuis la VM (`wagu/<id>` accepté, `main`, nouvelle branche et site cassé refusés) ; corrigé : un deuxième onglet se croyait sur le disque gardé (unkernel 0.3 ne lève plus DiskInUseError)
- [x] Côte à côte avec l'ancien agent (même hôte, même connexion) : `wgd` écrit members/tools, Dockerfile, service compose, passerelle ; essayé en local
- [x] Déployer wgd-agent en prod (wagulu, 2026-12-10 ; route publique `mcp-<id>` retirée, images de l'ancien agent supprimées du serveur)
- [x] Persona sans « tu confirmes ? » en double : le gate de l'interface est la seule confirmation (persona, descriptions et réponses des outils, écritures compta ajoutées au gate)
- [x] Bascule : `/` passe à l'agent, l'ancien agent retiré du repo
- [x] Route publique `mcp-<id>.<domaine>` retirée : les MCP ne sont joignables que dans la stack
- [ ] Lot 3 : OpenTelemetry, pièces jointes
- [x] Migration des équipes (wagulu, lagouttedor : 2026-12-10 ; les conversations de l'ancien agent ne sont pas reprises dans le nouveau chat)
- [ ] Nettoyage des traces de l'ancien agent (2026-12-24) : base et rôle Postgres renommés `wagudesk` au prochain `wgd deploy` (`stack/pg-rename.sh`), pièces jointes sous `users/<login>/` (déplacées par l'agent au démarrage), plus de redirection `/v2/`, `wgd cleanup-legacy` ; reste : déployer chaque équipe, puis `wgd cleanup-legacy <id> --remote --apply`

# wagudesk — Backlog fonctionnel et spécifications MVP

Ajouté le 2026-12-12. Le suivi (ce qui existe déjà, ce qui est fait) est
dans TODO.md, section « Backlog ».

Ce backlog reprend les 24 écarts relevés dans le comparatif avec ZeroClaw, OpenClaw et Hermes Agent. Un écart peut être une fonction absente ou une extension d’une fonction déjà disponible. Ce n’est ni un audit du code de wagudesk ni un engagement de livraison.

**Ordre de priorité :** utilité pour une petite équipe, rapportée à l’effort et à la charge de maintenance.

- **S** : extension d’un flux existant.
- **M** : intégration ou interface dédiée.
- **L** : nouveau service, modèle de permissions ou charge d’exploitation importante.
- Les tailles sont relatives et incluent les permissions, les cas d’échec et les tests. Elles ne sont pas des estimations de délai.

**Règle commune :** une automatisation ne donne jamais plus de droits que l’action manuelle équivalente. Les actions sensibles conservent leur confirmation habituelle, dans wagudesk, sur le contenu exact qui sera exécuté.

## P0 — À faire en premier

### 01. Notifications de tâches

**Effort :** S–M · **Utilité :** très forte · **Références :** OpenClaw, Hermes

- **Objectif :** savoir qu’une tâche est terminée, a échoué ou attend une décision sans rouvrir chaque conversation.
- **MVP :** un centre de notifications dans wagudesk. Chaque notification indique le statut, le titre de la tâche et un lien vers le résultat ou la confirmation. Le propriétaire reçoit les résultats ; seules les personnes habilitées voient les validations qui leur sont destinées.
- **Acceptation :** une tâche qui échoue produit une notification lisible ; un même changement d’état signalé deux fois ne crée pas de doublon ; un clic ouvre la bonne tâche sans donner accès à une personne non autorisée.
- **Hors MVP :** notifications push, Slack, Telegram et règles de routage personnalisées.

### 02. Interface de gestion des tâches planifiées

**Effort :** M · **Utilité :** forte · **Références :** OpenClaw, ZeroClaw

- **Objectif :** gérer les tâches récurrentes sans éditer le fichier de configuration ni repasser par le chat.
- **MVP :** lister les tâches personnelles et d’équipe ; afficher le propriétaire, la prochaine exécution et les derniers résultats ; modifier l’horaire ; suspendre, réactiver ou lancer maintenant.
- **Acceptation :** suspendre une tâche empêche son prochain lancement sans effacer son historique ni interrompre un passage déjà lancé. Un lancement manuel ne change pas l’horaire récurrent et ne crée pas de deuxième passage si un est déjà en cours. L’interface indique qu’un passage consomme du crédit IA.

### 03. Suggestion de skill après une tâche réussie

**Effort :** S–M · **Utilité :** forte · **Référence :** Hermes

- **Objectif :** retenir une méthode réutilisable sans transformer chaque conversation en documentation.
- **MVP :** après une tâche réussie qui semble répétable, proposer une fiche avec les conditions de départ, les étapes, les contrôles et les cas où s’arrêter. La personne peut modifier, ignorer ou enregistrer la proposition pour elle-même, ou la proposer à l’équipe.
- **Acceptation :** aucune écriture sans décision explicite depuis cette interface. La suggestion ne reprend ni secrets ni données client inutiles. Si un skill similaire existe, proposer sa mise à jour plutôt qu’un doublon. Le partage suit le circuit de validation existant.
- **Réalisé (2026-12-12), choix retenus :**
  - **Qui décide qu’une tâche « semble répétable » :** le modèle, dans la même réponse. En fin de tâche réussie, en plusieurs étapes, qui reviendra et qu’aucun skill ne couvre, il appelle l’outil `skill_suggest` (serveur `agent`, `agent/src/suggest.rs`) avec les quatre parties (quand l’utiliser, étapes, contrôles, quand s’arrêter). Pas d’appel modèle en plus après la tâche, pas d’analyse automatique des fils.
  - **Coût en crédit :** environ 150 tokens d’entrée par appel du modèle (la description de l’outil et une phrase du mode d’emploi de la mémoire, en cache la plupart du temps) ; quand il propose, l’appel d’outil (quelques centaines de tokens de sortie) et un tour de modèle de plus pour finir la réponse (le contexte du fil en entrée). Rien quand il ne propose pas.
  - **Rien n’est écrit par l’outil :** la proposition est rangée en base (`wgd_agent.skill_suggestions`, partie avec son fil) et montrée dans le fil en carte « Skill proposé » (sous le compte rendu pour une tâche de fond). Seul le clic de la personne écrit : « Enregistrer pour moi » (sa mémoire, `main`), « Enregistrer pour l’équipe » (une admin : `main` de l’équipe) ou « Proposer à l’équipe » (un membre : sa proposition `wagu/memoire-<login>`, qu’une admin accepte dans « Mémoire », comme `memory_write`), « Modifier » (le texte entier, avant d’enregistrer), « Ignorer ». Le clic sur le texte montré vaut la confirmation : pas de deuxième question du gate. Une décision ne se prend qu’une fois ; la carte reste dans son état après rechargement.
  - **Secrets et données client :** refusés par l’outil (le filtre de secrets de la mémoire, une adresse e-mail, un numéro de téléphone) avec la consigne de rendre le skill général ; le texte modifié par la personne passe encore le filtre de secrets.
  - **Skill similaire :** même nom ou dossier, ou mêmes mots dans le nom (≥ 2/3), ou la moitié des mots du nom et de la description, parmi les skills de la personne, de l’équipe et les communs : l’outil refuse le doublon et demande au modèle de lire ce skill puis de proposer sa mise à jour (`update`, le skill entier amélioré). La carte dit « Mise à jour d’un skill existant » et montre la version actuelle. Si le fichier a changé entre la proposition et le clic, l’enregistrement est refusé (rien n’est écrasé).
  - **Pas de répétition :** une seule proposition ouverte par skill et par personne ; une proposition ignorée n’est pas refaite pendant 30 jours. Un sous-agent ne propose pas (son parent voit la tâche entière).
  - **Pas de notification** à part : la carte est dans le fil, que la notification de fin de tâche ouvre déjà.

### 04. Déclencheurs sur événement métier

**Effort :** M–L · **Utilité :** très forte · **Références :** OpenClaw, ZeroClaw

- **Objectif :** lancer un travail au bon moment sans demander à l’équipe de surveiller ses outils.
- **MVP :** un seul événement : facture Dolibarr arrivée à échéance avec un reste à payer. Le planificateur existant peut détecter l’événement. Wagudesk prépare un brouillon de relance dans une boîte configurée et notifie la personne responsable.
- **Acceptation :** une facture déjà réglée ou annulée ne déclenche rien ; une facture détectée plusieurs fois ne produit qu’un brouillon pour ce premier rappel ; si elle est réglée avant la préparation, le brouillon n’est pas créé. Aucun envoi automatique. Si la boîte ou le destinataire manque, la tâche signale le blocage plutôt que de deviner.
- **Hors MVP :** déclencheurs sur nouveau mail, webhooks génériques et relances multiples.

**Fait (2026-12-12), choix et coût.**
- **Sur le planificateur existant** : une tâche `tasks/<nom>.md` (de l'équipe ou personnelle) avec `event: facture-echue` dans son en-tête. Son `schedule` dit quand vérifier (par exemple `0 8 * * 1-5`), `owner` est la personne responsable : la vérification tourne avec ses droits (son jeton pour mcp-compta et mcp-mail, jamais plus que l'action manuelle) et c'est elle qui est notifiée. `mailbox:` nomme la boîte des brouillons (un identifiant de `mail_accounts`), `subject:` l'objet (facultatif). Le corps de la tâche est le texte du brouillon, avec `{client}`, `{facture}`, `{montant}`, `{reste}`, `{echeance}`, `{jours}`. Aucune autre configuration : l'équipe règle cela là où elle règle déjà ses tâches (mémoire, page « Planifiées », « Lancer maintenant »).
- **Sans le modèle** : wgd-agent fait la vérification lui-même (`agent/src/dunning.rs`) et remplit un modèle de texte. Coût en crédit : **zéro** par passage. Les montants et les dates sont recopiés exactement. Le brouillon est de toute façon relu par la personne avant l'envoi. Un modèle n'apporterait qu'un risque (chiffres changés) et un coût à chaque passage.
- **Détection** : un outil en lecture seule ajouté à mcp-compta, `compta_overdue_invoices` (JSON). Il donne les factures validées, échues avant aujourd'hui, avec un reste à payer, ainsi que l'adresse du client. Les factures réglées, annulées et brouillons n'y figurent jamais. Avec `id`, il ne donne que cette facture, si elle l'est toujours.
- **Un seul brouillon par facture et par rappel** : registre `wgd_agent.reminders`, clé `(facture, rappel)`. La ligne est prise avant le brouillon, la facture relue juste avant (réglée ou annulée entre-temps : `settled`, pas de brouillon), puis `mail_draft`, puis `drafted`. Un brouillon refusé par le serveur libère la ligne pour le prochain passage. Un brouillon au résultat inconnu (coupure, délai dépassé, redémarrage) devient `uncertain` : signalé, jamais refait à l'aveugle.
- **Blocages signalés, jamais devinés** : sans `mailbox:`, avec une boîte que la personne ne peut pas utiliser ou avec la comptabilité ou la messagerie injoignables, le passage s'arrête en `failed` avec la raison, notifiée. Un client sans adresse e-mail dans Dolibarr est signalé et repris au passage suivant, une fois la fiche complétée. On ne cherche pas l'adresse ailleurs.
- Un passage qui ne trouve rien de neuf finit sans notification. Le compte rendu reste dans le fil de la tâche.
- **Pour l'allumer dans une équipe** : les modules compta (Dolibarr branché) et mail (une boîte avec un dossier Brouillons, utilisable par la personne responsable), mcp-compta redéployé avec le nouvel outil, puis une tâche `event: facture-echue` dans la mémoire de l'équipe. Reste à faire un essai sur un vrai Dolibarr (dates d'échéance, adresses des tiers) après le déploiement.

### 05. Planification ponctuelle et fuseau horaire

**Effort :** S–M · **Utilité :** moyenne à forte · **Référence :** OpenClaw

- **Objectif :** accepter « vendredi à 9 h » sans obliger la personne à convertir l’heure en UTC.
- **MVP :** ajouter les exécutions uniques et le choix d’un fuseau nommé, par exemple `Europe/Zurich`. Afficher la date et l’heure locales avant d’enregistrer. Appliquer le fuseau choisi aux nouveaux horaires récurrents également.
- **Acceptation :** une tâche ponctuelle ne s’exécute qu’une fois et reste visible dans l’historique. Une tâche à 9 h heure suisse reste à 9 h après un changement d’heure. Une heure ambiguë ou inexistante ne doit pas être interprétée silencieusement. Les tâches existantes gardent leur horaire tant qu’elles ne sont pas modifiées.

## P1 — Fort potentiel après validation terrain

### 06. Procédures en plusieurs étapes, avec pause et reprise

**Effort :** L · **Utilité :** très forte · **Référence :** ZeroClaw

- **Objectif :** reprendre une procédure exactement là où elle attend une décision, même si le chat a été fermé.
- **MVP :** un modèle métier fixe, par exemple vérifier une facture → préparer un mail → demander l’autorisation d’envoi → envoyer et consigner le résultat. Enregistrer l’état de chaque étape ainsi que les données soumises à validation.
- **Acceptation :** un redémarrage ne perd pas l’étape en attente. Un refus arrête la procédure sans envoi. Si le message change, l’ancienne confirmation ne vaut plus. Si le résultat d’un envoi est incertain, la procédure signale le doute au lieu de réessayer aveuglément.
- **Hors MVP :** éditeur visuel de procédures et exécution de scripts arbitraires.

**Fait (2026-12-19, branche feat/issue-8-procedures), choix.**
- **Le modèle fixe** : « relance d'une facture », en cinq étapes : vérifier la facture (Dolibarr, avec les droits de la personne), préparer le mail (le modèle de texte rempli avec les chiffres exacts, comme en 04, puis l'aperçu de mcp-mail qui donne son code), demander l'autorisation d'envoi, envoyer, consigner le résultat. Code : `agent/src/procedure.rs`.
- **Fait avec ce qui existe, pas à côté** : la procédure a son fil (type `procedure`), chaque passage est un run comme une tâche (« Activité », notifications) ; l'autorisation est une confirmation comme les autres (la carte habituelle, la même route) ; l'envoi est dans le journal des actions sensibles (« Envoi d'un mail », « procédure de relance, facture … »). Le modèle ne tourne jamais dans le fil : wgd-agent fait les étapes lui-même, sans crédit. L'état de chaque étape et le message soumis à validation sont dans `wgd_agent.procedures`.
- **Lancement** : l'assistant appelle l'outil `procedure_start` (facture par sa référence ou son numéro, boîte d'envoi, objet et texte facultatifs avec `{client}`, `{facture}`, `{reste}`…). La conversation montre un lien vers la procédure ; la procédure a sa page (son fil) avec ses étapes en haut, sans zone de saisie : elle ne se poursuit pas par écrit.
- **Redémarrage** : une procédure qui attend l'accord attend toujours (même confirmation) ; coupée avant l'envoi, elle reprend depuis la vérification (rien n'est parti) ; coupée pendant l'envoi, elle passe en « résultat incertain ».
- **Refus** : la procédure s'arrête, rien n'est envoyé, le refus est au journal.
- **Confirmation liée au contenu exact** : l'accord vaut pour une empreinte du message (boîte, destinataire, objet, texte) et des chiffres de la facture, plus le code de mcp-mail. La personne modifie le message (« Modifier le message ») : l'ancienne confirmation est fermée (y répondre : 404 ; au journal : refusée, « message modifié »), une nouvelle est demandée. La facture est relue juste avant l'envoi : réglée entre-temps, arrêt sans envoi ; chiffres changés, pas d'envoi, message refait, nouvelle confirmation.
- **Envoi incertain** : pas de réponse sûre du serveur de mail (coupure, délai dépassé, réponse non reconnue, redémarrage pendant l'envoi) : « résultat incertain », dit dans le fil et la notification (vérifier le dossier « Envoyés »), « résultat inconnu » au journal, jamais retenté.
- **Choix par défaut, à confirmer** : éteint par défaut ; allumé par équipe avec `[modules] procedures = true` dans customer.toml (exige `mail` et `compta` ; wgd-cp écrit `"procedures": true` dans tools.json). Seule la personne qui a lancé la procédure (elle tourne en son nom) peut autoriser ou modifier le message. La procédure ne se partage pas.
- **Hors MVP** : d'autres procédures que la relance, un lancement depuis une page (sans l'assistant) ou depuis une tâche `event: facture-echue`, l'arrêt d'une procédure en attente autrement que par « Refuser », éditeur visuel et scripts arbitraires.
- **Reste** : un essai réel (vrai Dolibarr, vraie boîte qui envoie) une fois déployé, et allumer le module pour une équipe.

### 07. Messagerie bidirectionnelle

**Effort :** M par canal · **Utilité :** forte si le canal est déjà utilisé · **Références :** OpenClaw, Hermes, ZeroClaw

- **Objectif :** consulter un résultat ou demander un brouillon depuis la messagerie du quotidien.
- **MVP :** un canal pilote, Slack ou Telegram selon les équipes intéressées. Associer explicitement l’identité externe au compte wagudesk. Autoriser en message privé quelques cas simples : statut d’une tâche, lien vers un résultat, préparation d’un brouillon.
- **Acceptation :** un compte non lié ou révoqué ne peut ni lancer ni consulter une tâche. La réponse externe ne révèle pas de données sensibles par défaut. Une action sensible ouvre la confirmation dans wagudesk plutôt que de s’exécuter depuis la messagerie.

**Fait (2026-12-19, branche feat/issue-9-telegram) : Telegram, canal pilote.**
- **Module d’équipe, éteint par défaut** : `customer.toml [modules] telegram` (page superadmin ou `wgd team set --module telegram=on`), puis le jeton du bot comme les autres secrets d’équipe (`wgd team-secret <id> set telegram`, ou « Secrets » sur la page d’équipe). wgd ne donne le jeton à l’agent qu’avec le module allumé ; sans jeton, rien (la page ne montre rien). Le jeton ne va qu’à Telegram : jamais dans les journaux, jamais dans le contexte du modèle.
- **Réseau : long polling** (`getUpdates`), seulement des requêtes sortantes. Un webhook demanderait une adresse publique qui passe à côté de la connexion wgd-auth (la passerelle Caddy authentifie toutes les requêtes) ; le polling n’ouvre rien et marche aussi en local. Limite : un bot par équipe (Telegram ne sert `getUpdates` qu’à un lecteur).
- **Lier** : dans Activité → Notifications → « Telegram », « Lier un compte » donne un code à usage unique (12 caractères, 10 minutes, gardé haché) et le lien `t.me/<bot>?start=<code>` ; la personne envoie `/start <code>` au bot. Jamais par le seul identifiant Telegram. 5 codes faux par compte Telegram et par 10 minutes, puis refus. Un compte Telegram par membre et inversement. Délier : sur la page (le bot le dit) ou `/delier` ; un membre retiré de l’équipe perd son lien.
- **Non lié ou révoqué** : le bot dit comment lier, rien d’autre ; aucune tâche lancée ni lue.
- **Lié, en message privé seulement** (les groupes sont ignorés) : un message part dans sa conversation « Telegram » (un fil à elle, visible sur la page), avec **ses** accès, comme si elle l’écrivait sur la page. `/taches` : ses dernières tâches (état, titre, lien) ; `/nouveau` : une nouvelle conversation.
- **Réponse** : par défaut un lien vers la conversation, pas le texte (**choix par défaut, à confirmer**) ; le texte de la réponse seulement si elle coche « Le texte des réponses » (jamais les résultats d’outils, coupé à 3500 caractères avec le lien).
- **Actions sensibles** : jamais confirmées depuis Telegram (**choix par défaut, à confirmer**) : le bot envoie le lien pour confirmer ou refuser dans wagudesk ; un « oui » écrit dans Telegram ne confirme ni ne refuse rien. La confirmation reste journalisée comme sur la page (10).
- **Notifications** : celles de la page (notify.rs) arrivent aussi dans Telegram, comme une notification Web Push : état, titre, lien, jamais le contenu. Allumées en liant le compte, à couper sur la page (**choix par défaut, à confirmer**).
- **Hors MVP** : Slack et d’autres canaux ; images, fichiers et messages vocaux ; confirmer une action depuis Telegram ; le lien et la déliaison dans le journal des actions sensibles (ils sont dans les journaux du serveur) ; un bot partagé entre équipes.
- **Reste** : créer le bot (BotFather), allumer le module pour une équipe pilote et poser le jeton ; un essai réel sur téléphone.

### 08. Recherche plein texte des conversations

**Effort :** M · **Utilité :** forte · **Référence :** Hermes

- **Objectif :** retrouver une décision ou une instruction même si elle n’apparaît ni dans le titre ni dans le résumé.
- **MVP :** indexer le texte des messages accessibles, prendre en charge les mots et expressions exactes, afficher les extraits et ouvrir directement le message trouvé. L’assistant peut s’appuyer sur ces extraits en citant le fil d’origine.
- **Acceptation :** une phrase présente seulement dans le corps d’un ancien message est retrouvable. Une conversation supprimée ou dont l’accès est révoqué ne ressort plus, pas même sous forme d’extrait.

**Fait (2026-12-12, branche feat/08-search), choix.**
- **Ce qui est indexé** : le texte que la personne voit, celui de ses messages et des réponses de l’assistant. Les appels d’outils, leurs résultats (mails, pages, comptabilité…), les réflexions et les messages internes ne le sont pas. Postgres seul, sans service de plus : une colonne générée `messages.doc` (tsvector français, accents et casse enlevés par `wgd_agent.fold`, comme `task_history`) et son index GIN `messages_fts`, posés au démarrage comme le reste du schéma. Les messages existants sont indexés à la mise à jour.
- **Recherche** : des mots (tous présents), une « expression exacte » entre guillemets (dans l’ordre), `-mot` pour exclure ; meilleurs résultats d’abord, trois messages au plus par fil. Extrait : `ts_headline` de Postgres, ramené sur le texte d’origine (accents et majuscules tels qu’écrits), mots trouvés marqués.
- **Accès** : seulement les fils dont la personne est propriétaire, et ceux qu’on lui a partagés tant qu’ils le sont (09), rien d’autre, pas même un extrait. Un fil supprimé emporte ses messages et leur index (`on delete cascade`) ; ceux d’un membre parti partent avec la purge. Les passages d’une tâche d’équipe qu’une admin peut ouvrir en lecture n’entrent pas dans sa recherche.
- **Page** : un champ « Rechercher dans les messages » en haut de la liste des conversations. Les résultats prennent sa place (titre du fil, date, qui parle, extrait) ; Échap efface. Un clic ouvre le fil sur le message (`/t/<fil>?m=<message>`), centré et marqué un instant ; le déroulé d’une tâche de fond se déplie s’il le cachait.
- **Assistant** : l’outil `conversation_search` (serveur `agent`, lecture, sans confirmation) donne les extraits avec le titre, la date et l’identifiant du fil, à citer ; le fil qui demande est laissé de côté. `task_history` avec `thread` lit ensuite le fil entier.

### 09. Sessions collaboratives

**Effort :** M–L · **Utilité :** forte en équipe · **Référence :** OpenClaw

- **Objectif :** passer la main à un collègue sans recopier tout le contexte.
- **MVP :** inviter un membre de l’équipe dans une conversation sélectionnée, avec un droit « lire » ou « participer » ; attribuer le suivi ; identifier l’auteur des interventions. Avant le partage, indiquer que le fil et les résultats d’outils qu’il contient seront visibles.
- **Acceptation :** la personne invitée ne voit aucun autre fil privé. Participer ne donne pas les droits du créateur. Révoquer l’invitation retire l’accès au fil et à ses résultats, y compris depuis la recherche.

**Fait (2026-12-12, branche feat/09-share), choix.**
- **Où** : `agent/src/share.rs`, table `wgd_agent.shares` (fil, membre, droit `read` ou `write`, qui a partagé), `threads.follow` (le suivi), `messages.author` (qui a écrit). Seules les conversations (`kind = chat`) se partagent : pas une tâche planifiée, de fond ou un sous-agent (second lot : les tâches aussi, pas un sous-agent seul, ci-dessous). Seule la personne qui a créé le fil partage, change un droit, retire une invitation, confie le suivi ; une invitée peut « Quitter la conversation ».
- **Avant de partager** : le panneau Infos › « Partage » (ou l’icône « Partager » en haut) ; « Inviter » affiche d’abord l’avertissement (toute la conversation, y compris les résultats d’outils : mails, pages, comptabilité… ; en participant, l’assistant agira avec ses accès à elle). Le serveur refuse une nouvelle invitation sans `acknowledged: true` (422).
- **Droits** : « lire » donne le fil, ses messages et résultats d’outils, ses fichiers, son flux en direct ; « participer » y ajoute écrire. Ni l’un ni l’autre ne donne ceux du créateur : pas de suppression, de partage, de suivi, de fichiers joints (ils vivent chez le créateur ; second lot : une participante en joint), pas de sous-agent lancé depuis ce fil. Une personne non invitée reçoit 404 partout (l’existence du fil n’est pas dite) ; une invitée qui n’a pas le droit, 403.
- **Avec quels accès l’assistant agit (choix de sécurité)** : une réponse demandée par une participante tourne **en son nom** : ses outils et son jeton MCP, sa mémoire personnelle et celle de l’équipe, jamais la mémoire ni les accès du créateur. Personne ne gagne un droit qu’il n’a pas déjà. Ce qu’elle obtient reste dans le fil, visible des personnes de la conversation (la page le lui dit).
- **Confirmations** : une confirmation attend la personne dont la réponse l’a demandée (l’action s’exécutera avec ses droits) et elle seule : ni la participante pour une action du créateur, ni le créateur pour celle d’une participante. Une participante ne peut pas non plus refuser celle du créateur en écrivant (409) ; le créateur garde ce moyen (écrire refuse, comme avant). Chacun n’arrête que sa propre réponse en cours, le créateur toutes. Une réponse en cours ne reçoit de message (« envoyer maintenant ») que de la personne pour qui elle tourne.
- **Auteur** : chaque message porte son auteur (`author`), affiché au-dessus des messages dès que le fil est partagé ; les messages d’avant le partage sont ceux du créateur.
- **Suivi** : le créateur le confie à lui-même ou à une invitée ; la personne qui suit (sinon le créateur) est prévenue de la fin d’une réponse demandée par quelqu’un d’autre (pas d’une confirmation qui ne lui revient pas). Une invitation et un suivi confiés sont aussi notifiés (sur l’appareil aussi, quel que soit le choix des états).
- **Recherche (08)** : la recherche de la page et `conversation_search` lisent aussi les fils partagés avec la personne, tant qu’ils le sont (« Partagé par … ») ; `task_history` avec `thread` lit un fil partagé. Rien du fil après révocation.
- **Journal (10)** : le demandeur est la personne pour qui la réponse tournait (une participante, donc) ; l’approbateur, celle qui a répondu. Le créateur voit dans son journal les actions faites dans ses fils ; une invitée, celles faites dans le fil tant qu’il lui est partagé ; le lien vers la conversation est donné à qui peut l’ouvrir.
- **Activité** : une confirmation d’une participante est dans ses « Tâches », pas dans celles du créateur.
- **Révoquer** (ou quitter, ou être retiré de l’équipe : vérifié toutes les 5 s) : l’accès, le suivi et ses notifications du fil partent ; son flux ouvert du fil se ferme ; sa réponse en cours s’arrête ; une confirmation qui l’attendait est refusée (journal : « accès retiré »). Ce qu’elle a écrit reste, avec son nom. Un membre qui revient dans l’équipe ne retrouve pas ses invitations.

**Second lot (2026-12-12, branche feat/09-share-2), choix.** Décidé par l’utilisateur : les tâches planifiées et de fond se partagent aussi ; une participante joint des fichiers. Inchangé : le créateur ne répond pas aux confirmations d’une participante ; la personne qui suit ne reprend pas les fils d’un créateur parti.
- **Ce qui se partage** : une conversation ; un passage de tâche (planifiée ou de fond), seul, comme une conversation (panneau Infos › « Partage ») ; une **tâche planifiée entière**, depuis sa page (encadré « Partage ») : ses instructions, sa page et tous ses passages, passés et à venir, qui ont tourné au nom de sa propriétaire au moment du partage (table `wgd_agent.task_shares` : tâche, `owner` dont les passages sont ouverts, `shared_by` qui a invité, membre, droit). Un partage n’ouvre jamais que des fils de cette propriétaire : si la tâche d’équipe change de propriétaire, les passages de l’autre ne sont pas ouverts (un nouveau partage, fait après, ouvre ceux de la nouvelle, pas ceux de l’ancienne).
- **Qui partage une tâche** : la personne au nom de qui elle tourne (`owner:` pour celle de l’équipe, la personne pour la sienne) ; pour une tâche d’équipe, une admin aussi, en son nom (suite, ci-dessous) ; jamais une autre membre (403), jamais une admin pour la tâche personnelle d’une membre (404). Avertissement d’abord : instructions, passages et résultats d’outils deviennent visibles (`acknowledged: true`, sinon 422).
- **La tâche tourne toujours en son nom** : ses droits, sa mémoire ; ses confirmations l’attendent, elle seule. Une participante écrit dans un passage : sa réponse tourne en son nom à elle (ses outils, sa mémoire), ses confirmations l’attendent elle. Personne ne gagne un droit.
- **L’invitée** : la tâche dans ses « Planifiées » (« partagée par … »), sa page (`?of=<membre>` pour la tâche personnelle d’un autre : 404 sans partage) en lecture : ni lancer, ni couper, ni modifier ; ses passages liés ; « Quitter la tâche ». Prévenue par une notification sur le dernier passage (s’il y en a un ; une notification pointe un fil). Les passages ouverts par la tâche ne sont pas dans « Partagées avec vous » (une tâche quotidienne l’inonderait) : on les trouve depuis la page, la recherche, les notifications.
- **Sous-agents** : jamais partagés seuls (422). Qui peut ouvrir le fil qui les a lancés (conversation ou passage, partagé) les lit, **en lecture seule** quel que soit son droit sur le parent, et les perd avec lui.
- **Une seule règle d’accès** : la vue `wgd_agent.shared_access` (partage du fil, de sa tâche, de son parent ; `via` : share, task, parent) est lue partout : fil, flux, fichiers, recherche (08) et `conversation_search`, journal (10), « Tâches », notifications. Le droit le plus fort l’emporte (un fil partagé en lecture et sa tâche en participation : participer).
- **Retirer** (ou quitter, ou quitter l’équipe) : pour chaque fil qu’elle ne peut plus ouvrir, ce qui valait pour une conversation (flux fermé, notifications et suivi retirés, recherche) ; si elle ne peut plus qu’y lire, sa réponse en cours s’arrête et sa confirmation est refusée. Un fil encore ouvert par un autre partage reste ouvert. Un passage ouvert par la tâche se quitte depuis la page de la tâche (422 sur le fil).
- **Fichiers d’une participante** : « participer » permet de joindre des fichiers (« lire » : 403, télécharger seulement). Ils vont dans le dossier du fil (celui du créateur : un seul dossier par fil, supprimé avec lui), avec leur auteur (`wgd_agent.thread_files`, affiché dans le panneau). Mêmes limites (20 Mo par fichier, 8 par message ; il n’y a pas de quota par personne). La réponse de la participante les lit (note au modèle, `vm_put` par `files::resolve`, qui accepte les fichiers d’un fil que la personne peut ouvrir ; `image_read` lit le volume), celle du créateur aussi. Les images envoyées par une participante à un modèle sans vision vont aussi dans le dossier du fil.

**Suite (2026-12-12, branche feat/09-admin-share), choix.** Décidé par l’utilisateur : une admin peut partager une tâche d’équipe au nom de sa propriétaire (avant : 403).
- **Ce qu’elle partage** : les passages de la propriétaire actuelle (`owner:`), jamais les fils de l’admin elle-même. La ligne de `task_shares` garde les deux : `owner` (dont les passages sont ouverts, fixé au partage ; la vue `shared_access` joint dessus) et `shared_by` (qui a invité, pour l’affichage). Une invitation par (tâche, propriétaire, membre) : si la propriétaire puis une admin invitent la même personne, c’est la même ligne (le droit change, qui a invité reste).
- **Mêmes règles** : avertissement (`acknowledged: true`), lire ou participer ; pas la propriétaire elle-même ni l’admin qui partage (422) ; refusé si la propriétaire n’est plus membre (422). La tâche tourne toujours au nom de la propriétaire, ses confirmations l’attendent.
- **La propriétaire** voit sur la page les invitations faites par une admin (« · par Ana Lopes ») et peut les retirer ; l’admin aussi (et toute admin). Une autre membre : 403.
- **Notifications** : l’invitée, comme avant (« Ana Lopes vous a partagé la tâche « … » (ses passages au nom de Léa) : lire ») ; la propriétaire, quand une admin partage ou retire (statut `share_admin`, « Partage géré par une admin »), sur son dernier passage. Pas de ligne au journal (10) : un partage n’y est pas, ni avant.
- **Changement de propriétaire** : l’invitation faite pour l’ancienne n’ouvre pas les passages de la nouvelle ; l’invitée peut toujours « Quitter la tâche ». Un partage fait après ouvre les passages de la nouvelle seulement.
- **Invitations aux passages d’une ancienne propriétaire (2026-12-13, branche feat/09-share-owners, décidé : « Oui, lister et retirer »)** : elles ouvrent toujours ses anciens passages ; sur la page d’une tâche d’équipe, une admin les voit toutes, groupées par propriétaire (« Passages au nom de Léa », « ancien propriétaire », `sharing.past`), et peut retirer chacune (`DELETE /api/v1/schedules/shares` avec `owner`) ; l’ancienne propriétaire, si elle est encore membre, voit et retire celles de ses passages (c’est elle qui les a partagés) ; la nouvelle propriétaire ne les voit pas (elles n’ouvrent pas ses passages à elle) ; une autre membre : 403. Le retrait règle l’accès comme tout retrait (`share::settle`) : l’invitée perd ces passages (404), garde ceux qu’un autre partage lui ouvre ; l’ancienne propriétaire est prévenue quand une admin retire (`share_admin`).
- **Page** : l’encadré « Partage » s’affiche pour une admin sur une tâche d’équipe (`sharing.on_behalf` : « en admin, vous partagez les passages au nom de … ») ; l’avertissement dit que la tâche tourne au nom de la propriétaire.

### 10. Journal transversal des actions sensibles

**Effort :** M–L · **Utilité :** forte · **Référence :** ZeroClaw

- **Objectif :** répondre au même endroit à « qui a demandé, qui a approuvé et qu’est-ce qui s’est passé ? ».
- **MVP :** journal filtrable pour les publications du site, envois de mail, changements DNS et écritures comptables. Consigner date, demandeur, approbateur, type d’action, cible, résultat et référence à l’objet concerné. Masquer les données inutiles au suivi.
- **Acceptation :** les états « refusé », « exécuté », « échoué » et « résultat inconnu » sont distincts. Une action qui échoue après approbation n’apparaît pas comme réussie. Le journal ne contient ni secrets ni corps de mail complet par défaut.
- **Suites (décidées le 2026-12-12, codées sur `feat/10-journal-2`) :**
  - **Brouillons de mail** : consignés aussi, « Brouillon de mail », sans confirmation (un brouillon n’envoie rien), « exécuté » une fois enregistré ; même masquage (destinataires, objet, boîte, jamais le corps). Les brouillons de relance de la 04 (faits sans le modèle) y sont, « Brouillon de relance », demandés par la personne responsable de la tâche, la facture en référence ; un brouillon peut-être enregistré est « résultat inconnu ».
  - **Export CSV** : bouton « Exporter (CSV) » sur la page, `GET /api/v1/journal.csv` avec les mêmes filtres et les mêmes droits ; en-têtes en français, `;`, UTF-8 avec BOM ; cellules échappées, et une cellule commençant par `=`, `+`, `-` ou `@` précédée d’une apostrophe (pas de formule exécutée par le tableur).
  - **Ce qui concerne un membre** : ce qu’elle a demandé ou approuvé ; ce qui a été fait dans ses fils (conversations, tâches, sous-agents) ; dans un fil partagé avec elle (lecture ou participation), tant qu’il l’est ; par une tâche planifiée d’équipe dont elle est responsable aujourd’hui (`owner:`), tous ses passages compris. Jamais les actions privées d’un autre membre (ses conversations non partagées, ses propres tâches).
  - **Conservation** : 365 jours, inchangé.

### 11. Connecteurs administrables, dont MCP

**Effort :** L · **Utilité :** forte à terme · **Références :** Hermes, ZeroClaw

- **Objectif :** ajouter des outils tiers sans développer une intégration sur mesure à chaque fois. MCP est un standard pour présenter des outils à un assistant.
- **MVP :** catalogue restreint de connecteurs approuvés ; activation par un admin ; permissions et données accessibles affichées ; premier connecteur en lecture seule. Les identifiants restent hors du contexte du modèle.
- **Acceptation :** un outil non approuvé n’est jamais exposé à l’assistant. Révoquer un connecteur empêche les nouveaux appels. Une panne du connecteur produit un statut clair et ne bloque pas les opérations sans rapport.
- **Hors MVP :** installation libre de serveurs MCP et connecteurs tiers en écriture.

**Fait (2026-12-13, branche `feat/11-connectors`), choix.** Détail : docs/PROJECT.md §4 « Connectors », agent/src/connectors.rs.
- **Catalogue** : `agent/connectors.toml`, dans le dépôt et compilé dans l'agent (`AGENT_CONNECTORS` le remplace pour les tests). Une entrée : serveur MCP distant (HTTP « streamable »), ce qu'il permet, les données qui partent chez lui, la **liste des outils approuvés**, un identifiant facultatif. Vérifié au chargement : lecture seule seulement (`access = "read"`), pas le nom d'un serveur de la pile, aucun outil qui porte le nom d'une règle de confirmation ou du journal (`mail_send`…). **Premier connecteur : DeepWiki** (documentation des dépôts GitHub publics, sans identifiant), à confirmer par l'utilisateur. Ajouter un connecteur : une entrée `[[connector]]`, `cargo test -p wgd-agent connectors`, une release ; rien n'est actif tant qu'une admin ne l'active pas.
- **Activation par équipe** : page « Connecteurs » (réservée aux admins de l'équipe depuis le 2026-12-13 : lien dans leur barre latérale seulement, 403 pour un membre, dont l'assistant utilise quand même les connecteurs actifs). « Activer… » montre de nouveau ce qu'il lit et envoie, une case à cocher (`acknowledged`), le champ de l'identifiant s'il en faut un (jamais réaffiché) ; le serveur est joint d'abord : refus clair s'il ne répond pas, refuse l'identifiant ou ne propose aucun outil approuvé. Puis « Vérifier », « Changer l'identifiant », « Désactiver ».
- **Jamais un outil non approuvé** : l'agent sert lui-même chaque connecteur actif (`/mcp/connector/<id>`, en boucle locale, avec le bearer du membre) ; il ne liste que les outils approuvés, tels que le serveur distant les a décrits à la dernière vérification ; un outil en plus est ignoré (affiché « ignoré » sur la page) et refusé s'il est appelé quand même.
- **Identifiants hors du contexte du modèle** : chiffrés dans la base de l'agent (ChaCha20-Poly1305, clé tirée de la clé de la passerelle, gopass, ou `AGENT_SECRETS_KEY`), envoyés seulement à l'adresse du catalogue, jamais dans une requête au modèle, un résultat (masqués si le serveur les renvoie), une erreur ou un journal. Désactiver les efface.
- **Révocation** : immédiate (l'appel suivant est refusé, le tour suivant ne propose plus ses outils).
- **Panne** : un appel sans réponse (délai du catalogue, 30 s par défaut), refusé ou en erreur HTTP donne au modèle une erreur claire (« en panne : …, les autres outils marchent ») et l'état « En panne » (pourquoi, depuis quand) sur la page ; le tour continue. Revérifié toutes les 5 minutes et par « Vérifier ». Rien au démarrage n'attend un serveur distant.
- **Journal (10)** : les appels n'y vont pas (ils ne font que lire ; le journal garde ce qui change quelque chose) ; chaque appel est noté dans les logs (connecteur, outil, membre, durée, résultat ; jamais ses arguments). Pas de confirmation par défaut ; une admin peut en ajouter une sur « Confirmations ».
- **Pas fait** : connecteurs en écriture, installation libre, OAuth (un identifiant collé suffit pour le MVP), un connecteur réservé à certains membres.

### 12. Navigateur interactif avec reprise en main

**Effort :** L · **Utilité :** moyenne à forte · **Références :** OpenClaw, Hermes, ZeroClaw

- **Objectif :** consulter un portail sans API quand la simple lecture d’une page publique ne suffit pas.
- **MVP :** navigateur isolé sur un portail pilote autorisé. L’assistant peut naviguer et extraire des informations ; la personne peut prendre la main pour se connecter. La première version ne soumet pas de formulaire métier.
- **Acceptation :** pendant la reprise en main, l’assistant cesse d’agir et n’enregistre pas la saisie des identifiants. Les sessions d’équipes différentes ne partagent ni cookies ni fichiers. La session expire et ses données sont supprimées selon une règle affichée.

**Fait (2026-12-19, branche `feat/issue-14-browser`), choix.** Détail : docs/PROJECT.md §4 « Interactive browser », agent/src/browser.rs, ui/src/lib/BrowserCard.svelte.
- **Architecture (choix par défaut, à confirmer)** : un navigateur **sans JavaScript** dans wgd-agent, pas un Chromium. Une page est lue comme `http_fetch` : même politique de sortie que l’espace de code (vm/policy.rs : adresses publiques seulement, chaque redirection revérifiée, adresses fixées pour la connexion), avec en plus un pot de cookies à elle ; elle devient du texte avec ses liens numérotés (`[#n]`) et ses formulaires. Pourquoi :
  - **mémoire** : quelques centaines de Kio par session, aucun processus en plus ; au plus 20 sessions par équipe (une page gardée : 200 000 caractères, 1000 liens), soit quelques Mio au pire. Le serveur (3,8 Gio, 1,3 Gio utilisés, partagé par toutes les équipes) garde sa marge ;
  - **sûreté** : rien de nouveau qui exécute le code des sites ; chaque équipe a son propre wgd-agent, donc ses propres cookies, en mémoire seulement : deux équipes ne partagent rien, par construction ;
  - **la VM de l’espace de code n’est pas une option** : Alpine sur un processeur émulé dans le navigateur (ou le vm-runner), un Chromium y serait très lent, et sa sortie réseau passe de toute façon par le WISP de l’agent.
  - **La limite** : un portail qui ne marche qu’avec JavaScript (connexion faite en JavaScript, pages vides sans lui) ne marche pas ici. **Étape suivante si le portail pilote en a besoin** : un Chromium sans tête partagé sur le serveur, un seul service pour toutes les équipes, démarré à la demande, une session à la fois (un contexte isolé par session, effacé à la fin), plafonné à 512 Mio – 1 Gio (`mem_limit`), arrêté après quelques minutes sans usage ; budget : ~1,3 Gio utilisés + 1 Gio au pire = 2,3 Gio sur 3,8 Gio (plus 2 Gio d’échange). Même règles qu’ici (sites autorisés, reprise en main, confirmation, journal), derrière un module à lui.
- **Module** : `browser`, **éteint par défaut** ; allumé par un superadmin (`wgd team <id> set --module browser=on`, ou la page d’équipe « Navigateur ») avec la liste des **sites autorisés** dans customer.toml, à la main : `[browser] sites = ["portail.example.ch", "*.example.ch"]` (`*.` : ses sous-domaines). wgd les passe à l’agent (`AGENT_BROWSER_SITES`) ; sans site : éteint. Tout autre hôte, même par une redirection, est refusé (à l’assistant comme à la personne). **Portail pilote : à choisir par l’utilisateur.**
- **L’assistant** (serveur MCP `browser`, pas pour les sous-agents) : `browser_open` (une adresse ou un lien `[#n]` de la page, GET seulement ; sans argument : relire la page), `browser_handover` (donner la main, avec la raison), `browser_close`. **Aucun outil n’envoie de formulaire** ; il voit les formulaires (noms et libellés des champs), jamais une valeur, ni les champs cachés.
- **Reprise en main** : carte « Navigateur » sous le dernier appel du navigateur de la conversation, avec qui a la main ; « Ouvrir le navigateur » montre la page telle que l’assistant la lit (texte, liens, formulaires). « Prendre la main » (ou `browser_handover`) : **l’assistant s’arrête** (ses appels du navigateur sont refusés tant qu’elle l’a). La personne suit les liens, ouvre une adresse, remplit un formulaire ; avant l’envoi, **« Envoyer ce formulaire à … ? »** avec les champs (mot de passe masqué) ; le serveur refuse un envoi non confirmé. Un formulaire de **paiement** (numéro de carte, code, IBAN) ou d’**envoi de fichier** est refusé. « Rendre la main à l’assistant » le prévient dans la conversation.
- **Identifiants jamais enregistrés** : ce qu’elle tape part au site, et nulle part ailleurs : ni dans les logs, ni en mémoire après l’envoi, ni au modèle, ni au journal (vérifié par les tests : ni dans les requêtes au modèle, ni dans le fil, ni dans le journal). Le journal note l’envoi : « Envoi d’un formulaire (navigateur) », `POST <site> · connexion`, demandé et confirmé par elle, le résultat (statut HTTP).
- **Isolement** : une session par membre **et** par conversation (choix par défaut, à confirmer : se connecter dans une conversation ne connecte pas les autres) ; un autre membre ne voit pas la session et ne peut pas y agir. Aucun fichier : un contenu qui n’est pas du texte n’est ni affiché ni gardé.
- **Expiration (règle affichée)** : « La session se ferme après 30 minutes sans action, et au plus tard 4 heures après son ouverture. Ses cookies et ses pages sont alors effacés : ils ne sont gardés qu’en mémoire, jamais sur disque, et un redémarrage de l’assistant les efface aussi. » Aussi « Fermer la session et l’effacer », et `browser_close`.
- **Hors MVP** : JavaScript (le Chromium partagé ci-dessus) ; formulaires métier envoyés par l’assistant (même confirmés) ; téléchargement de fichiers ; session partagée entre conversations ou membres ; saisie des sites autorisés depuis une page.
- **Reste** : choisir le portail pilote, l’ajouter à `[browser] sites`, allumer le module, et un essai réel (le portail marche-t-il sans JavaScript ?).

### 13. Ouverture et suivi de pull requests externes

**Effort :** M–L · **Utilité :** forte pour les équipes dev, faible sinon · **Référence :** OpenClaw

- **Objectif :** prolonger le travail en branche par une revue externe et rendre les résultats des tests visibles.
- **MVP :** connecter un dépôt GitHub autorisé, montrer les différences et la branche cible, ouvrir une pull request en brouillon après confirmation, puis afficher son lien et l’état des tests.
- **Acceptation :** l’appel ne pousse pas directement sur la branche protégée et ne fusionne rien. Répéter l’opération sur la même branche retrouve la pull request existante. Un test en échec est distinct d’un test qui n’a pas encore tourné.

**Fait (2026-12-13, branche feat/13-pull-requests, pas mergé), choix.**
- **Où** : dans l’agent (`agent/src/github.rs`), pas dans mcp-git : la confirmation, le journal et la page y sont déjà. Les branches arrivent déjà sur GitHub par le miroir de mcp-git ; mcp-git dit seulement quels dépôts sont sur GitHub (`/internal/repos` : nom, `propriétaire/dépôt` tiré de l’adresse du miroir, branche principale, branches protégées). L’agent ne pousse rien et n’a aucun appel de fusion.
- **Dépôts autorisés** : la page « Pull requests » (barre latérale, quand l’accès à GitHub est installé) liste les dépôts de l’équipe qui sont sur GitHub ; une admin autorise ou retire chacun (table `wgd_agent.github_repos`, avec le nom GitHub du moment : si le dépôt pointe ensuite ailleurs, il faut l’autoriser à nouveau). Les membres voient la liste.
- **Outils** : `github_pr_status` (lecture : les dépôts autorisés ; la pull request d’une branche et ses tests ; sans pull request, ce que la branche proposerait : base, fichiers, commits) et `github_pr_open` (dépôt, branche, titre, description). Ce dernier **demande toujours** confirmation (fixe, comme la mémoire de l’équipe) et est **journalisé** (« Ouverture d’une pull request », type GitHub).
- **Confirmation** : la carte de confirmation montre un aperçu lu par le serveur, pas les mots du modèle : dépôt, `branche → base`, fichiers modifiés, commits, et la pull request déjà ouverte s’il y en a une. Un refus prévisible (dépôt non autorisé, branche principale) y est dit avant de répondre.
- **Règles** : base = la branche principale du dépôt ; la branche proposée n’est jamais la principale ni une protégée, et doit exister. Toujours **en brouillon** ; si GitHub refuse les brouillons (offre du dépôt), c’est un refus, jamais une pull request prête à la place. Rouvrir sur la même branche retrouve celle déjà ouverte (pas de doublon).
- **Tests** : les « check runs » et les statuts du dernier commit, chacun « en attente » (pas commencé), « en cours », « réussi » ou « échoué » (échec, annulé, délai dépassé, action requise, erreur) ; rien du tout : « aucun test ». Ensemble : un échec l’emporte, puis en cours, puis en attente. La carte dans la conversation (lien, brouillon, tests un par un, « Actualiser ») relit GitHub ; elle signale si GitHub n’a pas encore le dernier commit.
- **Jeton** : sur le serveur seulement (`AGENT_GITHUB_TOKEN_FILE`, dans compose `/etc/wgd-agent/github.token`, le dossier agent de l’équipe), relu à chaque appel, envoyé à GitHub seulement, masqué dans tout texte d’erreur, jamais dans une réponse d’outil ni dans le contexte du modèle. Pas de fichier (ou vide) : ni outils ni page ; le fichier est regardé à chaque usage (écrit après le démarrage, la fonction s'allume sans redémarrer ; supprimé, elle s'éteint). L’adresse de l’API se règle (`AGENT_GITHUB_API`) : les tests utilisent un faux GitHub. Droits nécessaires sur les dépôts : Pull requests (lecture et écriture), Checks et Commit statuses (lecture).
- **Jeton posé par wgd-cp (suite du 2026-12-13)** : un jeton d’installation de l’App GitHub de wagudesk, pour les dépôts de l’équipe sur son propre GitHub, avec seulement Pull requests (écriture), Checks, Commit statuses et Metadata (lecture), écrit dans `customers/<id>/agent/github.token` et renouvelé avec celui de mcp-git (`cp/src/gh_app.rs`). Si l’installation n’a pas accepté ces permissions : pas de jeton (la fonction reste éteinte) et wgd-cp dit lesquelles manquent. Équipes sur clés de déploiement : pas de jeton. Ce qu’il faut faire sur GitHub : docs/CONTROL-PLANE.md §11.
- **Hors MVP** : commenter, demander des relecteurs, passer la pull request « prête » ; les dépôts hors de l’équipe.

## P2 — En réserve, à lancer si la demande se confirme

### 14. Modèle par tâche ou sous-agent et fournisseur de secours

**Effort :** M–L · **Utilité :** moyenne · **Références :** Hermes, ZeroClaw

- **Objectif :** adapter le coût et les capacités à la tâche sans changer le modèle de toute l’équipe.
- **MVP :** sur une tâche ou un sous-agent, choisir parmi les modèles autorisés. Permettre à un admin de définir un modèle de secours pour une indisponibilité identifiée. Afficher le modèle réellement utilisé et la consommation.
- **Acceptation :** un modèle non autorisé ne peut pas être sélectionné. Un secours n’est utilisé que s’il respecte les règles d’envoi de données et les limites de crédit de l’équipe. Il ne rejoue pas une écriture dont l’issue est inconnue.

**Fait (2026-12-19, branche feat/issue-16-models), choix.**
- **Modèles autorisés** : la liste de l’opérateur, `[[llm.openrouter.models]]` de wagudesk.toml (la même que `llm_models`), passée à l’agent par wgd (`AGENT_LLM_MODELS`). Une équipe sur son propre point d’accès (`wgd byok set-endpoint`) n’a pas de liste : pas de choix, pas de secours, tout sur son modèle.
- **Par tâche planifiée** : `model: <nom>` dans l’en-tête de `tasks/<nom>.md` (aussi par une fiche tâche, `fields.model`). Un nom hors de la liste est refusé à l’écriture. Un modèle retiré de la liste depuis : la tâche reste, ses passages tournent sur le modèle de l’équipe, c’est dit dans le fil et sur sa page.
- **Par sous-agent** : `model` de `task_start` ; un nom hors de la liste est refusé (avec la liste), rien n’est lancé. La conversation elle-même reste sur le modèle de l’équipe.
- **Crédit** : même point d’accès, même clé que le modèle de l’équipe : la limite de la clé (crédit du mois et crédit en plus) compte tout, comme aujourd’hui. Le modèle choisi part avec ses propres fournisseurs (`providers`, `provider.only`) et son raisonnement, comme le préréglage de wgd-llm pour ce modèle.
- **Secours** : `customer.toml [llm] fallback`, réglé par l’opérateur (`wgd team <id> set --llm-fallback <nom>|none`), un nom de la liste. Essayé une fois quand un tour du modèle échoue avant toute réponse pour une raison passagère (serveur du fournisseur, réseau, trop de demandes), après les reprises du fournisseur. Jamais pour un refus de crédit (402), une clé refusée, un contenu refusé, une requête invalide. Seul le tour du modèle est redemandé : les outils tournent dans leur propre étape, un appel déjà fait n’est pas refait. Le fil le dit (« Le modèle de l’équipe ne répond pas (…) : cette réponse vient du modèle de secours de l’équipe, … »), une note que le modèle ne voit pas.
- **Affichage** : le modèle réellement utilisé (son nom de la liste) avec les jetons et le coût, dans « Tâches » (Activité), sous chaque sous-agent, et par passage sur la page d’une tâche planifiée (avec le modèle choisi en haut).
- **Choix par défaut, à confirmer** : le secours est réglé par l’opérateur (customer.toml), pas encore par une admin de l’équipe depuis le chat ou la page d’équipe ; éteint par défaut (aucun secours sans réglage).
- **Hors MVP** : un modèle par conversation ; régler le secours depuis la page d’équipe (wgd-auth) ou par `llm_use_model` ; un autre fournisseur que celui de l’équipe en secours (une autre clé, d’autres règles d’envoi) ; une limite de coût par tâche ; un menu « modèle » dans l’éditeur de tâche de la page.
- **Reste** : un essai réel sur le serveur (une tâche sur un autre modèle, un secours), après déploiement.

### 15. Catalogue et import de skills ou plugins tiers

**Effort :** M–L · **Utilité :** moyenne · **Références :** OpenClaw, Hermes

- **Objectif :** diffuser des méthodes utiles sans demander à chaque équipe de les réinventer.
- **MVP :** catalogue éditorial de skills métier textuels, avec aperçu, auteur et version. Installer une version précise par le circuit de validation de la mémoire d’équipe.
- **Acceptation :** un skill importé ne gagne aucun droit et ne déclenche aucun appel à son installation. Les mises à jour ne s’appliquent pas silencieusement ; l’équipe peut revenir à la version précédente.
- **Hors MVP :** plugins exécutables tiers. Ils demanderaient une spécification distincte pour l’isolation et les permissions.

**Fait (2026-12-19, branche `feat/issue-17-skills`, pas mergé), choix.** Détail : docs/PROJECT.md §4 « Catalogue of skills », agent/src/skill_catalog.rs.
- **Réglage d’équipe, éteint par défaut** : `customer.toml` `[agent] skills = "catalog"` (le catalogue) ou `"import"` (le catalogue et l’import d’un SKILL.md tiers), passé à l’agent en `AGENT_SKILLS` par wgd-cp. Sans lui : ni page, ni lien, ni route (404). *Choix par défaut, à confirmer* : éteint partout, l’import séparé du catalogue.
- **Catalogue** : `agent/skills.toml`, dans le dépôt et compilé dans l’agent (`AGENT_SKILL_CATALOG` le remplace pour les tests), comme celui des connecteurs. Par skill : identifiant (son dossier `skills/<id>/SKILL.md`), nom, auteur, description, et ses versions de la plus ancienne à la plus récente (numéro, date, ce qui change, le texte entier). Vérifié au chargement et par `cargo test -p wgd-agent skill_catalog` : chaque version passe la même relecture qu’un import. Premier contenu (*à relire par l’utilisateur*) : « Relance d’une facture échue » (1.0.0 et 1.1.0), « Compte rendu de réunion », « Réponse à une réclamation client », auteur wagudesk.
- **Page « Skills »** (barre latérale, tous les membres quand c’est allumé) : chaque skill avec son état pour l’équipe et pour soi (pas installé, version N, « modifiée depuis », un autre skill du même nom), « Version X disponible » quand une plus récente existe. « Lire et installer » : une version choisie, ce qui change, ce qu’il demande, le texte entier (et le texte exact écrit), puis le clic.
- **Circuit de la mémoire d’équipe** : une admin installe pour l’équipe sur `main` (le clic après lecture vaut la décision, comme « Enregistrer pour l’équipe » de la 03) ; un membre fait une proposition (`wagu/memoire-<login>`) qu’une admin accepte dans « Mémoire » ; « Installer pour moi » va dans sa mémoire. Écrit par `save_skill` (mémoire), l’en-tête refait avec `version` et `source: catalogue/<id>`.
- **Aucun droit, aucun appel** : un skill est du texte. L’installation fait un commit, rien d’autre : pas d’appel au modèle, à un outil ni au réseau ; les outils et les confirmations de l’assistant ne changent pas (vérifié par les tests). `allowed-tools` d’un SKILL.md tiers est ignoré (dit à la relecture).
- **Versions** : jamais de mise à jour silencieuse (une version plus récente du catalogue est seulement signalée) ; installer une autre version, plus ancienne comprise (« Revenir à 1.0.0 »), est le même clic. Refusé si le fichier a changé depuis l’affichage de la page (son empreinte) ; un skill du même nom venu d’ailleurs n’est jamais remplacé d’ici. L’historique de « Mémoire » garde chaque version.
- **Import d’un SKILL.md tiers** (`"import"`) : collé ou ouvert depuis un fichier, relu avant d’entrer. Refusé : secret (filtre commun), caractère invisible, commentaire HTML ou balise `<script>`/`<iframe>`…, long bloc codé, consignes dangereuses (remplacer les consignes de l’assistant, contourner une confirmation, chercher des secrets, commande destructrice ou `| sh`), en-tête sans `name` ou `description`. Montré : ce qu’il demande (outils cités, ceux qui demandent confirmation dits comme tels, adresses web, blocs de code), ce qui est laissé de côté (champs d’en-tête autres que name, description, license, version ; scripts et fichiers annexes : seul le texte de SKILL.md entre), à vérifier (adresse e-mail ou téléphone, skill proche). Même circuit que le catalogue (`source: import`) ; il ne remplace qu’un import précédent du même nom.
- **Journal (10)** : pas d’entrée (la mémoire a son propre historique, comme pour la 03) ; chaque installation est dans les logs et son commit dit quoi et quelle version.
- **Hors MVP** : plugins exécutables, scripts et fichiers annexes d’un skill ; import depuis une adresse web ou un dépôt (aucun appel dehors pour l’instant) ; option `wgd team set --skills` (modifier `customer.toml` à la main) ; catalogue réservé à certaines équipes ; une détection des consignes dangereuses plus fine que la liste de mots (elle peut refuser un texte honnête : la personne le corrige et le relit).

### 16. Import depuis un autre assistant

**Effort :** M · **Utilité :** moyenne si l’acquisition passe par des migrations · **Référence :** Hermes

- **Objectif :** garder ses notes et méthodes lorsqu’on change d’assistant.
- **MVP :** importer depuis une archive OpenClaw ou Hermes les mémoires textuelles et les skills reconnus. Montrer les éléments retenus, ignorés et en conflit avant l’écriture.
- **Acceptation :** l’import n’emporte ni clés API, ni identifiants, ni permissions. Il ne remplace pas un fichier existant sans choix explicite. Les réglages opérationnels et les historiques de conversation restent hors MVP.

**Fait (2026-12-19, branche `feat/issue-18-import`, issue #18), choix.** Détail : docs/PROJECT.md « Import from another assistant », agent/src/import.rs, ui/src/lib/MemoryImport.svelte.
- **Où** : page « Mémoire », bouton « Importer », pour une mémoire **en fiches** (le même réglage `memory = "cards"`, éteint par défaut). Sa mémoire par soi-même ; celle de l'équipe **par une admin seulement** (un membre importe chez lui, puis « Partager avec l'équipe » fiche par fiche : une proposition qu'une admin tranche).
- **Formats lus** (pourquoi : les deux références de la fiche, et ce que les gens ont sous la main) : **Hermes Agent** (`memories/MEMORY.md` et `USER.md`, entrées séparées par `§`), **OpenClaw** (`MEMORY.md`, `USER.md`, découpés comme un context.md ; `memory/AAAA-MM-JJ.md`, le journal du jour, en notes non cochées), les **skills** des deux (`skills/**/SKILL.md`, le format agentskills.io qu'ils partagent) ; sinon des fichiers de souvenirs : Markdown, texte (un souvenir par ligne : ce qu'on copie de ChatGPT « Gérer les souvenirs » ou de la mémoire de Claude), JSON (liste de textes ou d'objets `content`/`text`/`memory`), ou du texte collé. Fichiers, dossier ou archive `.zip`, `.tar`, `.tar.gz`, ouverte dans le navigateur.
- **Données, jamais consignes** : le tri est fait par le serveur, déterministe, **sans le modèle** ; aucune consigne de l'export n'est suivie pendant l'import. Les consignes de fonctionnement de l'autre assistant (`SOUL.md`, `AGENTS.md`, `IDENTITY.md`, `TOOLS.md`, `HEARTBEAT.md`…) ne sont pas reprises.
- **Ni clés, ni identifiants, ni permissions** : `.env*`, `auth.json`, `openclaw.json`, `credentials/`, clés : **pas même lus** par la page (seul leur nom part, pour les dire « laissés de côté ») ; un élément qui ressemble à un secret, ou qui contient une adresse e-mail ou un numéro de téléphone, est refusé (son texte n'est pas renvoyé) ; d'un skill, seuls le nom, la description et les étapes sont gardés (`allowed-tools`, `metadata`… laissés de côté, dit). Réglages (`*.yaml`, `*.toml`, `config.json`, `cron/`) et historiques (sessions, `state.db`, `*.jsonl`) : laissés de côté, dit.
- **Relu avant d'écrire** : l'aperçu ne touche à rien et montre, élément par élément, « nouveau » (coché), « déjà dans la mémoire » ou « une fiche porte ce titre » (conflit), le texte, le genre (modifiable), puis les refusés et les fichiers laissés de côté avec la raison. On coche une par une ou « Tout cocher » ; un conflit ne s'importe que par un choix explicite, « Ajouter à côté » ou « Remplacer « … » » (jamais par « Tout cocher »).
- **Écriture** : un seul commit sur main, tel que l'aperçu l'a lu (sinon 409 « la mémoire a changé »), `source: import`, étiquette `import`, trailer `Wagu-Import` ; l'historique de la mémoire le montre et « Annuler ce changement » le défait (comme toute écriture de la mémoire, pas dans le journal des actions sensibles : la mémoire a son historique). Bornes : 2000 fichiers, 3 Mio de texte, 256 Kio par fichier, 300 éléments par import.
- **Choix par défaut, à confirmer** : l'import d'équipe réservé aux admins (pas de proposition en bloc par un membre) ; les e-mails et téléphones refusés même dans la mémoire perso (comme pour les skills proposés) ; le journal du jour d'OpenClaw non coché par défaut ; une mémoire encore en fichiers doit passer en fiches avant d'importer.
- **Hors MVP** : réglages opérationnels (modèle, cron, canaux), historiques de conversation, fichiers joints aux skills (scripts, modèles), la personnalité (`SOUL.md`), le tri « aidé » par le modèle (fusionner, renommer), un export de wagudesk vers un autre assistant, les archives ZIP64.
- **Reste** : un essai avec de vrais exports Hermes et OpenClaw (leurs formats bougent vite).

### 17. Exécution de code persistante hors du navigateur

**Effort :** L · **Utilité :** moyenne, surtout pour les devs · **Références :** Hermes, OpenClaw

- **Objectif :** laisser un build ou un export se terminer après fermeture du chat.
- **MVP :** lancer des jobs de durée limitée sur un environnement distant isolé, avec entrée explicite, suivi, arrêt, journaux et téléchargement du résultat. Premier cas : build ou export sur un dépôt autorisé.
- **Acceptation :** fermer le chat ne stoppe pas le job ; une limite de durée ou une annulation l’arrête réellement. Les équipes ne partagent ni fichiers ni identifiants. La durée de conservation des journaux et fichiers est affichée.
- **Hors MVP :** terminal distant permanent et accès réseau arbitraire.

**Fait (2026-12-19, branche feat/issue-19-jobs), choix.**
- **Où tourne le job** : sur la machine serveur (vm-runner, docs/BACKGROUND.md §6), déjà là : une tâche planifiée ou de fond, ou une conversation que la personne a passée sur le serveur (sélecteur du tiroir Terminal, §6b). Le job est un `vm_exec_background` : l'assistant le lance depuis le chat, sans créer de tâche. Fermer la page ne l'arrête pas.
- **Durée limitée et arrêt réel** : sa durée limite (`timeout_s`, 1 h au plus) est raccourcie à ce qui reste avant l'âge maximal de la machine (`RUNNER_MAX_S`), et l'assistant le sait. La machine ne s'éteint pas au repos (`RUNNER_IDLE_S`) pendant un job. « Arrêter » (page) ou `vm_job(stop)` tue le groupe de processus. Si la machine s'arrête avant la fin (vm_stop, réinitialisation, service redémarré), le job est noté « Perdue » avec la raison.
- **Suivi** : le runner regarde ses jobs toutes les 10 s et dit leur fin à l'agent. L'agent les garde (`wgd_agent.vm_jobs`, `agent/src/vm/jobs.rs`). « Activité › Planifiées › Machine serveur » montre pour chacun l'état, la conversation, l'heure limite, la sortie (en direct pendant qu'il tourne), le journal à télécharger, « Arrêter » ; et pour la machine : arrêt au repos, âge maximal, heure d'arrêt au plus tard. La fin arrive dans « Notifications » et sur les appareils (Web Push), comme une tâche.
- **Conservation affichée** : chaque job et la fin de sa sortie (64 Ko) sont gardés 14 jours, puis effacés (le dossier du job dans la machine aussi). Les fichiers écrits ailleurs restent sur la machine jusqu'à sa réinitialisation. Le résultat se télécharge avec `vm_get` (déjà là) ou le journal.
- **Isolement** : une machine et un disque par membre, une stack par équipe (rien de partagé entre équipes) ; un membre ne voit que ses jobs.
- **Choix par défaut, à confirmer** : depuis une conversation, un job ne va sur le serveur que si l'équipe a `runner_chat` (éteint par défaut) et que la conversation est sur la machine serveur ; sinon il reste dans le navigateur et s'arrête si la page se recharge (comme avant). Pas d'option « ce job seulement sur le serveur » sans changer la conversation (deux disques mélangés).
- **Hors MVP** : prévenir l'assistant dans la conversation à la fin d'un job (il le voit avec `vm_job`), garder la sortie entière, une file d'attente quand les machines serveur sont toutes prises (`RUNNER_MAX_VMS` : refus clair).

### 18. Actions composées sans repasser par le modèle à chaque étape

**Effort :** L · **Utilité :** moyenne · **Référence :** Hermes

- **Objectif :** accélérer un traitement répétitif dont les étapes sont déjà connues.
- **MVP :** routines versionnées et fournies par wagudesk, en lecture seule au départ. Exemple : lister les factures, calculer les totaux par échéance, puis produire un CSV sans appel au modèle entre les étapes.
- **Acceptation :** le résultat et les erreurs sont compréhensibles sans reconstitution par le modèle. Chaque étape respecte les droits de la personne. Une routine non autorisée ou dépassant ses limites s’arrête sans produire un résultat présenté comme complet.
- **Différence avec la fiche 06 :** ici, le gain est une exécution déterministe ; la fiche 06 traite de la reprise après une décision humaine.

**Fait (2026-12-19, branche feat/issue-20-actions), choix.**
- **Une routine** : une suite d'étapes écrite une fois, faite par wgd-agent lui-même, sans le modèle entre les étapes. Étapes : un appel d'outil (`call`), dont la réponse JSON peut donner des lignes (`rows`) et dire si la liste est complète (`complete`) ; un regroupement avec nombre et sommes (`group_by`, `sum`, montants comptés en centimes, sans arrondi) ; un CSV (`csv`, comme l'export du journal : UTF-8, `;`, une formule lue comme du texte). Au plus 10 étapes, une durée maximale (60 s par défaut, 300 au plus) et un nombre de lignes maximal par étape (1000 par défaut, 5000 au plus). Code : `agent/src/routine.rs`.
- **Fournies par wagudesk, versionnées** : le catalogue `agent/routines.toml`, dans le binaire, chaque routine avec sa `version`. Première routine : `factures-echues-par-echeance` (les factures échues avec un reste à payer, les totaux par échéance, le CSV), l'exemple de la fiche. mcp-compta dit maintenant si sa liste de factures échues est complète (`complete: false` au-delà d'une page de 100 factures impayées) : la routine s'arrête au lieu de donner des totaux faux.
- **Décrites une fois par l'équipe** : une admin (ou l'assistant, après le oui de la personne, comme tout changement de la mémoire d'équipe) écrit les siennes dans `assistant/routines.toml` de l'espace de l'équipe, même format ; l'historique git en est la version. Un id déjà pris par le catalogue est ignoré ; une routine mal écrite est listée avec la raison et ne tourne pas.
- **En lecture seule** : une étape ne peut appeler qu'un outil de lecture d'une liste fixée dans le code (`READS` : listes et fiches de compta, `mail_accounts`, `mail_folders`, `mail_list`, `dns_zones`, `dns_records`, les lectures de mcp-site et de mcp-git, `llm_usage`, `llm_models`). Tout autre outil (un envoi, une écriture, `http_fetch`, la mémoire) est refusé dès la lecture du fichier, celui de l'équipe comme celui de wagudesk.
- **Lancement** : l'assistant appelle `routine_run { id }` (et `routine_list` pour les voir, `format: true` pour savoir les écrire). Un seul appel au lieu d'un tour de modèle par étape, pas de crédit entre les étapes.
- **Droits de la personne** : chaque appel part avec son jeton (comme les relances de la fiche 04) : les serveurs vérifient ses droits comme pour ses propres appels ; un module absent ou un refus arrête la routine. Un sous-agent aux outils restreints ne peut lancer qu'une routine dont les appels sont dans ses outils.
- **Mêmes confirmations, même journal** : si une étape demande une confirmation selon les règles en vigueur (celles de l'équipe ou de l'opérateur, plus celles toujours demandées), c'est l'appel `routine_run` qui la demande, avant toute étape (la carte habituelle) ; à l'exécution, une étape qui demande sans ce oui dans la conversation arrête tout (« non autorisée », rien n'est fait). Chaque appel passe par le journal des actions sensibles comme celui du modèle (en lecture seule, aucun n'y entre aujourd'hui, comme les lectures du modèle).
- **Arrêt net** : à la première erreur ou limite (refus d'un serveur, pas de réponse, réponse qui n'est pas du JSON, liste incomplète, trop de lignes, trop long, montant illisible), l'appel est une erreur qui dit l'étape et la raison, chaque étape avec son état ; aucun fichier n'est créé, rien n'est présenté comme un résultat. Le modèle a pour consigne de dire l'arrêt, jamais d'inventer le résultat.
- **Résultat sans reconstitution** : le compte rendu est écrit par wgd-agent (étapes, tableau du résultat, 50 lignes au plus), la carte de l'appel s'ouvre dessus dans la page, et le CSV est gardé avec la conversation (le lien « Télécharger » de la carte, comme `vm_get`). Le modèle a pour consigne de donner le lien tel quel sans refaire les chiffres.
- **Avec la fiche 06 (procédures, branche feat/issue-8-procedures, `agent/src/procedure.rs`)** : deux mécanismes qui ne se concurrencent pas. Une procédure est un parcours métier fixe, avec son fil, son état en base, une pause pour l'accord d'une personne et la reprise après un redémarrage ; elle écrit (un envoi). Une routine ne s'arrête jamais pour attendre : elle tourne tout de suite, dans l'appel de l'assistant, ne fait que lire, et finit par un résultat ou un arrêt. Elles partagent le client MCP des relances (`dunning.rs` `Mcp`, rendu `pub(crate)` de la même façon dans les deux branches), le jeton de la personne, la carte de confirmation et le journal. La suite naturelle (hors MVP) : une routine qui écrit deviendrait une procédure, ses étapes d'écriture prenant la pause de la fiche 06 au lieu d'un oui donné d'avance.
- **Choix par défaut, à confirmer** : éteint par défaut, allumé par équipe avec `[modules] routines = true` dans customer.toml (wgd-cp écrit `"routines": true` dans tools.json ; case « Routines » dans les réglages de l'équipe). Lecture seule stricte, `mail_read` exclu (il peut marquer un message comme lu). N'importe quel membre peut lancer une routine de l'équipe et l'assistant peut en écrire une après le oui de la personne (la routine ne lit que ce que la personne peut lire). Un seul oui couvre la routine entière quand une étape demande une confirmation.
- **Hors MVP** : routines qui écrivent (voir la fiche 06), paramètres (`{client}`, une date), lancement depuis une page ou depuis une tâche planifiée sans le modèle, filtres et jointures entre étapes, une page pour lire et modifier les routines de l'équipe, les connecteurs (fiche 11) comme étapes.
- **Reste** : un essai réel (vrai Dolibarr) une fois déployé, et allumer le module pour une équipe.

### 19. Interface terminal, API de pilotage et intégration IDE

**Effort :** M–L · **Utilité :** faible pour la cible PME, forte pour une offre dev · **Références :** OpenClaw, Hermes, ZeroClaw

- **Objectif :** consulter ou piloter wagudesk depuis un outil développeur.
- **MVP :** commencer par une petite API et une CLI pour lister les tâches, lire un statut et récupérer un résultat accessible. Reporter l’intégration IDE via ACP et le lancement de tâches à une deuxième étape.
- **Acceptation :** l’accès est limité à une équipe et aux droits du compte ; un accès révoqué ne fonctionne plus. Les commandes n’exposent pas une action que le compte ne peut pas faire dans wagudesk.

**Fait (2026-12-19, branche `feat/issue-21-api`, GitHub #21).** Détail : docs/PROJECT.md §4 « Accès API », agent/src/tokens.rs, scripts/wgd-chat.
- **Module `api`** (customer.toml `[modules] api = true`, case « Accès API » des réglages d'une équipe pour le superadmin, `wgd team <id> set --module api=on`) : **éteint par défaut**. Éteint : aucun jeton créé, aucun accepté, pas de page.
- **Jeton personnel** : page « Accès API » du chat, pour chaque membre. Un nom, une durée (7, 30 ou 90 jours), **montré une seule fois** ; la liste (nom, 4 derniers caractères, dates, dernière utilisation, état) ; « Révoquer ». La base de l'agent ne garde que son **empreinte SHA-256**. 10 jetons actifs au plus par membre. Un jeton ne gère jamais les jetons.
- **Limité à une équipe et aux droits du compte** : le jeton n'existe que dans la base de l'agent de son équipe ; il ne passe que par la passerelle de l'équipe (sa clé exigée) ; la requête continue au nom de son membre par les mêmes routes que la page (ses conversations, celles partagées avec elle, les mêmes refus) ; une personne partie de l'équipe : refusé et révoqué. **Liste fermée de routes** : moi, mes conversations (créer, lire, envoyer, suivre en direct, répondre à une confirmation, arrêter), mes tâches. Tout le reste (journal, connecteurs, confirmations de l'équipe, mémoire, partage, fichiers, suppression, recherche, jetons) : 403, **aussi pour une admin**.
- **Révoqué ou expiré : refusé tout de suite** (vérifié à chaque requête, pas de cache).
- **Journal (10)** : type « Accès API », création et révocation (qui, quel jeton par son nom et ses 4 derniers caractères, jamais le jeton) ; une révocation au départ d'un membre : « automatique ». Une confirmation donnée avec un jeton est journalisée à son nom, comme depuis la page.
- **Client terminal** : `scripts/wgd-chat` (bash, curl, jq ; `WGD_URL`, `WGD_TOKEN`) : `send` (nouvelle conversation ou `-t ID`, la réponse au fil de l'eau), `answer ID APPEL oui|non`, `show`, `follow`, `threads`, `tasks`, `stop`. Le jeton ne passe jamais sur une ligne de commande (`ps`). Code de sortie 3 quand une confirmation attend.
- **Choix par défaut, à confirmer** : module éteint par défaut ; durée 30 jours par défaut, 90 au plus, pas de jeton sans fin ; une admin ne voit ni ne révoque les jetons des autres (chacun les siens ; un départ les révoque) ; un jeton peut répondre « oui » à une confirmation (demandé par l'issue ; la règle « une demande vocale ne vaut pas confirmation » de la fiche 20 ne s'applique pas à un clic explicite `answer … oui`).
- **Intégration IDE** : ce qui marche déjà — un éditeur qui sait lancer une commande (tâche VS Code, `:!` de Vim, terminal intégré) utilise `scripts/wgd-chat` ; un éditeur qui parle HTTP peut appeler l'API ci-dessus avec le jeton ; les serveurs MCP de la pile (`/mcp/*`, bearers `wmcp_…`) ne sont joignables que **de l'intérieur de la pile** (l'agent les appelle pour le membre) : un éditeur ne peut pas s'y brancher aujourd'hui. Ce qui manque : un serveur MCP ou ACP exposé à l'éditeur (ACP : l'éditeur pilote l'agent, avec ses confirmations ; MCP : l'éditeur appellerait des outils wagudesk), avec ce même jeton et la même liste fermée ; le contexte de l'éditeur (fichier ouvert, sélection) envoyé avec le message ; une extension VS Code.
- **Hors MVP** : ACP et serveur MCP pour éditeurs ; jetons à portée choisie (lecture seule, une conversation) ; lancer une tâche planifiée ou de fond par l'API ; pièces jointes et images par l'API ; une page admin des jetons de l'équipe ; limitation de débit par jeton.
- **Reste** : l'essai réel (allumer le module pour une équipe, créer un jeton, `scripts/wgd-chat send …` à travers la vraie passerelle).

### 20. Voix, transcription et réponses audio

**Effort :** M · **Utilité :** moyenne · **Références :** Hermes, OpenClaw

- **Objectif :** dicter une demande sur mobile au lieu de la taper.
- **MVP :** joindre ou enregistrer une note vocale dans le chat, la transcrire et afficher un texte modifiable avant de le soumettre comme demande.
- **Acceptation :** une transcription erronée peut être corrigée et ne déclenche rien avant l’envoi du texte. La conservation de l’audio est indiquée. Une demande vocale ne vaut jamais confirmation d’une action sensible.
- **Hors MVP :** réponses audio et conversation vocale en direct.
- **Fait (2026-12-19, issue #22) :** un bouton micro dans le champ de saisie enregistre une note (5 minutes au plus) ; une note vocale en fichier (choisie, collée ou déposée) est prise de la même façon. La page en fait un WAV 16 kHz mono et l'envoie à l'agent (`POST /api/v1/voice/transcribe`), qui le passe une fois à un modèle audio avec la clé de l'équipe (OpenRouter, sur son crédit IA). Le texte arrive dans le champ, à la suite de ce qui y est, avec « Transcription à relire » : on le corrige, puis on l'envoie comme tout message ; rien ne part avant. L'audio n'est gardé nulle part (ni fichier, ni base, ni journal), et c'est écrit pendant l'enregistrement. Une demande dictée est un message comme un autre : elle ne répond jamais à une confirmation (une action sensible attend son bouton ; un message la refuse). Module `voice` de customer.toml (page superadmin « Dictée », `wgd team <id> set --module voice=on`), **éteint par défaut**. Tests : `tests/agent.mjs` (#22).
- **Choix par défaut, à confirmer :** transcription par un modèle audio via la clé de l'équipe, pas la reconnaissance vocale du navigateur (gratuite, mais Chrome envoie la voix à Google et Safari à Apple sans accord de l'équipe, en direct seulement, absente de Firefox). Modèle `google/gemini-3.5-flash-lite` (environ 0,30 $ le million de jetons audio : bien moins d'un centime la minute), changeable par `AGENT_VOICE_MODEL` ; une équipe à point d'accès propre (`wgd byok set-endpoint`) utilise son modèle, qui doit lire l'audio. Un fichier audio est transcrit (pas joint) quand la dictée est allumée.
- **Reste :** un essai réel avec la vraie clé (le modèle par défaut n'a été vérifié qu'au catalogue d'OpenRouter, pas appelé) et sur téléphone (iPhone : micro autorisé pour la page) ; réponses audio, hors MVP.

### 21. Application native et accès aux capacités de l’appareil

**Effort :** L · **Utilité :** faible tant que le web suffit · **Références :** OpenClaw, Hermes pour l’application de bureau

- **Objectif :** rendre le partage depuis l’appareil plus simple là où le chat web freine un usage fréquent.
- **MVP :** une application compagnon sur une seule plateforme, avec partage d’une photo ou d’un fichier vers un brouillon dans le chat. Choisir la plateforme après avoir vérifié l’usage.
- **Acceptation :** ouvrir le brouillon ne transmet pas automatiquement le fichier. Refuser l’accès à la caméra ou aux fichiers n’empêche pas d’utiliser le chat.
- **Hors MVP :** contrôle du bureau, capture continue de l’écran et actions locales arbitraires. Ce sont des chantiers séparés.

**Fait (2026-12-19, branche `feat/issue-23-app`, pas mergé), choix.** Détail : docs/PROJECT.md §4 « Chat ergonomics », « On a phone ».
- **Plateforme (choix par défaut, à confirmer)** : pas d’application de magasin, la **PWA** du chat (rien à publier, rien à mettre à jour à part, pas de chaîne de build iOS ou Android dans le dépôt). Le partage depuis le téléphone vise **Android** (Chrome, Edge, Samsung Internet) : c’est la seule plateforme où une page web installée reçoit un partage. Une vraie application (iOS) ne se fera que si l’usage le demande.
- **Installation** : manifeste complet (nom, icônes 512 normale et « maskable », couleur de fond pour l’écran de démarrage d’Android, plein écran sans barre du navigateur), réglages pour l’écran d’accueil de l’iPhone (titre, barre d’état).
- **Hors connexion** : ouverte sans réseau, l’application montre « Hors connexion », « rien n’est perdu » et « Réessayer » au lieu de l’erreur du navigateur ; le réseau perdu page ouverte, un bandeau le dit. Rien n’est gardé dans le téléphone (la page est derrière la connexion).
- **Partage vers WaguDesk** : « Partager » → WaguDesk dans une autre application (photo, PDF, texte, document bureautique, lien). Cela ouvre une **nouvelle conversation avec un brouillon** : le texte dans la zone de saisie, les photos et fichiers joints, et « Reçu depuis votre téléphone. Rien n’est envoyé : relisez, retirez ce qui ne doit pas partir, puis envoyez. » Le partage reste dans le navigateur du téléphone jusqu’à l’envoi : ni le serveur ni le modèle ne le voient avant. Lu une fois (un rechargement repart vide), jeté après un jour s’il n’est jamais ouvert. Les règles habituelles s’appliquent (4 images de 5 Mo pour le modèle, fichiers selon le volume de l’équipe).
- **Caméra et fichiers** : rien n’est demandé au chargement (ni caméra, ni notifications, ni position). Sur un écran tactile, un bouton « Prendre une photo » ouvre l’appareil photo du téléphone, qui demande son accord à ce moment-là ; refusé, le chat marche comme avant (texte, « Joindre »). Les notifications restent demandées seulement depuis « Sur cet appareil ».
- **iPhone (Safari) : ce qui marche** : ajouter à l’écran d’accueil (Partager → « Sur l’écran d’accueil »), plein écran avec l’icône, la page « Hors connexion », « Prendre une photo » et « Joindre » (photothèque, appareil photo, Fichiers), les notifications une fois l’application sur l’écran d’accueil (iOS 16.4 et plus). **Ce qui ne marche pas** : WaguDesk n’apparaît pas dans le menu Partager (Safari n’a pas le Web Share Target) ; pas d’invitation à installer (il faut le faire à la main) ; l’écran de démarrage est uni (iOS veut une image par taille d’écran, non fournie).
- **Android (Chrome) : ce qui marche** : invitation « Installer l’application », icône adaptée au lanceur, écran de démarrage (icône sur fond sombre), WaguDesk dans le menu Partager (photos, fichiers, textes, liens), la page « Hors connexion », « Prendre une photo », les notifications. **Ce qui ne marche pas** : Firefox pour Android n’a pas le partage vers une application web ; un partage fait juste après l’installation, avant la première ouverture, peut arriver avant le service worker : la page dit alors « Le partage n’a pas pu être lu », il faut partager à nouveau.
- **Sécurité** : une autre page web pourrait déposer un brouillon (un formulaire vers `/partage`), mais rien ne part sans un envoi par la personne, et le bandeau dit d’où il vient.
- **Hors MVP** : une application de magasin (iOS ou Android) et le partage depuis l’iPhone (par exemple un raccourci iOS) ; images de démarrage pour l’iPhone ; lire les conversations hors connexion ou garder les messages à envoyer au retour du réseau ; partager vers une conversation existante ; micro, position, contacts.
- **Reste** : un essai sur un vrai téléphone après déploiement (Android : installer, partager une photo et un PDF, refuser la caméra ; iPhone : écran d’accueil, hors connexion).

### 22. Auto-hébergement, fournisseurs libres et modèles locaux

**Effort :** L · **Utilité :** faible pour l’offre gérée, forte si c’est une exigence client · **Références :** ZeroClaw, OpenClaw, Hermes

- **Objectif :** laisser une organisation maîtriser son déploiement et choisir où partent les requêtes vers le modèle.
- **MVP :** choisir d’abord l’un des deux besoins. Pour le choix du modèle : un fournisseur ou point d’accès approuvé par l’admin avec vérification de compatibilité. Pour l’auto-hébergement : pilote sur un profil de déploiement documenté, avec mises à jour et sauvegarde/restauration testées.
- **Acceptation :** l’interface indique où les données sont envoyées ; une indisponibilité ne déclenche pas de redirection vers un fournisseur non approuvé. Pour le pilote auto-hébergé, une restauration sur une instance neuve doit être démontrée avant de promettre le support.
- **Hors MVP :** support universel de tous les fournisseurs et environnements. Un modèle local et un produit entièrement auto-hébergé sont deux décisions distinctes.
- **Fait (2026-12-19, branche `feat/issue-24-selfhost`) :** le premier besoin, le choix du modèle. `wgd byok <id> set-endpoint` vérifie le point d'accès OpenAI-compatible avant de l'enregistrer (`cp/src/endpoint_check.rs`) : clé acceptée, modèle proposé, **appel d'outil** (refusé sans, avec la raison et quoi changer côté serveur), lecture d'une image (sinon `VISION_MODEL=none` : les images ne partent nulle part). `http://` accepté seulement vers une adresse privée (modèle local, VPN). L'agent n'a qu'un point d'accès : en panne, la tâche échoue, rien ne part ailleurs. `LLM_OWN=1` : pas de coût compté (jetons oui), pas de crédit wagudesk. Le chat dit à tous où partent les messages (« IA » en bas de la barre latérale), la page d'équipe aussi. Documentation : [SELF-HOSTING.md](SELF-HOSTING.md) (ce qui tourne où, ce qui part chez qui, brancher Ollama/vLLM/llama.cpp). Tests : `tests/cp.mjs` et `tests/agent.mjs` (blocs i24), faux serveur OpenAI-compatible.
- **Choix par défaut, à confirmer :** un modèle qui ne sait pas appeler d'outils est **refusé** (pas de mode « texte seul ») ; la lecture d'images n'est activée que si le test la prouve ; le point d'accès reste posé par l'opérateur wagudesk, la page d'équipe l'affiche sans permettre de le changer ; `http://` en clair permis vers les adresses privées seulement.
- **Hors MVP / reste :** choix du point d'accès par l'admin depuis sa page ; plusieurs modèles ou un modèle d'images séparé ; essai réel avec un Ollama ou un vLLM d'équipe ; le produit entièrement auto-hébergé (profil, mises à jour, restauration démontrée sur une instance neuve) pas commencé.

### 23. Matériel et événements MQTT

**Effort :** L · **Utilité :** faible hors offre dédiée · **Référence :** ZeroClaw

- **Objectif :** transformer un signal d’un appareil en alerte ou en tâche.
- **MVP :** en partenariat avec un client pilote, lire un sujet MQTT autorisé en lecture seule, reconnaître un événement simple et créer une notification dans wagudesk.
- **Acceptation :** un message inattendu est ignoré et signalé sans lancer de tâche. Les événements répétés ne créent pas une rafale de notifications. Aucun accès en écriture aux appareils.
- **Hors MVP :** pilotage matériel direct, actions critiques et prise en charge de protocoles périphériques multiples.
- **Fait (2026-12-19, branche feat/issue-25-mqtt, pas encore déployé) :** module d'équipe éteint par défaut (`customer.toml [modules] mqtt` et `[mqtt] url, username, topics`, mot de passe en secret d'équipe `wgd team-secret <id> set mqtt`). wgd-agent (agent/src/mqtt.rs) s'abonne en MQTT 3.1.1 au broker de l'équipe, **en lecture seule** : le client ne sait pas publier (aucun paquet PUBLISH n'est construit). Sujets autorisés listés à la main ; une tâche écoute avec `event: mqtt:<sujet>` (sans `schedule`), `action: notify` (par défaut : sans modèle ni crédit, le corps rempli avec {sujet}, {message}, {heure} devient la notification de `owner`) ou `action: assistant` (un passage de l'assistant, le message donné comme donnée entre balises, avec la consigne de ne jamais lui obéir) ; `payload: ouverte|fermee`, l'événement simple reconnu. Inattendu (sujet non listé, contenu binaire, trop long, caractères de contrôle, contenu hors `payload:`) : ignoré, noté, aucune tâche. Pas de rafale : une tâche au plus une fois toutes les 10 min (`AGENT_MQTT_COOLDOWN_S`), jamais pendant que son passage tourne, 30 messages par minute au plus (`AGENT_MQTT_PER_MIN`), la valeur conservée (retained) renvoyée à chaque connexion n'est jamais un événement. Journal `wgd_agent.mqtt_log` (une ligne par minute, sujet, tâche et issue, avec un compteur ; 30 jours) montré aux admins sur la page « Connecteurs » (bloc « Appareils (MQTT) », `GET /api/v1/mqtt`), avec l'état de la connexion.
  - **Choix par défaut, à confirmer :** `mqtt://` sans chiffrement seulement vers la machine ou le réseau de la pile, `mqtts://` (TLS) sinon ; un message inattendu est « signalé » dans le journal MQTT de la page des admins (et le journal du serveur), sans notification (pour ne pas créer de rafale) ; délai entre deux passages 10 min, 30 messages par minute ; QoS 0 (un message peut se perdre si la connexion tombe) ; pas d'adresse ni de sujets modifiables depuis la page (customer.toml, comme les sites du navigateur).
  - **Hors MVP :** publier vers un appareil (pilotage, toujours à confirmer et journaliser le jour venu), QoS 1/2 et sessions persistantes, plusieurs brokers, autres protocoles, édition des sujets depuis la page, notification aux admins d'un message inattendu.
  - **Reste :** un client pilote et son broker, essai réel (TLS vers un vrai broker).

### 24. Export de trajectoires pour l’évaluation des modèles

**Effort :** M–L · **Utilité :** faible côté clients, utile côté produit et recherche · **Référence :** Hermes

- **Objectif :** rejouer un ensemble de cas pour comparer le comportement de modèles ou de versions de wagudesk.
- **MVP :** exporter un jeu de cas de test synthétiques ou explicitement sélectionnés, dans un format versionné contenant la demande, les outils appelés, les résultats expurgés et l’issue attendue.
- **Acceptation :** les cas standards n’embarquent aucune donnée réelle d’équipe ; un export issu d’une conversation réelle exige une revue avant téléchargement. Le corpus peut être rejoué sans déclencher d’actions réelles.
- **Hors MVP :** export automatique des conversations clients et entraînement de modèles.

## Premier lot recommandé

1. **Livrer les notifications et la gestion des tâches** : l’équipe doit voir ce qui tourne, ce qui a échoué et ce qui attend son attention.
2. **Tester la suggestion de skill** sur quelques tâches répétées, sans créer automatiquement de mémoire d’équipe.
3. **Piloter le déclencheur Dolibarr** : facture échue → brouillon de relance → notification → envoi manuel. Pas besoin d’attendre un moteur de procédures généraliste pour tester ce scénario.
4. **Investir dans la reprise après confirmation** si le pilote révèle des étapes qui se perdent ou doivent être répétées.

**Mesures du pilote :** brouillons utiles conservés, faux déclenchements, doublons évités et temps nécessaire pour passer d’une facture échue à une relance prête à envoyer.

## Sources du comparatif

- [ZeroClaw — dépôt et documentation](https://github.com/zeroclaw-labs/zeroclaw)
- [OpenClaw — dépôt](https://github.com/openclaw/openclaw), [mode équipe](https://docs.openclaw.ai/start/multiplayer), [automatisations](https://docs.openclaw.ai/automation/cron-jobs) et [navigateur](https://docs.openclaw.ai/tools/browser)
- [Hermes Agent — dépôt](https://github.com/NousResearch/hermes-agent) et [documentation](https://hermes-agent.nousresearch.com/docs/)

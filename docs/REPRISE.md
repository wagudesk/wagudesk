# Reprise : où on en est (13 décembre 2026)

Ce fichier sert à reprendre sans relire la conversation. Travail fait en
parallèle par plusieurs tâches, chacune sur sa branche, puis réunies sur une
branche d'intégration.

## Depuis le 12 décembre au soir

- `integ/ui-3` **mergé dans `main` (207e16a), poussé, déployé** (lagouttedor,
  wagulu, wgd-cp, wgd-auth) ; `wgd publish-template` fait ; **wagulu en
  `memory = "cards"`** (une admin doit encore cliquer « Passer en fiches ») ;
  issues #5 #6 #7 #10 #11 #12 #27 fermées, #28 ouverte jusqu'à la migration.
- `integ/2` (au-dessus de `main`, pas mergé) : décisions de l'utilisateur
  sur le journal (brouillons notés, export CSV, un membre voit ce qui le
  concerne, 365 jours) et sur le partage (fils et tâches planifiées entières
  partageables, pièces jointes pour une participante). Tests : agent 100,
  `tests/agent.mjs` **759/759**.

## État des branches

| Où | Quoi | État |
|---|---|---|
| `main` (`9954a6d`) | UI-1 et UI-2 de l'audit, VM serveur (lot 4), notifications (01), Planifiées gérables (02) | poussé, **déployé** le 2026-12-12 |
| **`integ/ui-3`** | tout ce qui suit, réuni et testé ensemble | **à relire puis merger dans `main`** ; pas poussé, pas déployé |

Contenu de `integ/ui-3` (au-dessus de `main`) :

1. UI-3 « Plus tard » de l'audit : page « Activité » (1C/4C), page par tâche
   (3C), compte rendu + déroulé (2C/9C), sous-agent à côté (6C).
2. **5C notifications sur l'appareil** (Web Push) : « Sur cet appareil » dans
   Notifications ; titre et état seulement, jamais le contenu.
3. **Correctifs de la relecture** (une relecture complète de la branche) :
   - une faille corrigée : la page d'une tâche laissait un membre lire
     n'importe quel fichier du dépôt d'équipe ;
   - la confirmation d'une tâche n'est plus cachée par le compte rendu ;
   - la 2ᵉ proposition d'un membre sur une même tâche n'est plus refusée ;
   - le clic sur une notification ouvre bien le fil ;
   - abonnements push nettoyés à la déconnexion, plafonnés, sans redirection ;
   - petits défauts (vue à côté qui affichait un autre fil, Ctrl-clic, « 1 min 60 »).
4. **Fiche 05** : tâches ponctuelles (`at:`) et fuseau horaire par tâche
   (`tz:`) ; heure inexistante ou en double au changement d'heure refusée à
   l'écriture ; rattrapage limité à 10 minutes.
5. **7C éditeur complet** : onglets, état git dans l'arborescence,
   « Différences » avec HEAD (pas de bouton commit).
6. **10C mémoire en fiches** : proposition et décisions (docs/MEMORY.md §12),
   **lot 1** (format et lecture des fiches, derrière `AGENT_MEMORY_CARDS`,
   rien ne change sans ce réglage).
7. **Fiche 03** : suggestion de skill après une tâche réussie (outil
   `skill_suggest`, carte « Skill proposé » ; rien n'est écrit sans le clic
   de la personne).
8. **Mémoire en fiches, lots 2 à 5** (toujours derrière `AGENT_MEMORY_CARDS`) :
   outils `card_*` pour l'assistant, une branche de proposition par fiche ;
   migration (aperçu, un commit, « Revenir aux fichiers », migration perso
   automatique avec « Annuler ») ; la page « Mémoire » en fiches (lecture,
   filtres, jauge du budget, historique et « Revenir à cette version »,
   écran de migration pour une admin) ; l'éditeur de fiches (M12 : créer,
   modifier, supprimer ; « Proposer » pour un membre) et les propositions par
   fiche (avant/après, conflit à trois versions, « Tout accepter »).
9. **Fiche 04** : une facture Dolibarr échue donne un brouillon de relance,
   **sans le modèle** (zéro crédit) ; une tâche `event: facture-echue`,
   `mailbox:` ; un brouillon par facture, rien n'est envoyé ; blocages signalés.
   Nouvel outil `compta_overdue_invoices` dans mcp-compta (à redéployer).
10. **Filtre de secrets** : un mot de passe après une étiquette
   (« Wi-Fi : password = … ») est maintenant repéré.
11. **Mémoire en fiches, lot 6 (code seulement)** : `[agent] memory = "cards"`
   dans customer.toml → `AGENT_MEMORY_CARDS` (`wgd team <id> set --memory
   cards|files`, `--memory` à la création, API wgd-cp) ; le modèle d'équipe
   porte les deux formes, la création garde la bonne ; `memory_append` retiré
   de la liste avec le réglage ; marche à suivre : docs/PROJECT.md §11b.
   **Aucune équipe basculée.**
12. **Fiche 08, recherche plein texte** : champ « Rechercher dans les
   messages » dans la barre latérale (mots, « phrase », -mot), extraits,
   ouverture au message ; outil `conversation_search` ; seulement ses propres
   fils (à revoir avec la fiche 09 pour les tâches d'équipe d'une admin).
13. **Fiche 10, journal des actions sensibles** : « Activité » › « Journal »
   (agent/src/journal.rs) ; refusé / exécuté / échoué / résultat inconnu ;
   jamais de corps de mail ni de secret ; 365 jours ; une admin voit l'équipe,
   un membre ce qu'il a demandé ou approuvé.

Tests sur `integ/ui-3` (13 décembre) : `cargo test --workspace` vert (agent 93,
wgd 27 ; agent 95 avec la fiche 09) ; `tests/agent.mjs` avec Chromium **711/711** (fiche 09 comprise) ; `tests/cp.mjs`
164/164 ; `tests/vm-ops.mjs` 27/27 ; `tests/workspace-browser.sh` 58/58 (pile
locale wagulu, avant les lots 3–5 ; l'éditeur n'a pas changé depuis).
`tests/compta-mcp.mjs` demande un vrai Dolibarr : pas relancé.

## Décisions de l'utilisateur sur la mémoire en fiches (2026-12-12)

Q1 une branche de proposition **par fiche** ; Q2 fait, préférence, note (+
skills et tâches lus comme fiches) ; Q3 découpage automatique sans modèle ;
Q4 mémoire perso migrée automatiquement avec « Annuler » ; Q5 pas d'auteur
dans l'en-tête ; Q6 outils `memory_*` **remplacés tout de suite** par les
outils de fiches ; M12 éditeur de fiches sur la page. Détail : docs/MEMORY.md §12.

## En cours ou à faire ensuite

- **Mise en service de la mémoire en fiches, à décider par l'utilisateur**
  (prod) : merger, `wgd release`, `wgd publish-template`, puis `wgd team
  wagulu set --memory cards --remote`, « Passer en fiches » par une admin,
  essai réel ; lagouttedor ensuite avec son accord (docs/PROJECT.md §11b).
  Limite connue : une mémoire perso vide ne passe en fiches qu'à sa première
  écriture.
- **Questions ouvertes du journal (fiche 10)** : noter aussi les brouillons de
  mail ? 365 jours et un export ? un membre voit-il les actions d'équipe qui
  le concernent ? (Si un outil change ses mots de réussite, ses succès
  passent en « résultat inconnu » : `success_prefixes` dans journal.rs.)
- Fiche 09 (sessions partagées) : **réunie sur `integ/ui-3`** (agent/src/share.rs ;
  `tests/agent.mjs` 711/711 sur ce commit).
  Choix : une participante agit avec ses accès et sa mémoire, jamais ceux du
  créateur ; une confirmation attend la personne dont la réponse l'a
  demandée, elle seule ; révoquer retire fil, résultats, recherche,
  notifications (docs/BACKLOG.md 09). Questions ouvertes : partager aussi les
  fils de tâches ? pièces jointes pour une participante ? fils d'un membre
  parti (le suivi les reprend ?) ? la créatrice peut-elle répondre à la
  confirmation d'une participante en urgence ?
- Fiche 04 en vrai : redéployer mcp-compta et l'agent, une boîte avec un
  dossier Brouillons, une tâche d'équipe, un essai sur de vraies données
  (attention : une échéance stockée à minuit local peut relancer un jour tôt).
- Après déploiement : essai réel des notifications sur téléphone (iPhone :
  ajouter WaguDesk à l'écran d'accueil d'abord) ; voir si la suggestion de
  skill arrive au bon moment avec un vrai modèle.
- Issues GitHub : fiches 03 (#6), 04 (#7), 05 (#5), 7C (#27) à fermer une
  fois mergées dans `main`, comme 08 (#10) et 10 (#12) ; 10C (#28) quand la
  mise en service est faite.

## Comment tester

```sh
nix develop -c cargo build -p wgd-agent && (cd ui && nix shell nixpkgs#nodejs -c npm run build)
env -u LD_LIBRARY_PATH WGD_AGENT_BIN=target/debug/wgd-agent AGENT_UI_DIR=ui/build SHOTS=/tmp/shots \
  CHROMIUM=<chromium> PUPPETEER=<puppeteer-core>/lib/esm/puppeteer/puppeteer-core.js \
  nix shell nixpkgs#nodejs nixpkgs#postgresql -c sh -c 'unset LD_LIBRARY_PATH; node tests/agent.mjs'
(cd runner && bun install); VM_IMAGE=<alpine-dev.erofs> nix shell nixpkgs#nodejs nixpkgs#postgresql nixpkgs#bun -c node tests/vm-runner.mjs
# espace de code : wgd --debug up wagulu, puis
CHROMIUM=… PUPPETEER=… tests/workspace-browser.sh wagulu esteban
```

## Pièges notés

- Ne jamais modifier le dépôt pendant `wgd release` : les images sont faites
  depuis l'arbre de travail. Déployer depuis un `main` propre.
- `cargo test` ne reconstruit pas le binaire : `cargo build` avant les tests
  de bout en bout.
- `tests/agent.mjs` est un seul module : deux blocs qui déclarent le même
  `const` l'empêchent de démarrer (arrivé en réunissant les branches).
- Les worktrees des tâches parallèles ne partaient pas toujours de la bonne
  branche : vérifier la base (`git log -1`) en premier.
- La VM de l'espace de code est Alpine (BusyBox) ; une écriture vide sans
  stdin bloquait (corrigé dans `ops.js`).

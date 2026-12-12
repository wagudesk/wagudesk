# Reprise : où on en est (nuit du 2026-12-12)

Ce fichier sert à reprendre sans relire la conversation. Travail fait en
parallèle par plusieurs tâches, chacune sur sa branche, puis réunies sur une
branche d'intégration.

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

Tests sur `integ/ui-3` : `cargo test` 65/65 ; `tests/agent.mjs` avec Chromium
500/500 ; `tests/vm-ops.mjs` 27/27 ; `tests/workspace-browser.sh` sur la pile
locale wagulu reconstruite depuis cette branche : 58/58.

## Décisions de l'utilisateur sur la mémoire en fiches (2026-12-12)

Q1 une branche de proposition **par fiche** ; Q2 fait, préférence, note (+
skills et tâches lus comme fiches) ; Q3 découpage automatique sans modèle ;
Q4 mémoire perso migrée automatiquement avec « Annuler » ; Q5 pas d'auteur
dans l'en-tête ; Q6 outils `memory_*` **remplacés tout de suite** par les
outils de fiches ; M12 éditeur de fiches sur la page. Détail : docs/MEMORY.md §12.

## En cours ou à faire ensuite

- Mémoire en fiches lot 2 (outils `card_*` pour l'assistant, une branche de
  proposition par fiche) : en cours au moment d'écrire ceci (voir plus bas).
- Fiche 04 (déclencheur : facture Dolibarr échue → brouillon de relance) :
  en cours ; peut s'arrêter à une note de conception s'il manque l'accès
  Dolibarr ou la boîte mail.
- Ensuite pour la mémoire en fiches : lot 3 (migration), lot 4 (page en
  lecture), lot 5 (édition et propositions par fiche), lot 6 (mise en service
  par équipe : wagulu d'abord).
- Après déploiement : essai réel des notifications sur téléphone (iPhone :
  ajouter WaguDesk à l'écran d'accueil d'abord) ; voir si la suggestion de
  skill arrive au bon moment avec un vrai modèle.
- Issues GitHub : fiches 03 (#6), 04 (#7), 05 (#5), 7C (#27), 10C (#28) à
  fermer une fois mergées dans `main`.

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

# Reprise : où on en est (pause du 12 décembre 2026, soir)

Ce fichier sert à reprendre sans relire la conversation.

## État

Tout est **mergé dans `main` (`2a8a78a`), poussé et déployé** (wgd-cp,
wgd-auth, lagouttedor, wagulu ; `wgd release` vert). Aucune branche en
attente. Tests au dernier passage : `cargo test --workspace` vert (agent 100+),
`tests/agent.mjs` avec Chromium 777/777, `tests/cp.mjs` 164/164,
`tests/vm-ops.mjs` 27/27.

En prod depuis aujourd'hui :
- UI-3 de l'audit : « Activité », page par tâche, compte rendu, sous-agent à
  côté, éditeur complet (7C).
- Notifications sur l'appareil (Web Push), « Sur cet appareil ».
- Fiches 03 (skill proposé), 04 (relance de facture échue en brouillon, sans
  modèle), 05 (tâche ponctuelle `at:`, fuseau `tz:`).
- Fiche 08 : recherche plein texte des messages, outil `conversation_search`.
- Fiche 09 : conversations partagées (lire / participer, suivi), fils de
  tâches et tâches planifiées entières partageables (aussi par une admin pour
  une tâche d'équipe), pièces jointes d'une participante.
- Fiche 10 : journal des actions sensibles (« Activité » › « Journal »),
  brouillons notés, export CSV, un membre voit ce qui le concerne, 365 jours.
- Mémoire en fiches : tout le code ; **wagulu a `memory = "cards"`**,
  lagouttedor reste en fichiers.

## integ/3 (13 décembre)

Au-dessus de `main` : partage (une admin liste et retire les invitations aux
passages d'un ancien propriétaire), **fiche 11 connecteurs** (catalogue
`agent/connectors.toml`, page « Connecteurs », lecture seule, jeton chiffré
en base), **fiche 13 pull requests** (page « Pull requests », PR en brouillon
après confirmation, état des tests ; jeton dans
`customers/<id>/agent/github.token`, sans lui la fonction est absente).
Tests : agent 110, `tests/agent.mjs` 855/855, `tests/git-mcp.mjs` 95/95.

## À faire par l'utilisateur

1. Chez wagulu : « Mémoire » › « Équipe » › relire l'aperçu › « Passer en
   fiches ». Puis essai réel (`tests/run-persona.sh wagulu <login>`), quelques
   jours, puis lagouttedor avec son accord (`wgd team lagouttedor set
   --memory cards --remote`). Retour arrière : docs/PROJECT.md §11b.
2. Essai des notifications sur téléphone (iPhone : WaguDesk sur l'écran
   d'accueil d'abord).
3. Fiche 04 en vrai : une boîte avec un dossier Brouillons, une tâche
   `event: facture-echue` ; attention aux échéances stockées à minuit local.
## Prochaines tâches décidées (2026-12-13)

- **11 Connecteurs MCP** et **13 Pull requests GitHub** : à lancer à la reprise.
- **Partage** : une admin voit toutes les invitations d'une tâche d'équipe,
  anciens propriétaires compris, et peut les retirer (corrige la limite
  ci-dessous).
- **07 Messagerie** : pas maintenant ; le jour venu, canal pilote **Telegram**.
- 12 navigateur : pas choisi ; P2 en réserve.

## Décisions prises (2026-12-12)

- Journal : brouillons notés, export CSV (`;`, BOM), un membre voit les
  actions qui le concernent (ses fils, fils partagés avec lui, tâches d'équipe
  dont il est responsable), 365 jours.
- Partage : tâches partageables ; pièces jointes pour « participer » ; une
  admin peut partager une tâche d'équipe ; les passages d'une tâche partagée
  ne vont pas dans « Partagées avec vous » ; le suivi ne reprend pas les fils
  d'un membre parti ; la créatrice ne répond pas aux confirmations d'une
  participante.
- Mémoire en fiches : Q1–Q6 et M12, docs/MEMORY.md §12.

## Limites connues

- Après un changement de propriétaire d'une tâche d'équipe, une invitation
  faite pour l'ancien propriétaire ouvre encore ses passages anciens mais
  n'est plus listée sur la page (seule l'invitée peut la retirer).
- Une mémoire perso vide ne passe en fiches qu'à sa première écriture.
- Journal : un outil qui change ses mots de réussite passe en « résultat
  inconnu » (`success_prefixes` dans agent/src/journal.rs).
- Issue GitHub #28 (mémoire en fiches) à fermer quand wagulu est migré ;
  #5 #6 #7 #10 #11 #12 #27 fermées.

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

# Reprise : où on en est (19 décembre 2026)

Ce fichier sert à reprendre sans relire la conversation.

## État

Tout est **mergé dans `main` (`37344be`), poussé et déployé**. Aucune
branche en dehors de `main`, aucun worktree (ménage du 19 décembre ;
`feat/llm-byok`, remplacée par `wgd byok set-endpoint`, supprimée).
Tests au dernier passage : agent 110, `tests/agent.mjs` 855/855,
`tests/git-mcp.mjs` 95/95, `tests/cp.mjs` 164/164, `tests/vm-ops.mjs` 27/27.

En prod :
- UI-3 de l'audit : « Activité », page par tâche, compte rendu, sous-agent à
  côté, éditeur complet (7C), notifications Web Push (« Sur cet appareil »).
- Fiches 03 (skill proposé), 04 (relance de facture échue en brouillon, sans
  modèle), 05 (tâche ponctuelle `at:`, fuseau `tz:`), 08 (recherche plein
  texte, `conversation_search`).
- Fiche 09 : conversations, fils de tâches et tâches planifiées partagés ;
  une admin liste et retire les invitations, anciens propriétaires compris.
- Fiche 10 : journal des actions sensibles, export CSV, 365 jours.
- **Fiche 11 connecteurs** : catalogue `agent/connectors.toml`, page
  « Connecteurs » pour les admins seulement, lecture seule.
- **Fiche 13 pull requests** : PR en brouillon après confirmation, état des
  tests ; jeton de l'agent écrit par wgd-cp depuis l'App GitHub
  (`cp/src/gh_app.rs`), sans lui la fonction est absente.
- Mémoire en fiches : tout le code ; **wagulu est passé en fiches**,
  lagouttedor reste en fichiers.

## Issues GitHub ouvertes

- P1 : #28 mémoire en fiches (wagulu migré : à fermer), #14
  navigateur interactif (12), #9 messagerie (07, Telegram le moment venu),
  #8 procédures en plusieurs étapes (06).
- P2 : #16 à #26 (fiches 14 à 24).
- Notes de l'assistant : #2 `image_read` par adresse web, #3 audit en
  lecture seule du rendu publié, #4 sources `.svelte` dans les propositions.

## À faire par l'utilisateur

1. wagulu est en fiches : essai réel (`tests/run-persona.sh wagulu <login>`)
   quelques jours, puis lagouttedor avec son accord (`wgd team lagouttedor set
   --memory cards --remote`). Retour arrière : docs/PROJECT.md §11b.
2. Essai des notifications sur téléphone (iPhone : WaguDesk sur l'écran
   d'accueil d'abord).
3. Fiche 04 en vrai : une boîte avec un dossier Brouillons, une tâche
   `event: facture-echue` ; attention aux échéances stockées à minuit local.

## Prochaines tâches

À choisir à la reprise. Déjà décidé : **07 Messagerie** pas maintenant (le
jour venu, canal pilote **Telegram**) ; 12 navigateur pas encore choisi.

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

- Une mémoire perso vide ne passe en fiches qu'à sa première écriture.
- Journal : un outil qui change ses mots de réussite passe en « résultat
  inconnu » (`success_prefixes` dans agent/src/journal.rs).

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
- L'aarch64 émulé (unkernel) fausse le code ARM accéléré d'OpenSSL : `apk`
  voyait « BAD signature » et « package integrity error » sur la VM serveur.
  `OPENSSL_armcap=0` partout (`ops.js` : environnement de chaque commande,
  `/etc/profile.d`, une règle doas pour `sudo`, qui est doas-sudo-shim) ;
  vérifié par `tests/vm-runner.mjs` (`sudo apk update`, paquet installé).

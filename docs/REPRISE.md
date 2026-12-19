# Reprise : où on en est (19 décembre 2026)

Ce fichier sert à reprendre sans relire la conversation.

## État (19 décembre 2026, soir)

Tout est **mergé dans `main` (`0492973`), poussé et déployé** (6 releases
dans la journée, toutes vertes). Plus aucune issue GitHub ouverte. Aucune
branche hors de `main`, aucun worktree. Derniers tests (integ/8) :
`tests/agent.mjs` 1175/1175, `tests/cp.mjs` 190/190, `tests/git-mcp.mjs`
95/95, `tests/vm-runner.mjs` 65/65 (76 avec Chromium), `tests/shot.mjs`
26/26, `tests/site-tools.sh` sans échec ; cargo vert.

Fait aujourd'hui (détails : docs/BACKLOG.md, docs/PROJECT.md) :
- **VM navigateur ou serveur au choix** par conversation (docs/BACKGROUND.md
  §6b, module `runner_chat`), console serveur dans le tiroir.
- **Bug corrigé** : `apk` « BAD signature » sur l'aarch64 émulé
  (`OPENSSL_armcap=0`, voir Pièges).
- Pull requests : Checks devenu facultatif (l'App n'a que Commit statuses).
- Issues #1 à #29 toutes fermées : photos du chat vers le site et
  `image_read` par adresse web (#29, #2), `page_check` et captures
  `page_screenshot` (#3), sources `src/` (#4), procédures (#8), Telegram
  (#9), navigateur sans JavaScript (#14), modèle par tâche et secours (#16),
  catalogue de skills (#17), import d'un autre assistant (#18), jobs serveur
  (#19), routines (#20), jetons API et `scripts/wgd-chat` (#21), dictée (#22),
  PWA téléphone (#23), point d'accès vérifié et docs/SELF-HOSTING.md (#24),
  MQTT (#25), export de trajectoires (#26).
- **Tous éteints par défaut par équipe** (`[modules]` de customer.toml ou
  page superadmin) : runner_chat, browser, procedures, telegram, voice,
  routines, api, mqtt, trajectories, shot ; `[agent] skills`.

## À décider / faire par l'utilisateur

1. Allumer les modules voulus par équipe, puis les essayer en vrai.
2. **Captures (#3)** : installer le service partagé wgd-shot sur le serveur
   (docs/deploy.md « Page screenshots ») : pas fait, attend ton accord.
3. **Pull requests** : connecter le GitHub de l'équipe (installer l'App sur
   son org, `wgd github <id> connect`, `add` des dépôts) : wagulu n'a aucun
   dépôt sur son GitHub aujourd'hui.
4. **wagulu** : depuis #24, son point d'accès compte comme le sien (coûts par
   tâche plus affichés, jetons comptés) ; `wgd byok wagulu set-endpoint` de
   nouveau ferait passer les vérifications (outils, images).
5. Permissions trop larges du jeton/App GitHub (administration, secrets,
   création de dépôts) : à réduire (voir la conversation du 19).
6. Choix par défaut pris par les agents, à confirmer : listés dans chaque
   fiche de docs/BACKLOG.md (« choix par défaut, à confirmer »).
7. Toujours : wagulu en fiches à essayer, puis lagouttedor ; notifications sur
   téléphone ; fiche 04 en vrai.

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
- Intégrer des branches en parallèle : `git add -A` dans un worktree qui a
  un lien `ui/node_modules` l'a commité (corrigé, `.gitignore` couvre les
  liens). Vérifier `git status` après chaque merge (un merge en conflit non
  commité est passé une fois). `tests/agent.mjs` : ne pas résoudre ses
  conflits à la main (des blocs se découpent) ; repartir d'une version saine
  et y insérer les blocs entiers, ou `git merge-file`.
- Chaque worktree a son `target/` (5 à 14 Go) : le disque s'est rempli une
  fois ; effacer le `target/` d'un worktree fini.
- Tests avec Chromium : `env -u LD_LIBRARY_PATH` (sinon glibc incompatible) ;
  `tests/shot.mjs` veut aussi `openssl`, `tests/cp.mjs` `age` et `rsync`.

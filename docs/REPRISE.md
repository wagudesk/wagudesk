# Reprise : où on en est (24 décembre 2026)

Ce fichier sert à reprendre sans relire la conversation.

## État (24 décembre 2026)

**`main` (801f767) est en production depuis le 22 décembre** (`wgd release` :
wgd-cp, wgd-auth, lagouttedor, qa, wagulu). Un passage QA de vérification
(8 testeurs sur `qa`, rapports `qa/runs/2026-12-22-r3-t*`) a confirmé en
production les corrections **#30 à #58 : toutes fermées**.

Ouvertes, trouvées par ce passage (toutes P2) :
- #61 déconnexion : un ancien `wgd_session` remplacé par un nouveau passage
  par `/go` reste valable 14 jours.
- #62 garde-fou des skills importés : un http_fetch dans le même tour qu'une
  lecture du skill part sans confirmation.
- #64 deux onglets avec une machine : l'assistant travaille dans la machine
  temporaire du dernier onglet, sans le savoir.
- #59 tâche recréée sous le même nom : hérite de l'historique de l'ancienne.
- #60 route inconnue sous `/api/v1` : 200 HTML ou 405 vide, pas un 404 JSON.
- #63 carte de page_screenshot sans libellé français.

Espace de travail nettoyé le 24/12 : worktrees et branches des agents
supprimés, scripts QA jetables ignorés (`qa/.gitignore`), `target/` refait.

## À faire par toi

1. **Choix pris à ta place, à confirmer** :
   - #34 : la déconnexion révoque les cookies de ce navigateur (liste
     persistante) ; les chats d'autres équipes ouverts par le même SSO ne
     sont pas coupés ; **pas de HSTS** (toujours absent sur chat, auth, site).
   - #45 : après lecture d'un skill importé, http_fetch (toute méthode),
     browser_open, vm_exec/vm_use, task_start et les connecteurs demandent
     confirmation jusqu'à la fin de la conversation.
   - #49 : un mot de passe vers une adresse http est refusé.
   - #38 : un message non parti reste dans le champ, renvoi à la main.
   - #37 : le toast est en haut à droite.
   - #51 : l'onglet qui a la machine passe avant ; onglet en veille → refus.
   - #53 : favicon des sites = un rond couleur `accent_deep`.
2. Pour tester le reste sur `qa` : une boîte mail, un Dolibarr et une zone
   DNS de test, un bot Telegram, un broker MQTT, l'App GitHub ; une page HTML
   de test (paiement, fichier) sur un site autorisé ; une routine en lecture
   seule dans ws-qa ; un passage QA seul pour les secrets et les membres.
3. Toujours en attente d'avant : connecter le GitHub de wagulu (PR) ;
   coûts de wagulu depuis #24 ; réduire les permissions de l'App GitHub ;
   choix par défaut des fiches de docs/BACKLOG.md ; lagouttedor.

## Prochaines tâches

Corriger #61, #62 puis #64, #59, #60, #63 ; mise en production avec ton
accord ; passage QA de vérification.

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

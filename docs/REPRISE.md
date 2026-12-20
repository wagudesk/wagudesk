# Reprise : où on en est (20 décembre 2026)

Ce fichier sert à reprendre sans relire la conversation.

## État (20 décembre 2026, matin, après la nuit de QA)

**Tout est mergé dans `main` et poussé, mais PAS déployé** : la mise en
production (`wgd --debug release`) a été refusée cette nuit par le
garde-fou automatique de la session, elle attend ton feu vert. Toutes les
suites vertes (agent 1292 ; cp 190 ; git-mcp 97 ; vm-runner 68 ;
auth-logout 16 ; auth-password 6 ; admin-page 27 ; team-page 32 ;
site-tools ; shot 26 ; cargo).

Fait cette nuit :
- **Testeur QA IA** : équipe `qa` sur le serveur (comptes qa-admin,
  qa-member, qa-t1…qa-t8 ; mots de passe dans le gopass local
  `wagudesk/qa/login/…`), kit `qa/` (chartes, aide navigateur, gabarits),
  agent `.claude/agents/qa.md`. 11 testeurs ont tourné ; rapports dans
  `qa/runs/`.
- **29 issues `qa` trouvées et corrigées** (#30 à #58), chacune avec un
  test, commentées « en attente de mise en production » :
  - P1 : #34 déconnexion révoquée côté serveur, #37 toast sur le bouton
    Envoyer, #38 message hors connexion perdu, #40 panique sur texte
    accentué (http_fetch et navigateur ; une panique d'outil ne bloque plus
    la conversation), #44 partages de tâches supprimées, #45 skill importé →
    confirmation des envois vers l'extérieur, #51 deux onglets, #56 (relecture), #57 (P0 : panique du garde-fou des skills, trouvée par la dernière relecture, corrigée), #58 (garde-fou renforcé).
  - P2 : #30 #31 #32 #33 #35 #36 #39 #41 #42 #43 #46 #47 #48 #49 #50 #52
    #53 #54 #55.
- wagulu : les 15 modules allumés ; wgd-shot installé sur le serveur.

## À faire par toi (dans l'ordre)

1. **Mise en production** : `nix develop -c target/debug/wgd --debug release`
   (reconstruire `wgd` d'abord : `nix develop -c cargo build -p wgd`). Elle
   installe le nouveau wgd-cp, passe `auth up` (crée le volume `auth-state`
   de wgd-auth, nécessaire à #34), puis redéploie les équipes.
   Après : une déconnexion puis l'ancien cookie doit donner 401 ;
   `ls -l /var/lib/wgd-auth` dans le conteneur auth (écrit par `app`).
2. Puis fermer #30 à #56 (ou me le demander : je relance un passage QA sur
   `qa` pour vérifier, puis je ferme).
3. **Choix pris à ta place, à confirmer** :
   - #34 : la déconnexion révoque les cookies de ce navigateur (liste
     persistante), pas de déconnexion forcée au déploiement ; les chats
     d'autres équipes ouverts par le même SSO ne sont pas coupés ; pas de HSTS.
   - #45 : après lecture d'un skill importé, http_fetch (toute méthode),
     browser_open, vm_exec/vm_use, task_start et les connecteurs demandent
     confirmation jusqu'à la fin de la conversation.
   - #49 : un mot de passe vers une adresse http est refusé (pas seulement
     signalé).
   - #38 : un message non parti reste dans le champ, renvoi à la main.
   - #37 : le toast est en haut à droite.
   - #51 : l'onglet qui a la machine passe avant ; onglet en veille → refus
     clair plutôt qu'une machine temporaire ailleurs.
   - #53 : favicon des sites = un rond couleur `accent_deep`.
4. Pour tester le reste sur `qa` : une boîte mail, un Dolibarr et une zone
   DNS de test (mail, compta, dns, procédures), un bot Telegram, un broker
   MQTT, l'App GitHub ; une page HTML de test (formulaires de paiement et de
   fichier pour le navigateur) sur un site autorisé.
5. Toujours en attente d'avant : connecter le GitHub de wagulu (PR) ;
   coûts de wagulu depuis #24 ; réduire les permissions de l'App GitHub ;
   choix par défaut des fiches de docs/BACKLOG.md ; lagouttedor.

## Prochaines tâches

Après la mise en production : un passage QA de vérification sur `qa`
(8 testeurs, un compte chacun, voir qa/README.md), puis fermer les issues.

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

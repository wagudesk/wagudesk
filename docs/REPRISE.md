# Reprise : où on en est (pause du 2026-12-12)

Mis en pause en plein lot « Plus tard » de l'audit de l'interface (artefact :
https://claude.ai/artifact/CKxDi84uxjvQN57PrspNu3). Ce fichier sert à reprendre
sans relire la conversation.

## État des branches

| Où | Quoi | État |
|---|---|---|
| `main` (`9954a6d`) | lots UI-1 et UI-2 de l'audit, VM serveur (lot 4), notifications (01), Planifiées gérables (02) | poussé, **déployé** le 2026-12-12 (lagouttedor, wagulu ; VM serveur allumée pour wagulu seulement) |
| `wip/ui-3` (`e82f3d8`) | « Plus tard » : 1C/4C page « Activité », 3C page par tâche, 2C compte rendu + 9C déroulé dans le panneau, 6C sous-agent à côté | commité, testé (agent 406/406 avec Chromium), **pas mergé, pas poussé** |
| `wip/ui-3-push` (au-dessus de `wip/ui-3`) | 5C Web Push | **fini** (le commit WIP remplacé), testé (agent 423/423 avec Chromium), **pas mergé, pas poussé** |

## 5C Web Push : fait

Fait :
- `agent/src/push.rs` : clé VAPID créée une fois et gardée en base
  (`wgd_agent.push_vapid`), abonnements par appareil (`wgd_agent.push_subs`,
  états voulus), envoi chiffré (RFC 8291, crate `web-push-native`) à chaque
  notification (`notify.rs on_finish`), sans le texte du résultat ; 404/410
  supprime l'abonnement ; endpoints limités aux services de push
  (`PUSH_HOSTS` en ajoute ; `http://hôte` pour un faux service de test).
- Routes : `GET /api/v1/push`, `POST /push/subscribe`, `/push/unsubscribe`, `/push/test`.
- Tests unitaires (3) verts ; `tests/agent.mjs` : un faux service de push,
  la notification **déchiffrée** côté appareil (titre, « Échec », lien), le
  filtre par état, le 410, le test, la désinscription, la reprise d'un
  appareil par un autre compte, 10 appareils au plus : verts.
- UI : `ui/static/push-sw.js` (affiche, ouvre le fil au clic, contrôle les
  pages tout de suite), `PushSettings.svelte` (« Sur cet appareil » dans
  l'onglet Notifications ; au moins un état coché).
- Après relecture : pas de redirection suivie, port 443 seulement ; un
  endpoint ne change de compte qu'avec les mêmes clés ; 10 appareils par
  compte (le plus ancien part) ; envoi en parallèle ; rien pour qui n'est
  plus membre ; la page coupe l'appareil avant « Se déconnecter » ; textes
  en « vous ».

Reste : un essai réel sur un téléphone après déploiement (iPhone : PWA
ajoutée à l'écran d'accueil d'abord).

## Ce qui reste du lot « Plus tard »

- **7C éditeur complet** : onglets multiples, état git dans l'arborescence, vue
  des différences avant commit (Editor.svelte, opérations dans `agent/vm-web/ops.js`).
- **10C mémoire en fiches, version complète** (décision de l'utilisateur) :
  nouveau format des fichiers de mémoire, migration, modification par fiche via
  propositions. À concevoir d'abord (écrire la proposition dans docs/MEMORY.md
  et la faire valider) : c'est le plus gros morceau.
- 8C terminal serveur : **refusé** (D3 reste). 1C/4C : fait (« Activité »).

Ensuite : merger `wip/ui-3` (+ push) dans `main`, pousser, déployer avec OK.

## Comment tester

```sh
nix develop -c cargo build -p wgd-agent && (cd ui && nix shell nixpkgs#nodejs -c npm run build)
# agent + navigateur (Chromium et puppeteer-core : chemins locaux, voir la mémoire du projet)
env -u LD_LIBRARY_PATH WGD_AGENT_BIN=target/debug/wgd-agent AGENT_UI_DIR=ui/build SHOTS=/tmp/shots \
  CHROMIUM=<chromium> PUPPETEER=<puppeteer-core>/lib/esm/puppeteer/puppeteer-core.js \
  nix shell nixpkgs#nodejs nixpkgs#postgresql -c sh -c 'unset LD_LIBRARY_PATH; node tests/agent.mjs'
# VM serveur (vraie VM sous Bun)
(cd runner && bun install); VM_IMAGE=<alpine-dev.erofs> nix shell nixpkgs#nodejs nixpkgs#postgresql nixpkgs#bun -c node tests/vm-runner.mjs
# espace de code dans Chromium, sur la pile locale (wgd --debug up wagulu d'abord)
CHROMIUM=… PUPPETEER=… tests/workspace-browser.sh wagulu esteban
```

## Pièges notés

- Ne jamais modifier le dépôt pendant `wgd release` : les images sont faites
  depuis l'arbre de travail (une étiquette `-dirty` = des changements non
  commités sont partis). Déployer depuis un `main` propre.
- `cargo test` ne reconstruit pas le binaire : `cargo build` avant les tests
  de bout en bout.
- La VM de l'espace de code est Alpine : `find` de BusyBox (pas de `-printf`),
  et une écriture vide sans stdin (corrigé dans `ops.js`).
- Le faux modèle des tests : un identifiant par réponse (sinon des messages
  en double cassent la page) ; un modèle en échec est réessayé 3 fois (~10 s).

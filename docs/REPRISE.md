# Reprise — état au 2026-12-10 (fin de session, crédits épuisés)

Fichier de passation pour la prochaine session. À supprimer une fois repris.

## 1. Sur `main` (poussé, `67e1adf`)

- **IronClaw retiré** du repo : wgd-agent sert `/` (les anciennes adresses
  `/v2/…` redirigent en 308). Docs à jour (README, PROJECT.md, deploy.md,
  CONTROL-PLANE.md) ; AGENT.md et AGENT-SPEC.md gardés comme historique.
- **Route publique `mcp-<id>.<domaine>` supprimée** : les MCP ne sont
  joignables que dans la stack. Pas encore en prod : effet au prochain
  `wgd deploy`.
- **Une seule confirmation** : le gate de l'interface (bouton) est la seule
  confirmation, plus de « tu confirmes ? » dans le texte (persona,
  descriptions et réponses des outils). Écritures compta ajoutées au gate
  (`+confirmed=true` ; les règles `=valeur` acceptent les booléens).
- **Décisions prises** : control plane **complet** (CONTROL-PLANE.md, D1–D6
  de ce doc encore ouvertes) ; tâches en fond / sous-agents / planifiées /
  VM serveur : conception **validée** dans `docs/BACKGROUND.md` (D1–D6
  prises ; D4 : **pas de plafond en prix par tâche** pour l'instant).
- **Tests hors stack sur `main`** : `tests/agent.mjs` 100/100,
  `dns-mcp` 33/33, `llm-mcp` 41/41. **Pas lancés jusqu'au bout** :
  `git-mcp` (relancer avec un chemin absolu :
  `MCP_GIT_BIN=$PWD/mcp/git/target/release/mcp-git`, un chemin relatif
  casse le hook pre-receive), `mail-mcp.sh`. Tests de stack (step2-gateway,
  auth-sso, persona, backup) : pas de stack `wagulu` en local
  (`.data/customers/` n'a que `lagouttedor`, qui tourne encore avec
  l'ancien conteneur IronClaw).

## 2. Cinq branches de travail en cours (poussées, **à ne pas merger telles quelles**)

Faites par des agents en parallèle, arrêtées en cours de route : un commit
« WIP » chacune, ni finies, ni entièrement testées, ni relues. Pas compilées
après l'arrêt.

| Branche | Base | Contenu | Où l'agent en était |
|---|---|---|---|
| `wip/agent-quality` | 7db58d4 | TODO « qualité de l'agent » : persona, encart d'amélioration (→ issue GitHub), `list_tools`, outil HTTP (`fetch.rs`), outils intégrés (`builtin.rs`), UI des permissions (`routes/confirmations/`) | attendait son build pour le test de bout en bout |
| `wip/chat-ux` | 7db58d4 | TODO « ergonomie du chat » : envoyer maintenant, modes ouvert/normal/compact (`prefs.svelte.js`), panneau latéral (`Panel.svelte`), pièces jointes binaires (`files.rs`) | relançait captures et tests |
| `wip/vm-tools` | **3a97121** | TODO « VM » : `vm_put`/`vm_get`/`vm_exec_background` (`vm/files.rs`, `vm-web/ops.js`), réglages de la VM, éditeur (`Editor.svelte`), `tests/vm-ops.mjs` | attendait son build |
| `wip/deploy-local-images` | **3a97121** | build des images une fois en local, envoi au serveur de celles qui manquent (`cp/src/images.rs`, `stack/images.yml`), dry-run | attendait le build local des images |
| `wip/background-lot1` | 67e1adf | lot 1 de BACKGROUND.md : runs durables, statut des tâches, `/api/v1/events` et `/api/v1/tasks`, vue « Tâches » (`tasks.rs`, `Tasks.svelte`) | en était à la route et à l'entrée dans le layout |

Pour reprendre :
- `wip/vm-tools` et `wip/deploy-local-images` partent de l'ancien
  `3a97121` : les rebaser sur `main` (conflits probables dans TODO.md et
  docs/PROJECT.md).
- `wip/chat-ux` et `wip/background-lot1` touchent tous deux `run.rs`,
  `api.rs` et le layout de l'UI (« envoyer maintenant » vs statut des runs ;
  panneau latéral vs vue Tâches) : les fusionner ensemble, à la main.
- Pour chaque branche : relire le diff, compiler, faire passer les tests
  (`cargo test`, `tests/agent.mjs`, `bun run build` dans `ui/`), finir ce
  qui manque (le brief de chaque agent est dans le commit et ci-dessus),
  puis merger sur `main`.
- Les worktrees locaux sont encore dans `.claude/worktrees/` (machine
  d'Esteban) ; les branches poussées suffisent pour reprendre ailleurs.

## 3. Ensuite (TODO.md)

1. Finir et merger les branches ci-dessus.
2. Déployer wgd-agent en prod (wagulu), puis migrer lagouttedor ; nettoyer
   les anciens conteneurs et images IronClaw sur quizz-vps.
3. Sauvegardes en ligne (bucket Infomaniak, clés gopass, `wgd backup install`).
4. Lots 2 à 4 de `docs/BACKGROUND.md`.

## 4. Pratique

- Le remote `origin` est en HTTPS sans identifiants : pousser par SSH
  (`git push git@github.com:wagudesk/wagudesk.git …`) ou
  `git remote set-url origin git@github.com:wagudesk/wagudesk.git`.
- `nix develop -c cargo …` pour Rust ; `nix shell nixpkgs#bun -c bun …`
  pour `ui/` ; `nix shell nixpkgs#nodejs nixpkgs#postgresql -c node
  tests/agent.mjs` (après `cargo build --release` de `agent/`).
- `ssh quizz-vps` = `debian@179.237.71.173` (clé `~/.ssh/id_ed25519`).
- Aucune action sur le serveur sans accord explicite d'Esteban.

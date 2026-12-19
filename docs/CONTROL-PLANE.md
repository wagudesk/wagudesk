# Étape 3 : le control plane sur le serveur

État au 2026-12-10 : **D1 à D6 décidées** (les recommandations, §8).
**Phases 1 et 2 codées, testées et installées sur quizz-vps** (§10).
Sur main : phases 3 (secrets de l'équipe) et 4 (équipes depuis la page
superadmin) codées et testées ici (`tests/cp.mjs`), pas installées ; le
GitHub de l'équipe au §11, la suite au §12.

## 1. Pourquoi

Aujourd'hui, toute action qui change une équipe passe par `wgd` sur le
laptop de l'opérateur, parce que lui seul a :

- les **secrets** (gopass `wagudesk/…`) : clés OpenRouter des équipes,
  mots de passe de la passerelle, bearers MCP des membres, mots de passe mail,
  jeton DNS, clés age des workspaces, PAT GitHub de l'org ;
- le **droit d'agir** sur le serveur : `ssh quizz-vps` (groupe docker),
  `rsync`, rechargement du Caddy de l'hôte ;
- le **PAT GitHub** qui crée les dépôts `ws-<id>` et enregistre les clés
  de déploiement.

Les pages web (wgd-auth) ne peuvent donc rien faire de ce qui touche à
la stack d'une équipe. Ce qui est bloqué :

| Besoin (TODO) | Pourquoi c'est bloqué |
|---|---|
| BYOK (clé OpenRouter de l'équipe) | la clé est dans `secrets.env` de la stack, écrit par `wgd deploy` ; il faut le réécrire et redémarrer l'agent (et mcp-site, mcp-llm, qui l'ont aussi) |
| Membres : ajouter, retirer, changer le rôle | `wgd sync-users` et `connect-mcp` : `users.caddy`, fichier de wgd-auth, `members.json` de l'agent, bearers MCP dans gopass, `users.json` des serveurs MCP |
| Secrets de l'équipe en libre-service (mail, DNS, hébergement) | dans gopass et dans `secrets.sops.yaml` (clé age sur le laptop) |
| Ajouter un site | nouveau dossier Hugo dans le workspace, nom d'hôte, route du Caddy de l'hôte |
| GitHub perso (projets perso) | dépôts et clés de déploiement créés avec le PAT de l'org |
| Créer, modifier, supprimer une équipe (superadmin) | `new-customer` + `deploy` + `connect-mcp`, tout sur le laptop |

## 2. Le principe

Un service **`wgd-cp`** tourne sur le serveur. Il fait ce que `wgd` fait
aujourd'hui depuis le laptop, avec ses propres secrets. Le laptop
devient un client.

```
 navigateur ──> wgd-auth (/admin, /team/<id>)
                  │  qui ? (session signée)        ┌──────────────┐
                  └── API wgd-cp (clé + adresse) ─>│   wgd-cp     │── docker compose (stacks)
                                                   │ (serveur)    │── Caddy de l'hôte
 laptop: wgd ── ssh quizz-vps wgd … ──────────────>│              │── GitHub (dépôts, clés)
                                                   │  coffre de   │── wgd-llm (config)
                                                   │  secrets     │── wgd-agent (membres)
                                                   └──────────────┘
```

- **Même code.** `wgd-cp` est le binaire `wgd` lui-même, en mode
  `wgd serve`. Les commandes actuelles (`deploy`, `sync-users`,
  `connect-mcp`…) deviennent des fonctions appelées soit par la CLI, soit
  par l'API. Pas de deuxième implémentation.
- **Les fichiers de config restent dans git.** `customer.toml` est déjà
  dans le dépôt `ws-<id>`. `wgd-cp` le modifie par un commit (auteur :
  la personne qui a agi), ce qui donne l'historique et le retour en
  arrière pour rien. **Décision D4.**
- **Les secrets vont dans un coffre sur le serveur** (§4), plus dans
  gopass. gopass devient une copie de secours, exportée à la demande.

## 3. Où et comment tourne wgd-cp

**Décision D1 : sur l'hôte (recommandé) ou dans un conteneur.**

- **Recommandé : un service systemd sur l'hôte**, utilisateur `wgd`
  (groupe docker), avec un seul droit sudo : recharger Caddy. Il a déjà
  tout ce que `wgd deploy` utilise par SSH : docker compose, le Caddy de
  l'hôte, `/opt/wagudesk`. Durcissement systemd (`ProtectSystem=strict`,
  `ReadWritePaths=/opt/wagudesk /var/lib/wgd`, `NoNewPrivileges`…).
- Autre option : un conteneur avec le socket docker. Mêmes droits réels
  (le socket docker vaut root), plus de plomberie pour Caddy et rsync.
  Rien à y gagner.

**API.** HTTP sur `172.30.250.1:8100` (la passerelle du réseau
`wagudesk-auth`), joignable seulement depuis wgd-auth. Même schéma que
l'API d'admin de wgd-llm : clé `X-Wgd-Cp-Key` (gopass
`wagudesk/auth/cp-key`) **et** adresse source 172.30.250.10. Rien de
public. Le pare-feu de l'hôte refuse 8100 sur les autres interfaces.

**Qui décide.** wgd-auth dit seulement *qui* agit (l'e-mail de la
session). **wgd-cp vérifie lui-même** le droit : il tient la liste des
équipes, des membres et des rôles (c'est lui qui écrit le fichier des
utilisateurs de wgd-auth). Une requête est donc
`{acteur, équipe, action, paramètres}`. Si wgd-auth était compromis, il ne
pourrait agir qu'au nom d'un e-mail réel, dans les droits de cet e-mail.

**Le laptop.** `wgd <commande>` lance `ssh quizz-vps wgd <commande>` :
l'authentification reste la clé SSH, il n'y a pas de nouveau point
d'entrée. Les commandes purement locales (`up`, `down`, `status` des
stacks locales) restent locales. **Décision D5.**

**Les tâches longues.** Un déploiement prend une à trois minutes. L'API
répond tout de suite avec un numéro de tâche. La tâche tourne en
arrière-plan, une à la fois par équipe, avec ses lignes de log gardées.
La page affiche l'état et le redemande toutes les 2 s jusqu'à la fin.

## 4. Les secrets

**Décision D2 : un coffre en fichiers age (recommandé) ou OpenBao.**

Recommandé : `/var/lib/wgd/secrets/`, un fichier par secret, chiffré avec
age pour deux destinataires :

1. la **clé du serveur**, dans un credential systemd
   (`LoadCredentialEncrypted=`, lié au TPM s'il y en a un, sinon à
   `/var/lib/systemd/credential.secret`) ;
2. la **clé de l'opérateur** (sa clé age personnelle), pour pouvoir tout
   relire et exporter depuis le laptop sans le serveur.

Les chemins reprennent ceux de gopass (`<id>/openrouter/key`,
`<id>/mail/<compte>`…), donc la migration est une copie. Une commande
`wgd secrets export` refait le gopass du laptop.

OpenBao (fork libre de Vault) apporterait des droits fins et des baux,
mais c'est un service de plus à faire tourner, déverrouiller et
sauvegarder, pour un seul client (wgd-cp). Pas maintenant.

Ce que ça change honnêtement : le serveur a **déjà** en clair ce qu'il
faut pour faire tourner les stacks (`customer.env`, `secrets.env`, la clé
de gestion OpenRouter dans wgd-llm, la clé Stripe). Les nouveautés sur le
serveur sont :

- **le PAT GitHub de l'org.** Il faut le remplacer par une **GitHub App**
  (jetons d'une heure, droits par dépôt, révocable sans toucher au
  reste). **Décision D6** ;
- **les clés age privées des équipes.** Voir D3, c'est le point
  délicat.

**Décision D3 : les sauvegardes.** Aujourd'hui une sauvegarde est
chiffrée pour la clé age du workspace de l'équipe, **que seul le laptop
a**. C'est ce qui rend les sauvegardes illisibles pour le serveur et le
bucket. Or cette même clé ouvre `secrets.sops.yaml`, que le libre-service
devra modifier depuis le serveur.

- **Recommandé : séparer les deux usages.** Chaque équipe reçoit une
  nouvelle **clé de sauvegarde**, dont la partie privée reste hors du
  serveur (gopass de l'opérateur, plus une copie hors ligne). La clé
  actuelle du workspace reste pour sops, et le serveur la détient. Les
  sauvegardes restent illisibles depuis le serveur.
- Autre option : le serveur garde aussi la clé de sauvegarde. C'est plus
  simple, mais une fuite du serveur ouvre alors aussi les sauvegardes.

## 5. Ce que l'API permet (et à qui)

| Action | Qui | Ce que fait wgd-cp |
|---|---|---|
| Voir l'équipe | admin d'équipe, superadmin | lecture (déjà fait côté LLM) |
| Ajouter ou retirer un membre, changer un rôle | admin d'équipe, superadmin | commit dans `customer.toml`, puis `sync-users` et `connect-mcp` pour ce membre, puis le fichier de wgd-auth |
| Mot de passe de la passerelle | le membre lui-même | `set-password` + `sync-users` |
| BYOK : poser ou retirer sa clé OpenRouter | admin d'équipe | vérifie la clé (un appel à OpenRouter), la range dans le coffre, réécrit `secrets.env`, redémarre l'agent ; dit à wgd-llm « BYOK » (plus de gestion de limite, pastille de crédit cachée, packs non proposés) |
| Secrets de l'équipe (mail, DNS, compta ; hébergement plus tard) | admin d'équipe | **écriture seule** : un secret n'est jamais réaffiché, seulement remplacé ou supprimé ; ensuite redémarrage du service concerné (§9, phase 3) |
| Ajouter un site | admin d'équipe, dans la limite de l'équipe | dossier Hugo dans le workspace (commit), nom d'hôte `<site>-<id>.<domaine>`, route du Caddy de l'hôte, premier build |
| GitHub de l'équipe | admin d'équipe | l'App GitHub de wagudesk installée sur l'org (ou le compte) de l'équipe ; ses dépôts choisis deviennent des `[[git.repos]]` (`owner`), joints par mcp-git en HTTPS avec un jeton d'installation (`cp/src/gh_app.rs`) |
| Créer une équipe | superadmin | `new-customer` + `deploy` + `sync-users` + `connect-mcp`, en une tâche |
| Modifier une équipe (nom, modules, forfait) | superadmin | commit dans `customer.toml` + redéploiement |
| Supprimer une équipe | superadmin, en tapant l'identifiant pour confirmer | sauvegarde d'abord, puis arrêt, retrait du Caddy de l'hôte, des clés (OpenRouter, wgd-llm, GitHub) ; le dépôt est **archivé**, pas supprimé ; les données sont gardées 30 jours puis effacées |

Chaque action écrit une ligne d'audit (journald, donc Grafana) et une
entrée dans l'historique de l'équipe, affiché sur les pages.

## 6. Ordre de construction

Chaque phase est livrable et testable seule.

1. **Fondations.**
   - `wgd serve`, le coffre, `wgd secrets migrate` (gopass vers le
     serveur, par ssh stdin) et `wgd secrets export` ;
   - les commandes du laptop passent par `ssh quizz-vps wgd …` ;
   - aucune page ne change.

   *Test : un déploiement complet lancé depuis le serveur donne la même
   stack qu'avant.*
2. **Membres et BYOK** : sur la page d'équipe et la page superadmin.
3. **Secrets de l'équipe en libre-service**, avec la séparation de la
   clé de sauvegarde (D3). *Fait sans toucher sops : les secrets lus par
   la stack sont dans le coffre (§9, phase 3) ; D3 reste à faire avant de
   mettre les sauvegardes en ligne.*
4. **Équipes depuis la page superadmin** : créer, modifier, supprimer.
5. **Ajouter un site**, avec une limite par équipe (gratuit pour
   l'instant).
6. **GitHub de l'équipe**, via la GitHub App (D6) : codé et testé en local (2026-12-10), l'App reste à créer (§11).

La phase 1 est la plus grosse : sortir la logique de `wgd` des
`println!` et des appels gopass directs, pour qu'elle tourne pareil en
CLI et en service.

## 7. Risques

- **Le serveur devient le point sensible.** Aujourd'hui, prendre le
  serveur ne donne ni le PAT GitHub ni les clés age. Après, si. C'est
  atténué par la GitHub App (D6), la clé de sauvegarde hors serveur (D3)
  et le chiffrement du coffre (D2), mais le risque reste réel. C'est le
  prix du libre-service.
- **Un seul serveur.** Si quizz-vps tombe, le libre-service tombe aussi
  (comme les stacks). La copie gopass (`secrets export`) permet de
  repartir d'un autre serveur avec `wgd` sur le laptop.
- **Écritures concurrentes** : le laptop et la page sur la même équipe.
  Une tâche à la fois par équipe (verrou dans wgd-cp), et les commits
  dans `customer.toml` échouent proprement si le dépôt a bougé.

## 8. Décisions (prises le 2026-12-10)

| | Question | Décision |
|---|---|---|
| D1 | wgd-cp sur l'hôte ou en conteneur | hôte, service systemd durci |
| D2 | coffre de secrets | fichiers age (clé serveur + clé opérateur) |
| D3 | sauvegardes | nouvelle clé de sauvegarde par équipe, privée hors serveur |
| D4 | où vit la config des équipes | `customer.toml` dans `ws-<id>`, modifié par commit |
| D5 | le laptop | client via `ssh quizz-vps wgd …` |
| D6 | GitHub sur le serveur | GitHub App plutôt que le PAT de l'org |

## 9. Ce qui est codé

- **Secrets** (`cp/src/secrets.rs`) : gopass sur le laptop, coffre age sur le
  serveur (`[server] vault`), mêmes chemins. Chaque fichier est chiffré pour
  la clé du serveur et la clé de l'opérateur (`.recipients`).
  `wgd secrets init|migrate|export` (et `import`/`dump`, appelées par ssh).
- **Mode serveur** (`[server] local = true`) : ce que `wgd` fait par SSH
  s'exécute sur place (`sh -c`, rsync local) ; aucune image n'est construite
  là (`deploy --images …`, sinon vérifiées présentes).
- **Laptop client** (`[deploy] cp = true`, opt-in) : `sync-users`,
  `connect-mcp`, `persona` (`--remote`), `member`, `byok`, `set-password`,
  `mail-password`, `dns-token`, `llm`, `site` passent par
  `ssh <ssh> wgd …`. `deploy` construit et envoie les images ici, rsync
  `stack/` vers `cp_root`, puis lance le déploiement là-bas.
- **Membres et BYOK** (`cp/src/team.rs`) : `wgd member <id> add|remove|role`
  (n'importe quelle adresse : `sso_domain` n'est plus qu'une
  information ; commit dans `customer.toml`, auteur = qui agit, puis sync-users +
  connect-mcp ; le bearer MCP d'un membre retiré est supprimé, et sa
  mémoire perso `repos/users/<login>.git` déplacée dans
  `repos/users/.departed/<login>-<date>.git`, effacée après 30 jours par
  mcp-git, ses fils par l'agent : docs/MEMORY.md lots 5 et 6),
  `wgd byok <id> set|remove` (clé vérifiée chez OpenRouter, `secrets.env` et
  le modèle réécrits, agent/mcp-site/mcp-llm recréés, retour en arrière si
  l'application échoue). `wgd byok <id> set-endpoint` (stdin : la clé, puis
  `url:` et `model:`) : un point d'accès OpenAI-compatible de l'équipe
  (coffre `<id>/llm/endpoint`, vérifié avant d'être gardé : clé, modèle,
  appel d'outil, lecture d'image, voir [SELF-HOSTING.md](SELF-HOSTING.md)) ;
  l'agent et la lecture d'images l'utilisent, wgd-llm traite l'équipe comme
  BYOK (pas de crédit wagudesk), l'agent ne compte pas de coût
  (`LLM_OWN=1`) ; `remove` revient au défaut. En prod pour wagulu
  depuis le 2026-12-11 (mammouth.ai, `claude-fable-5.1`). `wgd member <id> github <email> [login]` et
  `add --github` : le compte GitHub du membre (`github = "<login>"` dans
  `customer.toml`). `cp/src/gh_sync.rs` invite ce compte comme
  collaborateur (écriture) du dépôt `ws-<id>` avec le PAT de l'org, et
  retire l'accès quand le membre part ou que le compte change. Seuls les
  comptes que wgd a invités lui-même sont retirés (`managed` dans le
  `github.json` de l'équipe). Un compte qui avait déjà accès (propriétaire
  de l'org, ajout à la main) n'y entre jamais, même si un membre le nomme :
  GitHub répond 204 au lieu de 201, et wgd ne l'invite pas (corrigé le
  2026-12-10 : avant, tout compte nommé était marqué comme géré, donc
  retirable). Les `github.json` écrits avant gardent la liste d'alors :
  `managed: ["westixy"]` sur wagulu, sans effet car un propriétaire n'est
  pas un collaborateur direct. L'état (invité, accès) est relu chez
  GitHub toutes les 5 min au plus. Un compte inconnu de GitHub est refusé
  tout de suite (422). Historique : `.data/customers/<id>/history.jsonl`
  et une ligne `audit {…}` sur stderr.
- **API** (`wgd serve`, `cp/src/serve.rs`) : clé + adresse source, droits
  revérifiés, une tâche à la fois par équipe (409), log de la tâche.
- **GitHub de l'équipe** (`cp/src/gh_app.rs`) : §11.
- **Pages** (`ui/auth`, l'API de wgd-auth `api.rs`, `CP_URL`/`CP_KEY`) :
  membres modifiables (avec leur compte GitHub et son état) et clé de
  l'équipe sur la page d'équipe et la page
  superadmin, bandeau de tâche redemandé toutes les 2 s.
- **wgd-llm** : une équipe `byok` n'a ni limite, ni crédit, ni packs, ni
  preset ; le chat cache la jauge.

### Phase 3 : secrets de l'équipe (codée, testée ici)

- **Ce qui est réellement lu.** Les secrets que la stack utilise ne sont
  pas dans `secrets.sops.yaml` (créé par `new-customer`, jamais relu par
  aucun code) mais dans le coffre, aux chemins de gopass :
  `<id>/mail/<compte>`, `<id>/dns/<fournisseur>`, `<id>/dolibarr-api-key`.
  Le libre-service écrit donc là, comme `wgd mail-password` et
  `wgd dns-token`. **sops n'est pas touché**, le serveur n'a pas besoin de
  la clé age du workspace pour ça : D3 n'est pas un prérequis de cette
  phase (voir la remarque plus bas).
- `wgd team-secret <id> set|remove <mail <compte>|dns|compta>` (valeur sur
  stdin, une ligne, 4096 caractères au plus, espaces gardés) : rangé dans
  le coffre, puis `secrets.env` réécrit et **seul** le service concerné
  recréé (`mcp-mail`, `mcp-dns`, `mcp-compta`) ; si ça échoue, la valeur
  d'avant est remise. Historique `secret.set` / `secret.remove` (quel
  secret, par qui, jamais la valeur).
- Les emplacements viennent de `customer.toml` : une ligne par boîte
  `[[mail.accounts]]`, DNS si le module est actif (ou des zones listées),
  compta de même. Le libre-service ne crée ni boîte ni zone : il remplit
  les secrets de ce que l'opérateur a configuré.
- API : `POST /v1/teams/<id>/secrets {by, kind, account, value}` et
  `/secrets/remove` (admin d'équipe ou superadmin) ; `GET` donne pour chaque
  emplacement `set: true|false`, jamais la valeur. Page d'équipe et page
  superadmin : panneau « Secrets de l'équipe » (renseigner, remplacer,
  supprimer). wgd-auth ne journalise pas la valeur.
- **Pas fait : « hébergement ».** `secrets.example.yaml` prévoit
  `site.deploy` (SFTP/FTP/rsync vers un hébergement externe), mais rien ne
  le lit : il n'y a pas de déploiement vers un hébergement externe. À
  ajouter quand cette fonction existera (même mécanisme, un emplacement de
  plus).
- **Questions ouvertes (non bloquantes).** (1) Une boîte personnelle
  (`owner`) : son propriétaire devrait-il pouvoir poser son propre mot de
  passe sans être admin ? Aujourd'hui, seuls les admins (comme écrit au
  §5). (2) Vérifier la valeur avant de la garder (connexion IMAP, appel à
  l'API DNS), comme pour BYOK ? Pas fait : une valeur fausse se voit à
  l'usage (l'outil répond « non connecté »).
- **Remarque sécurité (D3), voir aussi la phase 4.** `wgd secrets migrate` copie tout
  `<prefix>/` dans le coffre, donc aussi `<id>/age`, la clé qui chiffre les
  sauvegardes. Le serveur peut donc déjà lire les sauvegardes, ce que D3
  voulait éviter. Les sauvegardes ne sont pas encore en ligne : à régler
  avant (nouvelle clé de sauvegarde par équipe, hors coffre, et
  `migrate` qui l'exclut), indépendamment du libre-service.

### Phase 4 : équipes depuis la page superadmin (créer, modifier : codé, testé ici ; supprimer : §12.1)

- **Créer** : `wgd team <id> create --name … --domain … [--admin <e-mail>
  --admin-name <nom>] [--memory files|cards]` = `new-customer` (le premier admin écrit dans
  `customer.toml` avant le premier push, commit au nom du superadmin),
  puis avec `--remote` : `deploy`, `sync-users`, `connect-mcp`, en une
  tâche. API `POST /v1/teams {by, id, name, domain, admin_email,
  admin_name}` (superadmins), vérifiée d'abord (identifiant, équipe déjà
  là, nom, domaine, adresse du premier admin) ; une seule création à la
  fois (chacune prend le premier numéro libre, 1 à 249 : réseau
  172.30.<n>.0/24 et port base+n ; jamais celui d'une équipe encore là, ni
  le 250 de wgd-auth ; `new-customer` du laptop passe aussi par le serveur,
  qui numérote). Page superadmin :
  bouton « Nouvelle équipe », la tâche suivie (`GET /api/admin?task=`)
  jusqu'à la nouvelle équipe affichée.
- **Images** : wgd-cp ne construit jamais. Il déploie avec les images que
  l'équipe tourne déjà (son `customer.env` sur le serveur) ou, pour une
  nouvelle équipe, celles de l'équipe déployée en dernier. Une version
  plus récente arrive au prochain `wgd deploy` lancé depuis le laptop.
- **Sur le serveur** : la clé age de l'équipe est faite par wgd (plus
  besoin d'`age-keygen`) ; sans `sops`, `secrets.sops.yaml` est sauté
  (rien ne le lit). Les clés de la nouvelle équipe sont dans le coffre ; le
  laptop les a après `wgd secrets export`, et son état local avec
  `wgd restore <id>` s'il en a besoin.
- **Modifier** : `wgd team <id> set [--name] [--module code|runner|mail|compta|dns=on|off]… [--memory cards|files]
  [--monthly-usd <n>|default]` : commit dans `customer.toml`, puis
  redéploiement avec les mêmes images. « Forfait » = l'allocation IA
  mensuelle `[llm] monthly_usd` (de plus de 0 à 1000 $ ; vide = celle de
  `wagudesk.toml`). API `POST /v1/teams/<id>/settings` (superadmins), page
  superadmin : panneau « Réglages de l'équipe ». La mémoire en fiches
  (`[agent] memory`, `--memory`, API `{"memory": "cards"|"files"}`, pas encore
  de bouton dans la page) : docs/PROJECT.md §11b « Memory as cards » (le
  passage et le retour, équipe par équipe). Les boîtes mail et zones
  DNS restent réglées par l'opérateur dans `customer.toml`.
- **Échec en route** : si la création échoue après `new-customer` (dépôt
  et état faits), la recréer est refusée (l'équipe existe) ; on finit par
  un « Réglages » (qui redéploie) ou `wgd deploy <id>` depuis le laptop.
- Historique `team.create`, `team.settings` ; `GET /v1/teams/<id>` donne
  aussi `modules`, `monthly_usd`, `superadmin`.
- **Pas codé : supprimer.** La conception laisse des choix ouverts
  (§12.1).

## 10. Installation sur quizz-vps (à faire ensemble)

Choix faits à l'installation (2026-12-10) : wgd-cp tourne sous
l'utilisateur SSH (`debian`), le même que les commandes passées par SSH
(un seul propriétaire pour `/opt/wagudesk` ; le groupe docker vaut root de
toute façon) ; la clé du coffre est un fichier 0400 de cet utilisateur,
`/etc/wagudesk/vault-key` (`[server] identity`), lu pareil par le service
et par SSH (un credential systemd ne serait pas lisible par SSH). Pas de
règle de pare-feu : `172.30.250.1:8100` n'est joignable que de l'hôte et
des conteneurs, et wgd-cp ne répond qu'à `172.30.250.10` avec sa clé.

Chaque étape, depuis le laptop, avec accord :

0. `wgd server install show` : le `wagudesk.toml` du serveur et l'unité
   systemd, sans rien toucher.
1. `wgd server install binary` : wgd statique (musl, `build/Dockerfile --target host-wgd`)
   dans `/usr/local/lib/wagudesk/wgd`, l'enveloppe `/usr/local/bin/wgd`
   (`--root /opt/wagudesk/cp`), `/etc/wagudesk` (0700).
2. `wgd server install config` : `wagudesk.toml` du serveur (`[deploy] cp`
   retiré, `[server] local, vault, identity, listen, allow_from`) et
   `stack/` dans `/opt/wagudesk/cp`.
3. Une clé age de l'opérateur (gopass `wagudesk/operator/age`), puis
   `ssh quizz-vps wgd secrets init --operator <age1…>` (crée la clé du
   serveur), puis `wgd secrets migrate` (gopass → coffre, `.data/customers`
   → `cp_root`).
4. `wgd server install service` : l'unité `wgd-cp` (durcie, User = SSH),
   activée, `/health` vérifié.
5. `[deploy] cp = true` dans le `wagudesk.toml` du laptop, puis
   `wgd auth up --remote` : il rapatrie d'abord les secrets du serveur
   (dont `auth/cp-key`, créée par wgd-cp) et les workspaces, puis donne
   `CP_URL`/`CP_KEY` à wgd-auth.
6. Vérifier : un membre de test ajouté puis retiré depuis la page d'équipe,
   un `wgd deploy <id>` passé par wgd-cp.

Ensuite, à chaque mise à jour : `wgd --debug release` (`docs/deploy.md`,
`cp/src/release.rs`) fait les étapes 1, 2 et 4 si le binaire, la config
ou l'unité ont changé, puis 5, puis redéploie les équipes une à une, avec
leurs vérifications. `wgd server install binary` redémarre aussi wgd-cp
s'il tourne.

Retour arrière : `[deploy] cp = false` sur le laptop (gopass reste à jour
par `wgd secrets export`), `systemctl disable --now wgd-cp`.

## 11. Le GitHub de l'équipe (l'App wagudesk)

Codé et testé en local le 2026-12-10 (`cp/src/gh_app.rs`, `tests/cp.mjs`
avec un faux GitHub, `tests/git-mcp.mjs` pour le HTTPS à jeton).

- **Connexion** : sur la page d'équipe, « Connecter GitHub » mène à
  `github.com/apps/<slug>/installations/new?state=…` (état signé par
  wgd-auth : l'équipe, qui, 30 min). L'admin installe l'App sur son org ou
  son compte et choisit les dépôts qu'elle voit. GitHub revient sur
  `https://auth.<domaine>/github/callback` avec l'installation et un code
  OAuth de l'utilisateur. wgd-auth vérifie l'état (même personne
  connectée, toujours admin), wgd-cp échange le code et ne prend
  l'installation que si cet utilisateur la voit (`GET /user/installations`) :
  un numéro d'installation seul ne prouve rien. `customer.toml` reçoit
  `[github] installation, account` (commit, auteur = qui agit).
- **Dépôts** : la page liste ce que l'App voit ; l'admin en ajoute un
  (nom pour l'assistant, description, écriture admins ou tous, branches
  protégées en plus de la principale), qui devient un `[[git.repos]]` avec
  `owner = <account>`. mcp-git le joint en HTTPS avec **un jeton
  d'installation** limité aux dépôts ajoutés (Contents: write, 1 h) dans
  `customers/<id>/git/github.token`, renouvelé sur place toutes les 50 min
  par `wgd serve` (`wgd github <id> token` à la main). Pas de clé de
  déploiement, aucun droit d'administration chez eux.
- **Pull requests de l'assistant** (2026-12-13, BACKLOG 13,
  `agent/src/github.rs`) : un **second jeton d'installation**, pour
  l'agent, dans `customers/<id>/agent/github.token` (son AGENT_DIR, 0600
  comme `members.json`), limité aux mêmes dépôts et aux seules
  permissions **Pull requests : write, Checks : read, Commit statuses :
  read, Metadata : read** (pas Contents : l'agent ne pousse jamais),
  renouvelé avec celui de mcp-git (toutes les 50 min, au déploiement, à
  chaque changement, `wgd github <id> token`). wgd-cp lit d'abord les
  permissions accordées à l'installation (`GET /app/installations/<n>`) :
  s'il en manque une, **pas de jeton** (le fichier est supprimé), un
  message clair sur stderr de wgd-cp (« no pull requests: the GitHub App's
  installation N lacks pull_requests: write, … »), dans la sortie de
  `wgd github <id> token` et dans le champ `pr` de la page d'équipe
  (`on`, `off`, `missing: …`). Choix : ne pas activer la fonction plutôt
  que donner un jeton qui ne recevrait que des 403 ; sans fichier,
  l'agent n'a ni les outils ni la page « Pull requests ». L'agent regarde
  le fichier à chaque usage : écrit après son démarrage, la fonction
  s'allume sans redémarrage ; supprimé, elle s'éteint. Équipes sans l'App
  (clés de déploiement) : jamais de jeton.
- **Déconnexion** : leurs dépôts sortent de `customer.toml`, les jetons
  disparaissent, l'installation est supprimée. Leurs dépôts ne sont jamais
  touchés.
- **CLI** : `wgd github <id> connect <installation> | disconnect | repos |
  add <nom> [--repo --description --branch --writers --protected] |
  remove <nom> | token`.

**À faire une fois (Esteban)** : créer l'App dans l'org wagudesk
(Settings → Developer settings → GitHub Apps → New) :

- nom (donne le slug), page d'accueil `https://desk.wagu.lu` ;
- *Callback URL* et *Setup URL* : `https://auth.desk.wagu.lu/github/callback` ;
  cocher *Request user authorization (OAuth) during installation* et
  *Redirect on update* ;
- webhook désactivé ;
- permissions de dépôt : **Contents : Read and write**, Metadata : Read,
  et pour les pull requests de l'assistant (BACKLOG 13) **Pull requests :
  Read and write**, **Commit statuses : Read-only**, et si l'App le
  propose *Checks : Read-only* (facultatif depuis le 2026-12-19 : sans lui,
  la carte montre les statuts de commit seulement) ; rien d'autre ;
- *Any account* peut l'installer.

**À faire pour les pull requests (2026-12-13), App déjà créée** :

1. github.com → l'org wagudesk → Settings → Developer settings → GitHub
   Apps → l'App → *Permissions & events* → *Repository permissions* :
   *Pull requests* → **Read and write**, *Commit statuses* →
   **Read-only** (Metadata reste Read-only), *Checks* → Read-only si
   proposé (facultatif) ; *Save
   changes*.
2. GitHub demande alors à **chaque installation** d'accepter les
   nouvelles permissions : l'admin de l'org ou du compte de l'équipe va
   dans Settings → GitHub Apps (ou Integrations → Applications) → l'App →
   *Configure* → bandeau « … is requesting updated permissions » →
   **Review request** → **Accept new permissions**. Tant que ce n'est pas
   fait, wgd-cp n'écrit pas le jeton de l'agent et le dit (`wgd github
   <id> token`, champ `pr` de la page d'équipe).
3. Rien à redémarrer : au prochain renouvellement (50 min au plus, ou
   `wgd github <id> token --remote` tout de suite), le fichier apparaît et
   l'agent de l'équipe propose les pull requests ; une admin autorise
   ensuite les dépôts sur la page « Pull requests ».

Puis : générer une clé privée (PEM) et un client secret, les ranger dans
gopass (`wagudesk/github-app/key`, `wagudesk/github-app/client-secret`)
et dans `wagudesk.toml` :

```toml
[github.app]
id = 123456
slug = "wagudesk"
client_id = "Iv23…"
key_gopass = "wagudesk/github-app/key"
client_secret_gopass = "wagudesk/github-app/client-secret"
```

Ensuite `wgd secrets migrate`, puis `wgd --debug release` (wgd-cp avec sa
config, wgd-auth, les équipes : l'image mcp-git sait le HTTPS à jeton).

## 12. À concevoir : ce qui reste ouvert (2026-12-10, branche `wip/self-service`)

Pour chaque point : les options, la recommandation, les questions à
trancher. Rien de ceci n'est codé.

### Décisions d'Esteban (2026-12-10)

Elles priment sur les recommandations plus bas. **(?)** = mon interprétation,
à confirmer.

- **Secrets, boîte perso** : un membre peut poser le mot de passe de sa
  propre boîte sans être admin. C'est à lui de savoir s'il l'a déclarée
  comme boîte d'équipe ou boîte perso.
- **Supprimer une équipe (§12.1)** :
  - le crédit acheté et non consommé **reste**, il n'est jamais retiré
    (pas de remboursement, pas d'effacement de la ligne) ;
  - la purge à 30 jours passera par le **système de tâches planifiées**
    prévu (docs/BACKGROUND.md, lot 3), plus tard ;
  - un **admin peut fermer sa propre équipe**, avec au moins une **double
    validation** ;
  - pas de page « fermé » : un **404** suffit.
- **Ajouter un site (§12.2)** :
  - **3 sites par équipe** par défaut, limite changeable par le superadmin ;
  - **DNS joker** `*.<domaine>` : oui, pour aider Caddy et Let's Encrypt
    (chaque nom pointe déjà sur l'hôte, certificat obtenu à la demande) ;
  - contenu de départ : **un template basique**.
- **Accès invité (§12.4)** :
  - **1 site par invité, remis à zéro chaque jour** (?) : limite le
    phishing sous notre domaine ;
  - crédit : **0,10 $ au départ, puis 0,05 $ par mois** (?) ;
  - devenir client = **prendre un abonnement**, pas encore défini ; idée
    du plus petit : **17 CHF par mois avec 11 $ de crédit IA** (?) ;
  - **adresses jetables connues refusées** (liste de domaines) ;
  - **pas de pages légales** (conditions d'utilisation, confidentialité)
    aujourd'hui : à écrire avant d'ouvrir l'accès invité.

Suite (2026-12-10, soir) :

- **Retirer un site** : un admin d'équipe, depuis la page d'équipe, avec
  double confirmation ; l'hôte sort du Caddy, `sites/<nom>` est supprimé
  par un commit (récupérable dans l'historique). `main` ne se retire pas.
- **Domaine propre** : plus tard ; d'abord le multi-site sur
  `<site>-<id>.<domaine>`.
- **Invités** : option A, une stack par invité, plafonnée : **25 équipes
  invitées** au plus, **5 $ de budget invité par mois** au total (refus
  au-delà), stack **arrêtée après 14 jours** sans connexion, **supprimée
  après 60**. Site invité : aperçus seulement, `noindex`.

Encore ouvert : vérifier une valeur de secret avant de l'enregistrer
(IMAP, API DNS) ; l'archive finale d'une équipe supprimée (recommandé :
chiffrée pour la seule clé de l'opérateur) ; effacer aussi ses
sauvegardes S3 ; retirer un site ; domaine propre pour un site ; budget
invité total par mois ; délais d'inactivité d'une équipe invitée (arrêt,
suppression).

### 12.1 Supprimer une équipe (superadmin)

Le §5 dit : sauvegarde d'abord, arrêt, retrait du Caddy de l'hôte et des
clés (OpenRouter, wgd-llm, GitHub), dépôt archivé, données gardées 30 jours
puis effacées. Ce qui manque pour le coder :

1. **« Sauvegarde d'abord » alors que les sauvegardes ne sont pas en
   ligne.** Options : (a) refuser la suppression tant que `[backup]
   enabled` est faux ; (b) une archive finale sur le serveur, faite comme
   une sauvegarde (pg_dump, volumes, `customers/<id>/`) mais chiffrée pour
   la **seule clé de l'opérateur** (le serveur ne peut pas la relire),
   gardée 30 jours ; (c) supprimer sans archive. **Recommandé : (b)**, et
   en plus l'envoi S3 quand les sauvegardes seront en ligne.
2. **Qui efface au bout de 30 jours ?** Rien ne tourne périodiquement dans
   wgd-cp. Options : un timer systemd quotidien `wgd team purge-expired`
   (comme celui des sauvegardes) ; ou une commande manuelle. **Recommandé :
   le timer**, avec une ligne d'audit par purge.
3. **Annuler pendant les 30 jours ?** Recommandé : oui, `wgd team <id>
   undelete` (superadmin), puisque rien n'est encore effacé (volumes
   gardés, `compose down` sans `-v`, état déplacé dans
   `.data/customers/.deleted/<id>-<date>/`).
4. **L'argent.** Le crédit acheté (packs Stripe) non consommé : perdu,
   remboursé, ou bloquant la suppression ? La clé OpenRouter gérée :
   désactivée tout de suite (plus aucune dépense), supprimée à la purge.
   L'historique des achats dans wgd-llm : gardé (comptabilité), l'équipe
   marquée fermée. **À trancher : le crédit restant.**
5. **Les données personnelles.** Les conversations (Postgres), les
   fichiers, les sauvegardes S3 déjà faites (rétention jusqu'à
   `keep_monthly` mois) : effacer aussi le préfixe S3 de l'équipe à la
   purge ? **Recommandé : oui** (droit à l'effacement), à confirmer.
6. **Réseau et port.** `new-customer` prend le réseau `n` = nombre
   d'équipes : après une suppression, la création suivante reprendrait le
   réseau d'une équipe encore là. **Prérequis technique** : prendre le
   premier `n` libre (lu dans les `customer.env`). Pas une question, à
   coder avant la suppression.
7. **L'identifiant.** Le dépôt `ws-<id>` archivé existe toujours : un
   nouvel `<id>` identique échouerait. Options : identifiant pris pour
   toujours ; ou dépôt renommé `ws-<id>-deleted-<date>` à la purge.
   **Recommandé : renommé à la purge**, identifiant libre ensuite.
8. **Qui peut supprimer.** Le §5 dit superadmin seulement. Un admin
   d'équipe peut-il fermer sa propre équipe (utile pour les équipes
   invitées, §12.4) ? **À trancher.**
9. **Ce que voient les visiteurs.** Le site et le chat disparaissent du
   Caddy de l'hôte tout de suite (erreur TLS/404), ou une page « espace
   fermé » pendant 30 jours ? Recommandé : la page « fermé ».

Ordre proposé une fois tranché : allocation du réseau (6), archive finale
(1b), `team <id> delete` (arrêt, edge, clés, dépôt archivé, état déplacé),
`undelete`, timer de purge, page superadmin (taper l'identifiant).

### 12.2 Ajouter un site (admin d'équipe, limite par équipe)

**Codé (2026-12-11), pas encore installé** : option A ci-dessous.
`mcp-site` multi-site (une proposition = un site, `site` dans les outils,
`www/live` pour main et `www/live-<nom>` pour les autres, la vérification
construit les sites touchés, garde une proposition sur son site, refuse un
nouveau site hors de main) ; `mcp-git` envoie à la vérification les
dossiers de `check_path` (`sites`) sur main (`known`) ; `cp/src/sites.rs` :
`wgd site <id> add <nom> [--title] | remove <nom> | list` (modèle de base
`cp/site-basic` dans le binaire, commit sur main, `mcp-git sync` +
`mcp-site build-live`, bloc Caddy `<nom>-<id>.<domaine>`), limite
`[sites] max` (3 par défaut, main compris, 1 à 20, page superadmin),
un hôte `<nom>-<id>` qui serait une équipe (ou l'inverse) refusé ; carte
« Sites » de la page d'équipe (retrait : confirmer puis taper le nom). Le
DNS joker `*.desk.wagu.lu` existe déjà. Tests : `tests/site-tools.sh`
100/100, `tests/cp.mjs` 159/159.

Ce qui suit est la conception d'origine.

Le §5 dit : dossier Hugo dans le workspace (commit), hôte
`<site>-<id>.<domaine>`, route du Caddy de l'hôte, premier build. **Ce qu'il
ne dit pas, et qui fait l'essentiel du travail** : tout le reste suppose un
seul site. `mcp-site` a `sites/main` en dur (`repo.rs`, `SITE`), comme ses
propositions (`wagu/<id>`), ses aperçus (`www/preview/<jeton>`), sa mise en
ligne (`www/live/current`), la vérification de `mcp-git`
(`check_path = sites/main`), les descriptions des outils et la persona.

Options :

- **A. Plusieurs sites dans le workspace** (`sites/<nom>/`, ce que dit le
  §5) : chaque outil de `mcp-site` prend un `site` (défaut `main`),
  `www/<nom>/live|preview`, une branche de proposition par site
  (`wagu/<nom>/<id>`), `mcp-git` vérifie le dossier touché, le Caddy de
  l'hôte a un bloc (et un bloc d'aperçu) par site, la persona liste les
  sites. **Recommandé** : un seul dépôt, un seul conteneur, les droits
  existants.
- B. Un dépôt et un `mcp-site` par site : isolation plus forte, mais un
  conteneur de plus par site sur un petit serveur.
- C. Un site « statique » sans l'assistant (dossier servi tel quel) : peu
  utile, l'intérêt de wagudesk est que l'assistant édite le site.

Questions à trancher :

1. **La limite** : combien de sites par équipe par défaut (en plus de
   `main`) ? Où la ranger (`customer.toml [sites] max`, réglable dans
   « Réglages » par un superadmin) ? « Gratuit pour l'instant » : la
   garder modifiable pour un futur prix.
2. **Les noms** : `[a-z0-9-]`, et réservés `chat`, `preview`, `auth`,
   `www`, `main` ; l'hôte `<site>-<id>.<domaine>` doit avoir un DNS : y
   a-t-il un enregistrement joker `*.<domaine>` (sinon un enregistrement
   par site, via l'API DNS d'Infomaniak) ?
3. **Le contenu de départ** : un squelette Hugo (lequel ? une copie du
   thème de `main` ?) ou vide.
4. **Retirer un site** : pas prévu au §5. Dossier supprimé par un commit
   et hôte retiré ? Par qui ?
5. **Domaine propre** (`www.client.ch` vers un site) : plus tard, ou en
   même temps ? (certificat, preuve de propriété du domaine.)

Ordre une fois tranché : `mcp-site` multi-site (le gros morceau, avec ses
tests), `mcp-git` et la persona, puis `wgd site-add` + API + page.

### 12.3 Le GitHub de l'équipe

Fait entre-temps sur main (2026-12-10) : l'App wagudesk, §11. La
conception qui était ici (clé de déploiement d'abord, App ensuite) n'a plus
lieu d'être.

### 12.4 Accès invité (nouveau)

Demande : une personne connectée par un des SSO (Infomaniak, Google)
obtient une organisation liée à son compte, avec **0,10 $ de crédit** sur
sa première organisation.

Ce qui existe : n'importe quelle adresse vérifiée par le fournisseur peut
déjà se connecter à wgd-auth (`email_verified` exigé) ; elle ne voit
simplement aucune équipe. La création d'équipe (phase 4) sait tout faire,
le crédit offert aussi (`/v1/admin/credit` de wgd-llm).

Parcours proposé : page d'accueil sans équipe → « Essayer wagudesk » →
acceptation des conditions → `POST /api/guest` → wgd-cp crée l'équipe
(`team create` avec la personne comme admin, `[customer] guest = true`,
identifiant tiré de l'adresse + suffixe aléatoire, ex. `g-ana-7f3k`),
allocation mensuelle 0, 0,10 $ offerts une fois → la page suit la tâche,
puis ouvre le chat.

Options sur le coût, le vrai sujet (une équipe = une stack complète :
Postgres, agent, six MCP, passerelle ; et 254 réseaux au plus) :

- **A. Une stack par invité** (le code d'aujourd'hui) avec des plafonds :
  N équipes invitées au plus sur le serveur, arrêt des stacks inactives
  depuis X jours, suppression après Y jours (dépend de §12.1).
  **Recommandé pour commencer**, N petit.
- B. Une stack « invités » partagée, chaque invité un membre : bien moins
  cher, mais pas « son » organisation (pas de site, de membres, de
  réglages à lui).
- C. Stacks à la demande (démarrées à la première connexion, arrêtées au
  repos) : le bon modèle à terme, plus de code (réveil par la passerelle).

Risques et garde-fous proposés :

- **Abus du crédit** : un compte Google se crée en une minute, donc
  0,10 $ × autant de comptes. Garde-fous : une seule équipe invitée par
  adresse (« première orga » = la première jamais créée, même supprimée),
  plafond global (équipes invitées par jour, budget invité par mois),
  modèle bon marché imposé, pas de BYOK… ou si ? Limite par IP sur
  `/api/guest`.
- **Abus de l'hébergement** : un site invité publié sur
  `<id>.<domaine-wagudesk>` peut servir du phishing sous notre domaine.
  Recommandé : pas de mise en ligne pour une équipe invitée (aperçus
  seulement, `noindex`), ou mise en ligne après validation.
- **Ressources** : modules `mail`, `dns`, `compta` éteints ; espace de
  code (la VM tourne dans le navigateur : peu de coût serveur) ; un dépôt
  `ws-<id>` par invité dans l'org GitHub.
- **Données** : conditions et confidentialité acceptées et horodatées ;
  durée de vie d'une équipe invitée inactive (suppression : §12.1).

Questions à trancher :

1. Les 0,10 $ : une fois (crédit en plus) ou par mois ? « Première orga » :
   d'autres organisations ensuite, payantes ?
2. Combien d'équipes invitées au plus, et quel budget invité par mois ?
3. Mise en ligne du site pour un invité : interdite, ou sur validation ?
4. Durée de vie : arrêt après combien de jours sans connexion, suppression
   après combien ?
5. Passage invité → client : acheter un pack suffit (packs proposés aux
   invités ?), et qui peut ajouter des membres à une équipe invitée ?
6. Fournisseurs acceptés : Infomaniak et Google seulement (pas le mot de
   passe) ? Domaines refusés (adresses jetables) ?
7. Les conditions d'utilisation et la page de confidentialité existent-elles ?

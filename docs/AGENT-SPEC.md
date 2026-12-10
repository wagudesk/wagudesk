# Spec minimale — serveur d'agent à la place d'IronClaw (base : oi-kit)

> **Historique.** Spec de départ de wgd-agent, dépassée par `docs/AGENT.md` puis par
> le code (`agent/`). IronClaw n'est plus là depuis le 2026-12-10.

But : écrire le plus petit serveur qui remplace `ironclaw:3000` dans le stack, sans
toucher à `cp/`, à `mcp/`, au template de workspace, ni à `stack/gateway/Caddyfile`.

Décision de départ : **un process par client** (comme aujourd'hui, un conteneur par
client). Pas de multi-tenant dans le process. C'est ce qui rend la spec courte.

---

## 1. Ce qui existe déjà et qu'il faut servir tel quel

Relevé dans le code, pas deviné.

### Appelé par le control plane (`cp/src/ironclaw.rs`, 155 lignes)

| Méthode | Chemin | Corps | Réponse attendue |
|---|---|---|---|
| GET | `/api/health` | — | 200, peu importe le corps (sondé par `locate()` et `wait_ready()`) |
| GET | `/api/webchat/v2/admin/users` | — | `{users: [{id, email, display_name, role}]}`, sert aussi de test de token |
| POST | `/api/webchat/v2/admin/users` | `{email, display_name, role}` | `{user, api_token}` — **le token est la pièce maîtresse** |
| PUT | `/api/webchat/v2/admin/users/{id}` | `{role}` | 200 |
| POST | `/api/webchat/v2/extensions/register-hosted-mcp` | `{desired_id, desired_name, endpoint, auth_selection}` | 200 |
| POST | `/api/webchat/v2/extensions/install` | `{package_ref: {kind, id}}` | 200 |
| POST | `/api/webchat/v2/extensions/{id}/setup` | `{client_action_id, action, payload}` | 200 |

### Appelé par le navigateur (l'UI, à réécrire — mais garder les formes évite de toucher la gateway)

| Méthode | Chemin | Rôle |
|---|---|---|
| GET | `/api/webchat/v2/session` | `{user_id, features}` — qui je suis |
| POST | `/api/webchat/v2/threads` | `{client_action_id}` → `{thread_id}` |
| GET | `/api/webchat/v2/threads` | liste des conversations |
| GET | `/api/webchat/v2/threads/{id}/timeline` | messages finalisés + en cours |
| POST | `/api/webchat/v2/channels/web-app/messages` | `{client_action_id, thread_id, content}` |
| GET | `/api/webchat/v2/settings/tools` | politique d'approbation par outil |
| GET | `/assets/*`, `/` | fichiers statiques de l'UI |

`stack/gateway/Caddyfile` route déjà tout le reste vers nous (`/__wgd/auth/*` →
wgd-auth, `/__wgd/vm/*` → mcp-vm, `/__wgd/credit` → mcp-site) : **rien à changer
dans la gateway** si les chemins ci-dessus restent identiques.

---

## 2. Le tour de conversation (state machine oi-kit)

Opérations, dans l'ordre, chacune reprise depuis l'état persisté :

```
receive        persiste le message utilisateur (idempotent sur client_action_id)
context        assemble le contexte (contexte projet + mémoire + outils disponibles)
inference      appelle le provider (usage/cost/timing remontés → table usage)
tool-call      exécute l'outil (MCP distant, HTTP) → résultat en base
gate           ⬅ si l'outil est marqué « demander » : pause, on s'arrête ici
resume         l'utilisateur a répondu → injecte la décision, retour à inference
finalize       marque le message assistant comme finalized, émet l'événement
```

`gate` est notre operation maison. La machine s'arrête dessus ; l'état persisté dit
« en attente de décision sur tool_call X » ; le redémarrage du process reprend
exactement là.

---

## 3. Où vit le gate (le point de sécurité)

Deux niveaux, et il ne faut pas les confondre :

1. **Autorité : les serveurs MCP.** Le `code` + `confirmed: true` de mcp-mail,
   mcp-dns, mcp-compta, site.publish reste où il est. C'est serveur, côté outil,
   insensible à ce que le modèle raconte. **Ne pas déplacer ça dans l'agent.**
2. **Confort : l'operation `gate`.** Elle ne décide de rien : elle affiche
   l'aperçu, collecte le oui, et transmet la décision. Si elle est contournée ou
   buguée, le pire est un aller-retour inutile — pas un enregistrement MX supprimé.

Conséquence : la spec n'a pas besoin d'un système de permissions subtil. Un
booléen par outil (`ask` / `auto`) suffit, comme `settings/tools` aujourd'hui.

---

## 4. Modèle de données (Postgres, déjà dans le stack)

```sql
users      (id, email, display_name, role, token_hash, created_at)
threads    (id, user_id, title, created_at, updated_at)
messages   (id, thread_id, kind, status, content, usage, created_at)
             -- kind: user | assistant | tool ; status: draft | finalized
decisions  (id, thread_id, tool_call_id, payload, answer, created_at)
             -- la ligne qui rend le gate reprenable après un redémarrage
usage      (id, user_id, thread_id, message_id, tokens_in, tokens_out, cost, ms)
pending    (client_action_id PRIMARY KEY, response) -- idempotence, TTL 24 h
```

`token_hash` : le token clair n'est montré qu'une fois (à `POST /admin/users`), la
gateway le reçoit via `wgd sync-users` → `users.caddy`. Même modèle qu'aujourd'hui
(`login -> token`), donc `stack/gateway` ne bouge pas.

---

## 5. Streaming

`POST /channels/web-app/messages` répond immédiatement (`202` + id), et les
événements partent sur un flux séparé : `GET /threads/{id}/events` (SSE).

Types d'événements, alignés sur ce que la gateway et le client attendent déjà :
`message_started`, `delta`, `tool_started`, `tool_finished`, `gate_requested`,
`gate_resolved`, `message_finalized`, `usage`.

`usage` porte les tokens/coût par message : oi-kit les remonte déjà
(`message_usage`), c'est ce qui alimente `/__wgd/credit`.

---

## 6. Ce qu'on écrit, ce qu'on emprunte

| Brique | Source |
|---|---|
| Boucle, state machine, operations, providers, usage | `oi-kit-agent`, `oi-kit-providers`, `oi-kit-context-management` (crates.io, 0.1.0-alpha.16) |
| Client MCP | `rmcp` |
| HTTP, SSE | `axum` |
| Postgres | `sqlx` |
| Routes admin + extensions | à écrire (~250 lignes) |
| `gate`, `credit-check`, `publish` | à écrire (3 operations, ~150 lignes) |
| UI de chat | à écrire — **le vrai morceau** |

Estimation serveur : **600 à 900 lignes de Rust**. Pas la partie chère.

---

## 7. Ordre de mise en œuvre

**Lot 1 — le tuyau (2-3 jours).** `/api/health`, `/admin/users` (create/list/put),
`/session`, un thread, un message, une réponse en SSE. Aucun outil. À la fin,
`wgd up` fonctionne et on parle au modèle à travers la gateway.

**Lot 2 — les outils (3-5 jours).** `rmcp` vers mcp-site et mcp-mail, le
`gate` avec persistance de la décision, `tool_started`/`tool_finished` dans le
timeline. À la fin, un « ajoute cet article » marche de bout en bout.

**Lot 3 — le confort (variable).** `settings/tools`, la gestion des extensions,
le comptage de crédit par équipe, la reprise après redémarrage.

Les lots 1 et 2 suffisent à décider si la bascule est réaliste.

---

## 8. Ce que cette spec ne couvre pas

- **L'UI.** C'est le poste le plus lourd : chat, aperçus, boutons d'approbation,
  écran d'admin. Aujourd'hui c'est celle d'IronClaw, habillée par `ui.js` (131
  lignes injectées). Le jour de la bascule, elle est à écrire.
- **La mémoire long terme** (aujourd'hui fournie par IronClaw) : à réinventer.
- **Les routines planifiées et les canaux de livraison** : à réinventer.
- **Les skills** (`SKILL.md`) : à réinventer.
- **L'auth** : `wgd-auth` + la gateway restent tels quels, mais la substitution
  `wgk_… → token` doit être reprise à l'identique.

---

## 9. Risques

1. **Alpha.** `0.1.0-alpha.16`, API non standard préfixée `_unstable`. Pin,
   vendorisation, et un test de non-régression qui tourne sur les lots 1 et 2.
2. **Pas de serveur fourni.** oi-kit est une bibliothèque : toute la surface HTTP
   est à nous. C'est le prix de la liberté, et c'est chiffré ci-dessus.
3. **Le vrai coût est l'UI**, pas le moteur. Tant que ce n'est pas admis, la
   bascule paraît bon marché et ne l'est pas.
4. **Rien n'est urgent.** Tant qu'IronClaw fonctionne et que les credentials
   restent dans les MCP, il n'y a pas de fenêtre de sécurité qui se referme.

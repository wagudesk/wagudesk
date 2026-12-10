# IronClaw WebChat v2 : le contrat observé (référence)

Relevé le 2026-12-10 sur IronClaw 1.4.1 (stack locale wagulu) :

- les routes viennent du bundle de la WebUI (`/assets/app-*.js` et ses 80
  modules chargés à la demande) ;
- les formes viennent d'un échange réel (un fil, un message, sa
  réponse, puis le fil supprimé).

C'est une **référence**, pas le contrat de notre serveur : `wgd-agent`
fait mieux (docs/AGENT.md §4). Base : `/api/webchat/v2`, en-tête
`Authorization: Bearer <jeton IronClaw>`.

## Routes utilisées par la WebUI

| Méthode | Chemin | Rôle |
|---|---|---|
| GET | `/session` | qui je suis, fonctionnalités, types de pièces jointes acceptés |
| GET, POST | `/threads` | liste ; création `{client_action_id}` |
| DELETE | `/threads/{id}` | suppression → `{thread_id, deleted: true}` |
| GET | `/threads/{id}/timeline?limit=&cursor=` | le fil et ses messages |
| GET | `/threads/{id}/events?connection_id=` | flux SSE |
| GET | `/threads/{id}/files` | fichiers du fil |
| GET | `/threads/{id}/messages/{m}/attachments/{a}` | une pièce jointe |
| GET | `/threads/{id}/runs/{r}/artifact` | artefact d'un run |
| POST | `/channels/web-app/messages` | `{client_action_id, thread_id, content, attachments?}` |
| POST | `/threads/{id}/runs/{r}/cancel` | `{client_action_id, reason?}` |
| POST | `/threads/{id}/runs/{r}/gates/{gate}/resolve` | `{client_action_id, resolution, always?, credential_ref?}` |
| GET | `/commands`, `/logs`, `/operator/logs` | commandes, journaux |
| GET, POST, DELETE | `/automations…` | routines (inutilisées) |
| GET, POST | `/notifications…`, `/channels/{ext}/notifications…`, `/outbound/…` | notifications (inutilisées) |
| GET | `/projects` | projets (cachés chez nous) |
| GET | `/settings`, `/settings/tools`, `/settings/inference`, `/settings/traces` | réglages |
| GET, POST | `/extensions`, `/extensions/registry`, `/extensions/tools`, `/extensions/{id}/setup` | extensions (MCP) |
| GET, POST | `/admin/users…` | comptes (aussi utilisé par `wgd`, `cp/src/ironclaw.rs`) |

`wgd` utilise aussi :

- `GET /api/health` ;
- `POST /extensions/register-hosted-mcp` ;
- `POST /extensions/install` ;
- `PUT /admin/users/{id}/role`.

## Formes réelles

**`GET /session`**

```json
{"tenant_id":"reborn-cli","user_id":"reborn-cli",
 "capabilities":{"operator_webui_config":true},
 "features":{"reborn_projects":false,"global_auto_approve":true,"admin_thread_scrape":false,…},
 "attachments":{"accept":["image/png",".png",…],"max_count":10,"max_file_bytes":10485760,"max_total_bytes":10485760},
 "session_channel_extension_id":"web-app"}
```

**`POST /threads`**

Renvoie `{thread: {scope: {tenant_id, agent_id, owner_user_id},
thread_id, created_by_actor_id, title: null, metadata_json, created_at,
updated_at}}`. Le titre est rempli plus tard avec le début du premier
message.

**`POST /channels/web-app/messages`**

Renvoie 200 tout de suite :

```json
{"outcome":"submitted","thread_id":"…","accepted_message_ref":"msg:…","turn_id":"…",
 "run_id":"…","status":"Queued","resolved_run_profile_id":"reborn-planned-default",
 "resolved_run_profile_version":1,"event_cursor":15}
```

**`GET /threads/{id}/timeline`**

Renvoie `{thread, messages: [...], summary_artifacts: []}`. Chaque
message a ces champs :

- `message_id`, `thread_id` ;
- `sequence` ;
- `kind` (`user` | `assistant`) ;
- `status` (`submitted` | `finalized`) ;
- `content` : du texte, et pas des blocs ;
- `turn_id`, `turn_run_id` ;
- `actor_id` ;
- `source_binding_id`, `reply_target_binding_id` ;
- `created_at`, `updated_at`.

**`GET /threads/{id}/events`** (SSE)

Deux sortes d'événements :

- `event: keep_alive` ;
- `event: projection_update`, avec `data: {type, cursor, state: {thread_id, items: […]}}`.

Le `cursor` (et l'`id:` SSE) est un **objet JSON sérialisé d'environ
600 octets**. Les éléments (`items`) observés ou lus dans le bundle :

- `{"run_status": {run_id, status, failure_category?, failure_summary?}}` :
  - en cours : `queued`, `running` ;
  - terminés : `completed`, `succeeded`, `failed`, `cancelled`, `recovery_required` ;
  - bloqués : `blocked_auth`, `blocked_approval`, `blocked_resource`, `blocked_dependent_run` ;
- `{"text": {id, run_id, body, finalized?}}` : **le texte arrive d'un coup**, pas
  en flux mot à mot (observé : un seul `text` avec toute la réponse, puis le même
  finalisé avec l'id du message) ;
- `thinking`, `activity` (outils : `tool_name`…), `gate` (`gate_ref`,
  `gate_kind`, `approval_context` ou `auth_context`), `notice`, `error` : lus
  dans le bundle, pas encore observés.

## Ce qu'on en retient pour faire mieux

- **Pas de streaming réel du texte** : on streamera les deltas du modèle.
- **Des curseurs énormes et opaques** : un entier croissant par fil suffit
  (`id:` SSE, `Last-Event-ID`), et la reprise marche à coup sûr. C'est la
  cause probable du bug de reconnexion qu'on patche dans la passerelle.
- **Un contenu en texte brut** : nos messages seront faits de parties typées
  (texte, raisonnement, appel d'outil, résultat, image, validation).
- **`client_action_id` partout** : l'idée est bonne (idempotence), mais il
  est plus simple que le client choisisse lui-même l'id du fil et du
  message (UUID).
- **Une surface énorme** (automations, notifications, outbound, projects) dont
  on n'utilise rien.

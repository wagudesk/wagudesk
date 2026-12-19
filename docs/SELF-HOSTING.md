# Modèle de l'équipe et auto-hébergement

Fiche 22 de [BACKLOG.md](BACKLOG.md), issue GitHub #24. Ce document dit
**ce qui tourne où**, **ce qui part chez qui**, et comment une équipe
branche **son propre modèle** (un fournisseur qu'elle choisit, ou un modèle
qu'elle fait tourner elle-même : Ollama, vLLM, llama.cpp server, LiteLLM…).

La fiche sépare deux décisions. Le MVP fait la première :

1. **Choisir où partent les requêtes vers le modèle** : fait (2026-12-19),
   ci-dessous.
2. **Héberger tout wagudesk chez le client** : pas fait, pas promis. Il
   faudra d'abord un profil de déploiement documenté, des mises à jour et une
   **restauration sur une instance neuve démontrée** (critère de la fiche).
   La partie « Ce qui tourne où » sert de point de départ.

## Ce qui tourne où

Tout tourne sur le **serveur wagudesk** (quizz-vps, Debian), une stack
Docker par équipe (`wagudesk-<id>`), sauf ce qui est marqué « dehors ».

| Pièce | Où | Ce qu'elle garde |
|---|---|---|
| Passerelle (Caddy) | serveur, stack de l'équipe | rien (connexion, puis tout vers l'agent) |
| wgd-agent (chat, tâches, outils) | serveur, stack de l'équipe | rien sur disque hors Postgres et le volume `attach` |
| Postgres | serveur, stack de l'équipe | conversations, tâches, journal, notifications |
| mcp-site, mcp-git, mcp-mail, mcp-compta, mcp-dns, mcp-llm | serveur, stack de l'équipe | dépôts (site, mémoire, code), propositions |
| Espace de code (VM) | serveur, dans l'agent (ou la machine serveur partagée) | l'espace de travail de la VM |
| wgd-auth (connexion), wgd-llm (crédit IA) | serveur, une fois pour tout le serveur | comptes, crédit |
| wgd-cp (`wgd serve`) | serveur | coffre des secrets (`age`), historique des équipes |
| Sauvegardes | **dehors** : Infomaniak Object Storage (S3) | archives chiffrées avec la clé de l'équipe (illisibles par le serveur) |
| Modèle d'IA | **dehors** : OpenRouter puis le fournisseur du modèle, **ou** le point d'accès de l'équipe | ce que le fournisseur garde selon ses conditions |

## Ce qui part chez qui

| Données | Destinataire | Quand |
|---|---|---|
| Messages, historique de la conversation, consignes de l'assistant (persona, mémoire utile), résultats des outils, pièces jointes lues | **le modèle** : OpenRouter (qui transmet au fournisseur épinglé par le preset) **ou seulement** le point d'accès de l'équipe | à chaque tour |
| Images (lecture d'image `image_read`) | le même modèle (`VISION_MODEL`) ; si le modèle de l'équipe ne lit pas les images, **nulle part** | quand l'assistant regarde une image |
| Identité à la connexion | Google ou Infomaniak (OpenID), selon le bouton choisi | à la connexion |
| Paiements (packs de crédit) | Stripe | à l'achat |
| Dépôts, pull requests | GitHub (dépôt `ws-<id>`, l'App de l'équipe) | modules concernés |
| Courrier, comptabilité, DNS | la boîte mail, Dolibarr, l'API DNS de l'équipe | modules allumés |
| Pages lues (`http_fetch`) | le site demandé | quand l'assistant lit une page |
| Notifications sur l'appareil | le service push du navigateur (contenu chiffré de bout en bout) | si la personne les a activées |
| Journaux techniques, métriques | Grafana Cloud | si `[otel]` est allumé sur le serveur |
| Sauvegardes | Infomaniak Object Storage, chiffrées | une fois par jour |

Le chat le dit à chacun : en bas de la barre latérale, **« IA »** suivi de
l'adresse où partent les messages (`OpenRouter`, ou l'hôte du point d'accès
avec « modèle de l'équipe ») ; le détail est au survol. La page d'équipe
(wgd-auth) le dit aussi aux admins.

## Brancher le modèle de l'équipe

### Ce qu'il faut

- Un serveur **compatible OpenAI** : `GET <url>/models` et
  `POST <url>/chat/completions` (avec streaming). C'est le cas d'Ollama
  (`http://<hôte>:11434/v1`), vLLM (`--api-key`), llama.cpp server,
  LiteLLM, et de la plupart des fournisseurs (Mistral, mammouth.ai…).
- Un modèle qui sait **appeler des outils** : l'assistant n'agit que par
  eux. Sans ça, `wgd` refuse le point d'accès. Côté serveur :
  vLLM `--enable-auto-tool-choice --tool-call-parser <parseur>`,
  llama.cpp `--jinja`, Ollama un modèle marqué « tools ».
- Le serveur wagudesk doit **l'atteindre** :
  - en `https://` sur Internet, avec une clé ;
  - ou en `http://` **seulement vers une adresse privée** (127/8, 10/8,
    172.16/12, 192.168/16, 100.64/10 des VPN type Tailscale, IPv6 fd00::/8,
    un nom sans point ou en `.internal`, `.local`, `.lan`) : un modèle sur
    le réseau privé ou le VPN de l'équipe. La clé passe alors en clair sur
    ce réseau.
- Une clé : Ollama n'en demande pas, mettre n'importe quel texte d'au moins
  8 caractères (par exemple `ollama-local`).

### La commande (opérateur wagudesk)

```sh
printf '%s\n' '<clé>' 'url: http://10.8.0.5:11434/v1' 'model: qwen3:14b' \
  | wgd byok <id> set-endpoint --remote
```

Avant d'enregistrer quoi que ce soit, `wgd` vérifie
(`cp/src/endpoint_check.rs`) :

1. `GET /models` : le point d'accès répond et accepte la clé ; s'il liste
   ses modèles, le modèle choisi doit y être (sinon : la liste proposée).
2. Un appel avec un outil de test (`ping`) : le modèle doit l'appeler.
   Sinon le refus dit pourquoi (la réponse du serveur, ou « a répondu par
   du texte ») et quoi changer.
3. Un appel avec une petite image rouge : si le modèle dit « rouge », les
   images passent par lui (`vision: yes`) ; sinon elles ne partent nulle
   part et `image_read` répond que le modèle ne lit pas les images
   (`VISION_MODEL=none`).

Le résultat est gardé dans le coffre (`<id>/llm/endpoint` : clé, `url:`,
`model:`, `vision:`), puis appliqué : `customer.env` reçoit
`LLM_BASE_URL`, `LLM_MODEL`, `VISION_MODEL` et `LLM_OWN=1`, l'agent,
mcp-site et mcp-llm sont recréés. Si l'application échoue, l'ancien réglage
revient. Chaque essai est dans l'historique de l'équipe (`byok.set`).

Retour au modèle de wagudesk : `wgd byok <id> remove --remote`.

### Ce que ça change

- **Pas de redirection.** L'agent n'a qu'un point d'accès, sans liste de
  secours : si le modèle de l'équipe ne répond pas, la tâche échoue
  (« Échec », notifiée comme les autres) et **rien n'est envoyé à un autre
  fournisseur**. Vérifié par `tests/agent.mjs` (bloc i24).
- **Coûts.** Pas de crédit wagudesk (wgd-llm traite l'équipe comme BYOK :
  ni limite, ni packs, jauge cachée). L'agent compte les jetons mais **pas
  de coût** (`LLM_OWN=1`), même si le point d'accès en annonce un : ce
  n'est pas la facture de wagudesk.
- **Qualité.** Les petits modèles locaux appellent les outils moins bien
  que les grands : la vérification prouve qu'ils savent le faire, pas
  qu'ils le font bien. À essayer sur des tâches réelles avant de s'y fier.

## Hors MVP, reste à faire

- Choix du point d'accès par l'admin d'équipe depuis sa page (aujourd'hui
  l'opérateur wagudesk le pose ; la page l'affiche seulement).
- Plusieurs modèles par équipe, ou un modèle différent pour les images.
- Héberger tout wagudesk chez le client (profil de déploiement, mises à
  jour, restauration démontrée sur une instance neuve).
- Essai réel avec un Ollama ou un vLLM sur le réseau d'une équipe.

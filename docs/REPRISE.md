# Reprise — état au 2026-12-08

Fichier de reprise de session (non commité). À supprimer une fois repris.

## 1. Branding WebUI (terminé)

Commité sur `main` : `75bf65b` (nom, icônes, manifest, thème GitHub Primer
dans `stack/gateway/brand/`, réécriture Caddy, `BRAND_NAME` dans compose).

## 2. Branche `feat/llm-byok` (en pause, non poussée)

Commits `f230a23` (OpenRouter + Infomaniak) et `038ff3b` (Anthropic).
Service `stack/llm-connect/` (axum, `/__wgd/llm/`, admin seulement), route
gateway, service compose, map `{wgd_role}` dans `cp/src/main.rs`, doc §11c.

À faire plus tard :
- rendre `LLM_API_KEY` optionnel ;
- un lien vers la page `/__wgd/llm/` depuis la WebUI ;
- reporter sur `main` le backfill `PERSONA_DIR` de `compose()` (cp/src/main.rs),
  fix présent seulement sur la branche.

## 3. Client `wagulu` (Esteban / wagu.lu) — en cours

Données : `.data/customers/wagulu/` (repo `wagudesk/ws-wagulu`, gopass
`wagudesk/wagulu/{age,stack-env}`, port local 3102, réseau 172.30.2.0/24).
Choix faits : site porté en Hugo, **aperçu seulement** (wagulu.desk.wagu.lu,
pas de FTP ni de DNS), compta Dolibarr **lecture + écriture** (avec « oui »
explicite dans le chat), id `wagulu`.

### Fait
- `ws/sites/main/` : wagu.lu (SvelteKit, repo Westixy/wagulu) porté en Hugo,
  FR à la racine + EN sous `/en/`, textes en front matter, prix dans
  `data/prices.yaml`, CSS d'origine compilé (`static/css/wagulu.css`, ne pas
  modifier) + `static/css/site.css`, JS sans script inline (CSP), hook de lien
  pour `tel:`/`mailto:`.
- Vérifié : build Hugo 0.170 sans warning ; texte et structure identiques au
  site en ligne sur les 12 pages ; `mcp-site build-live` OK avec le lock.
- Pas de vérification visuelle (pas de capture possible) : **à regarder à
  l'œil** une fois l'aperçu déployé.
- `ws/sites/README.md` (guide pour l'assistant) et `ws/assistant/context.md`.
- Commité et poussé : `cedf962` sur `wagudesk/ws-wagulu`.
- Stack locale lancée (`wgd up wagulu`, IronClaw sur 127.0.0.1:3102).

### Fait le 2026-12-09
- Admin : Esteban, `esteban@sotil.io`, login `esteban` (`sso_domain` accepte
  maintenant une liste : `["wagu.lu", "sotil.io"]`). Mot de passe dans gopass
  `wagudesk/wagulu/login/esteban`.
- Aperçu déployé sur quizz-vps : https://wagulu.desk.wagu.lu/ (identique à
  wagu.lu à l'œil), chat https://chat-wagulu.desk.wagu.lu/.
- Compta : serveur MCP séparé `mcp-compta` (§11d de PROJECT.md), module
  `compta = true`, `[compta] url = "https://compta.wagu.lu"`, déployé et
  enregistré pour Esteban ; le conteneur joint bien compta.wagu.lu.

### Reste à faire
1. ~~Clé API Dolibarr~~ : faite (gopass), compta en service ; lectures vérifiées.
2. Côté Dolibarr : couper le bloc `debug` des erreurs d'API (mcp-compta ne le
   transmet déjà pas).
3. Donner à Esteban son mot de passe et l'adresse du chat.

### Commandes utiles
```sh
nix develop -c cargo run -q --manifest-path cp/Cargo.toml -- <cmd>   # wgd
docker exec wagudesk-wagulu-mcp-site-1 mcp-site build-live
```

# wagudesk — spec d'interface (issue du visuel produit)

Ce document en extrait les jetons pour les appliquer à l'UI réelle
(le chat, à la racine `/` de `chat-<id>`). **Appliqué le 2026-12-10** : jetons dans `src/app.css`, anciens noms (`--paper`, `--ink`…) branchés dessus ; l'accent en texte passe par `--wg-accent-3` (`--accent-text`).

## 1. Intention

Sombre, calme, une seule couleur d'accent. Le fond n'est jamais noir pur : il est
bleu-violet très sombre, ce qui laisse les panneaux se détacher sans cadre visible.
L'accent violet sert **uniquement** aux actions et à l'identité de l'assistant ;
le vert sert **uniquement** à l'état « fait / prêt ».

## 2. Couleurs

| Rôle | Jeton | Valeur |
|---|---|---|
| Fond de l'application | `--wg-bg` | `#0b0d14` |
| Surface (élément actif, puce) | `--wg-surface` | `#151b29` |
| Surface haute (bulle utilisateur) | `--wg-surface-2` | `#2b3552` |
| Bordure douce | `--wg-line` | `#202942` |
| Bordure appuyée (bulle) | `--wg-line-2` | `#3b476e` |
| Séparateur (barres) | `--wg-rule` | `#1a2030` |
| Texte principal | `--wg-text` | `#e6eaf4` |
| Texte courant des messages | `--wg-text-2` | `#d5deee` |
| Texte atténué | `--wg-muted` | `#a7b3ca` |
| Texte discret (horodatages) | `--wg-faint` | `#8b97af` |
| Placeholder | `--wg-placeholder` | `#8793ac` |
| Accent (actions) | `--wg-accent` | `#4f46e5` |
| Accent clair (dégradé) | `--wg-accent-2` | `#8b5cf6` |
| Accent très clair (liens, labels) | `--wg-accent-3` | `#6366f1` |
| Succès (coche, pastille) | `--wg-ok` | `#34d399` |
| Valeur / résultat | `--wg-value` | `#8be9c4` |
| Carte technique, en-tête | `--wg-code-head` | `#10151f` |
| Carte technique, corps | `--wg-code-bg` | `#0d1219` |
| Carte technique, bordure | `--wg-code-line` | `#2c3760` |
| Carte technique, texte | `--wg-code-text` | `#cfd9ec` |
| Carte technique, notes | `--wg-code-note` | `#a9b6ce` |

Avatar : `linear-gradient(140deg, #6366f1, #8b5cf6)` avec texte blanc, 700.

## 3. Typographie

- Famille : **Inter** (variable, 100–900) ; `-webkit-font-smoothing: antialiased`.
- Corps de message : `13.5px / 1.62`, `--wg-text-2`.
- Bulle utilisateur : `13.5px / 1.55`, `--wg-text`.
- Titre du fil : `14px / 600`, `--wg-text`.
- Élément de conversation (barre latérale) : `13px`, horodatage `10.5px` `--wg-faint`.
- Libellé de section (« Aujourd'hui ») : `10.5px`, majuscules, `letter-spacing: .09em`,
  `--wg-muted`.
- Monospace (commandes) : `11.5px / 1.6`, `ui-monospace, SFMono-Regular, Menlo`.
- Bouton et pastille d'état : `11.5–12px`.

## 4. Géométrie

| Élément | Valeur |
|---|---|
| Barre latérale | largeur `276px`, padding `20px 15px` |
| Barre du haut | hauteur `56px`, padding horizontal `26px` |
| Fil | colonne centrée `max-width: 800px`, padding `26px` |
| Écart entre messages | `16px` |
| Avatar | `25px`, cercle, écart `11px` avec le texte |
| Bulle utilisateur | `max-width: 570px`, radius `15px 15px 4px 15px`, padding `12px 16px` |
| Carte technique | décalée de `36px`, radius `11px`, en-tête `9px 14px`, corps `12px 14px` |
| Grille de la carte | `6.2rem 13.4rem 1fr`, écarts `3px 14px` |
| Champ de saisie | radius `13px`, padding `12px 13px 12px 17px`, bouton `29px` rond |
| Radius courants | `8px` (logo), `9px` (élément actif), `11px` (carte), `13px` (champ), `14–15px` (bulle) |

Aucune ombre dans les panneaux : la hiérarchie se fait par la surface et la bordure.
Une seule ombre existe hors de l'app (le visuel posé dans le bandeau du site).

## 5. États

- **Fait** : coche `✓` en `--wg-ok`, pastille bordée `--wg-code-line`, texte `--wg-muted`.
- **En cours** : même pastille, texte `--wg-muted`, points de suspension animés
  (150 ms par pas, `prefers-reduced-motion` → statique).
- **Erreur** : à définir — proposition `#f87171`, jamais en aplat de fond.
- **Focus clavier** : anneau de 2 px `--wg-accent-3`, décalé de 2 px ; jamais supprimé.

## 6. Accessibilité

- Texte courant ≥ 4.5:1 sur `--wg-bg` (les valeurs ci-dessus passent) ; les textes
  `--wg-faint` sont réservés aux informations secondaires, pas au contenu utile.
- Ne pas coder l'état par la seule couleur : toujours coche + libellé.
- Le point vert « Aperçu prêt » doit avoir un texte lisible à côté (il l'a).
- Animations : ≤ 200 ms pour les interactions ; la dérive décorative (20 s) ne
  concerne que le site, pas l'app.

## 7. À brancher dans l'app

Mettre les jetons dans `app.css` sous `:root` (ou `[data-theme='dark']`), puis
remplacer les couleurs en dur. Correspondance probable avec les variables existantes :

```css
:root {
  --wg-bg: #0b0d14;
  --wg-surface: #151b29;
  --wg-surface-2: #2b3552;
  --wg-line: #202942;
  --wg-line-2: #3b476e;
  --wg-rule: #1a2030;
  --wg-text: #e6eaf4;
  --wg-text-2: #d5deee;
  --wg-muted: #a7b3ca;
  --wg-faint: #8b97af;
  --wg-placeholder: #8793ac;
  --wg-accent: #4f46e5;
  --wg-accent-2: #8b5cf6;
  --wg-accent-3: #6366f1;
  --wg-ok: #34d399;
  --wg-value: #8be9c4;
  --wg-code-head: #10151f;
  --wg-code-bg: #0d1219;
  --wg-code-line: #2c3760;
  --wg-code-text: #cfd9ec;
  --wg-code-note: #a9b6ce;
  --wg-radius-sm: 8px;
  --wg-radius-md: 11px;
  --wg-radius-lg: 15px;
  --wg-font: 'Inter', system-ui, sans-serif;
  --wg-mono: ui-monospace, SFMono-Regular, Menlo, monospace;
}
```

Aucun jeton de thème clair : le visuel et l'app sont sombres. Si un jour il faut un
thème clair, il se déduit en inversant `--wg-bg` / `--wg-text` et en gardant les
accents — ne pas mélanger les deux dans un même écran.

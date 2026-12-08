# Sites

One Hugo site per directory (`main` = the customer's main site). Build:
`hugo --source sites/main`. Content is Markdown with front matter; the
assistant edits content, rarely layouts.

## Content model (`sites/main/`)

| What | Where | Front matter |
|---|---|---|
| Home | `content/_index.md` | `hero_image`, `hero_title`, `hero_text`, `highlights` (list of `{title, text}`), `features` (list of `{title, text, image, link, cta}`) |
| Collection | `content/creations/<collection>/_index.md` | `title`, `cover`, `weight`, `description` |
| Piece | `content/creations/<collection>/<slug>.md` | `title`, `price` (CHF, number), `image`, `images` (more photos), `sold_out`, `unique_piece`, `materials`, `weight` |
| Page | `content/<slug>.md` | `title`, `image`, `lead`, `cta` (`{text, link}`) |

Site settings (name, tagline, contact, social, menu): `hugo.toml`
(`[params]`, `[[menus.main]]`).

## Rules for the assistant

- Change content, not layouts, unless asked.
- Prices: numbers in CHF without currency (`price = 1520`).
- New piece: copy a sibling's front matter, keep `weight` ordering.
- Images: an absolute URL or a file under `static/images/`.
- Every change: a branch, a preview, then the customer's yes before publish.

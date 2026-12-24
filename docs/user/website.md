# Website

Your team's website is built from its workspace with Hugo and served at
`https://<team>.desk.wagu.lu` (and `<site>-<team>.desk.wagu.lu` for extra
sites). You change it by asking the assistant.

## From request to publication

1. **Ask**: « Ajoute ce collier à la collection Été, 290 CHF », « Change
   la photo de l'accueil », « Mets le menu en bleu nuit ».
2. **Proposal**: the assistant prepares the change on a separate draft
   (a *proposal*). Nothing is online yet. Each change is checked: a
   change that would break the site is refused before it is saved.
3. **Preview**: it gives you a preview link (« Aperçu », also in the side
   panel) that shows the site with the change. Ask for more changes in
   the same proposal until it is right.
4. **Publish**: publishing asks for confirmation. **Anyone can prepare a
   proposal; only an admin publishes.** The confirmation card shows the
   proposal's title and a « Voir l'aperçu » link.

A proposal you no longer want is discarded by its author or an admin.
Several proposals can be open at once.

```mermaid
flowchart LR
  R["Ask<br/>(anyone)"] --> P["Proposal<br/>(draft, checked)"]
  P --> V["« Aperçu »<br/>(preview)"]
  V -->|"more changes"| P
  V --> C{"Publish<br/>confirmation"}
  C -->|"an admin:<br/>« Autoriser »"| L["Live on<br/>the site"]
  C -->|"refused"| P
  P -.->|"discarded by its<br/>author or an admin"| D["Gone"]
```

## What it can change

- **Content**: pages, the home page's sections, collections and pieces
  (title, price, materials, photos, sold out, unique piece), menus,
  contact details.
- **Photos**: send a photo in the chat and ask to use it; it is added to
  the proposal (JPEG, PNG, WebP, GIF or AVIF, 5 MB at most; send HEIC
  photos as JPEG).
- **Design**: colours, fonts, layout, through the theme's settings or
  its templates.

It can also read the site (« qu'y a-t-il sur la page À propos ? »), check
that a page answers, and describe an image. With the page-screenshots
module it can take a screenshot of a page of your site (desktop or phone
size) to check the layout.

## History and undo

Every change is a commit with its author; every publication says who
prepared it and who approved it. Ask « annule la dernière publication »:
the assistant proposes the revert, which is published like any change.

## Several sites

A team can have up to three sites by default (main included; a
superadmin can change the limit). An admin adds or removes one on the
team page (« Sites »); each is served at
`<name>-<team>.desk.wagu.lu`.

## Where the site lives

The site's sources are in your team's workspace repository
(`sites/<name>/`). If your team has developers, they can work on the
same repository through the [code workspace](code-workspace.md) or
GitHub; the published site is always what is on its main branch.

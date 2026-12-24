# AI credit and models

## The team's credit

Each team has a **monthly AI credit** (10 USD in wagudesk's current
configuration; the superadmin can set another amount for a team).
« Crédit IA » at the bottom of the sidebar shows what is left, as a
gauge and an amount; the side panel shows it too. Everything the
assistant does with a model uses it: answers, tasks, dictation, image
reading. The credit renews on the 1st of the month (UTC).

When it runs out, the assistant cannot answer until the next month or
until extra credit is added.

## Extra credit

**Extra credit** is kept until used (it does not expire at the end of the
month): the month's spending beyond the monthly credit comes off it.

```mermaid
flowchart TD
  U["A model is used<br/>(answer, task, dictation, image)"] --> M{"Monthly credit<br/>left?"}
  M -->|yes| UM["Comes off the<br/>monthly credit"]
  M -->|no| E{"Extra credit<br/>left?"}
  E -->|yes| UE["Comes off the extra credit"]
  E -->|no| X["No answer until the 1st<br/>or extra credit is added"]
```

- **Admins** buy packs on the team page (« Acheter du crédit », paid by
  card through Stripe), or ask the assistant (it shows the pack and
  waits for confirmation).
- The superadmin can also offer credit.
- The team page lists past purchases (« Achats »).

## Models

The team uses one model by default (fast and economical). An **admin**
can switch to another model from wagudesk's curated list — European,
faster, more capable — on the team page (« Modèle », « Changer pour »)
or by asking the assistant (« passe sur Mistral »), after confirmation.
Each model shows its note and price; more capable models use the
credit faster.

Everyone can ask « quels modèles sont disponibles ? » or « combien
avons-nous consommé ? ».

A scheduled task can use its own model from that list. If the team's
model fails, the team's fallback model (when the superadmin set one)
takes over.

## Your own key or your own model

- **Your own OpenRouter key**: an admin can put the team's own OpenRouter
  key on the team page (« Votre propre clé OpenRouter »). wagudesk then no
  longer manages the credit; the gauge is hidden.
- **Your own model** (a self-hosted or private OpenAI-compatible
  endpoint): set up by the operator. The sidebar then shows « IA » and the
  endpoint's host; no cost is counted, only tokens. See
  [Team model and self-hosting](../SELF-HOSTING.md).

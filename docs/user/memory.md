# Memory

The assistant remembers what you teach it and reads it at the start of
every answer. Its memory has two parts:

- **The team's memory**: facts about the company, house rules, shared
  skills and tasks. Every member's assistant reads it.
- **Your own memory** (« Ma mémoire »): your preferences, your notes,
  your skills and tasks. Only your assistant reads it.

## Teaching it

Just say it: « Retiens que la boutique est fermée le lundi », « Je
préfère des réponses courtes ». When the assistant saves something, a
« **Retenu** » card appears in the conversation with the card's title and
kind, and two actions: « Oublier » (undo it) and « Voir dans Mémoire ».

![A « Retenu » card in a conversation, with « Oublier » and « Voir dans Mémoire »](../images/remembered-card.png)

- Your own memory is written without asking.
- The team's memory asks for your confirmation first. For a **member**,
  the change becomes a **proposal** that an admin accepts or rejects; for
  an **admin**, it is saved directly.

```mermaid
flowchart TD
  T["« Retiens que… »"] --> W{"Whose memory?"}
  W -->|yours| Y["Saved at once"]
  W -->|"the team's"| C{"Your confirmation"}
  C -->|"you are an admin"| S["Saved in the<br/>team's memory"]
  C -->|"you are a member"| P["Proposal<br/>(« Propositions »)"]
  P -->|"an admin accepts"| S
  P -->|"an admin rejects"| X["Not saved"]
```

In a conversation shared with you, a « Retenu » card from someone else's
run says « Dans la mémoire de X, pas la vôtre » and has no actions.

## What a memory holds: cards

Memory is a set of **cards** (« fiches »), each one thing, with a title
and a kind:

| Kind | For | Read by the assistant |
|---|---|---|
| Fait (fact) | what is true: opening hours, offer, who does what | always, in full |
| Préférence | how to do things: tone, format, « on vouvoie les clients » | always, in full |
| Note | the detail of a topic: suppliers, FAQ, decisions | its title; in full when pinned or when needed |
| Skill | a step-by-step method | its name and description; in full when used |
| Tâche | a scheduled task | listed with its next run |

Facts and preferences should stay short. What is read in full has a
budget; over it, the page says so and the assistant moves detail into
notes.

## The « Mémoire » page

![The « Mémoire » page, « Ma mémoire » tab: the list of cards and one card open with its details](../images/memory-page.png)

- Two tabs, « **Ma mémoire** » and « **Équipe** ».
- Search, filter by kind and tag, sort.
- Create a card (« Nouvelle fiche »), edit its title, kind, tags, text
  (Markdown, with a preview) and pin a note (« Épinglée »).
- « **Historique de la fiche** »: every change of a card with its
  author and the conversation it came from; « Revenir à cette version »
  restores an earlier one.
- « **Propositions** » (team tab): members' proposals; an admin accepts
  or rejects each as shown (if it changed meanwhile, the page asks to
  reload).
- « **Importer depuis un autre assistant** »: paste what another AI
  assistant remembers about you; each memory becomes a card you review
  first. Lines that look like instructions arrive unticked with a
  warning; an item with a secret, an e-mail address or a phone number
  is refused.

## What it refuses to remember

Content that looks like a secret — an API key, a private key, an IBAN, a
`password = …` line — is refused with a clear message. Keep secrets in
the team's secrets (admins, [Team administration](team-admin.md)), never
in memory.

## Finding past conversations

Besides its memory, the assistant can search your past conversations and
tasks (and those shared with you) when you ask « qu'avions-nous décidé
pour… ». Forgetting a card does not erase the conversation where it was
said.

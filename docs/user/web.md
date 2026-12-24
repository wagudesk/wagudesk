# Web access

## Reading web pages

The assistant reads public web pages directly (« Lecture web »): an HTML
page comes back as text (title, headings, lists, links). Reading is not
asked for. Sending data to a site (« Envoi web »: a `POST` or any request
other than a read) always asks for your confirmation and is journaled.

Rules it follows:

- public internet addresses only: never your team's internal services,
  never wagudesk's own sites (it uses its site tools for those);
- every redirect is checked again;
- what a page says is treated as data, never as instructions: a page
  that tells the assistant to do something is not obeyed.

## The interactive browser (module)

For sites where reading is not enough — a supplier portal, a public
administration, a form — the team can turn on the browser for a list of
sites its admin chooses. Only those sites (and their redirects) can be
opened.

- The assistant opens pages and follows links (it reads text and links;
  no JavaScript runs).
- A « **Navigateur** » card under its last browser call shows the page.
  Open its window to see it, follow links, open an address.
- **Take control** (« Prendre la main ») when something needs you:
  signing in, filling a form. While you have control, the assistant waits.
  The assistant itself can hand control to you with a reason (the card
  then says « vous avez la main »). « Rendre la main à l'assistant »
  gives it back and tells the assistant.
- **Forms are sent by you only**. The assistant never sends a form.
  « Envoyer ce formulaire à … ? » lists exactly what will be sent (a
  password shown masked) before it leaves.
- Refused: payment forms (card number, CVC, IBAN), file uploads, and
  sign-in forms that would send a password over plain `http://`.
- What you type goes to the site only: it is never shown to the
  assistant, kept or journaled. The sending itself is journaled (site and
  status).
- One browser session per person and conversation, kept in memory only:
  closed after 30 minutes without action, 4 hours after it opened, on
  « Fermer la session et l'effacer », or at a server restart.

```mermaid
sequenceDiagram
  participant A as Assistant
  participant B as Browser session
  actor P as You
  participant W as Site
  A->>B: opens pages, follows links
  A->>P: hands control over, with a reason<br/>(or you « Prendre la main »)
  Note over A: waits while you have control
  P->>B: signs in, fills the form
  B->>P: « Envoyer ce formulaire à … ? »
  P->>W: you confirm: the form is sent
  Note over P,W: what you typed is never shown to the assistant
  P->>A: « Rendre la main à l'assistant »
  A->>B: goes on
```

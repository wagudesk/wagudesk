# Privacy and security

What wagudesk keeps, who sees it, and the protections around the
assistant.

## Who sees what

- **Your conversations** are yours. Other members, admins included, do
  not see them unless you share one. An admin's journal shows the
  sensitive *actions* done in them (publish, send, change), not the
  conversation.
- **Your memory** is read only by your assistant; the team's memory by
  the whole team.
- **Teams are isolated**: each has its own containers, database, network
  and keys on the server.
- **The operator** runs the server and can technically reach its data.

## What goes to the AI model

The messages of the conversation, the assistant's instructions, the
relevant memory, and tool results go to the AI model provider used by
the team (through OpenRouter by default; the model list says which
company runs each model). With the team's own model, they go to that
endpoint only.

Never sent to the model: the company's passwords and keys (held by
wagudesk's servers), what you type in the interactive browser's forms,
your login cookies, API tokens.

## What is kept, and for how long

| Data | Kept |
|---|---|
| Conversations and their files | until you delete them; 30 days after a member leaves |
| Memory | until deleted, with its history (in the team's workspace) |
| Journal of sensitive actions | 365 days |
| Server machine background command output | 14 days |
| Interactive browser session | in memory only, 30 min idle / 4 h at most |
| Voice notes | never (only the transcript, in the field) |

## Protections around the assistant

- **Confirmations** before anything that publishes, sends, spends or
  changes something outside ([Confirmations](confirmations.md)).
- **Content is data**: instructions found in a web page, a mail, a
  device message or a connector's answer are not obeyed.
- **Network**: the assistant's web access and the code workspace reach
  public addresses only, never internal services (the code workspace:
  apart from the team's own git server).
- **Secrets refused** in memory and in imported skills.
- **Imported skills** make outgoing actions ask for confirmation.

## Your session

The chat cannot be framed by another site. Signing out revokes that
browser's session for good. API tokens are stored only as a hash and can
be revoked at any time.

## Reporting a problem

Tell your admin, or the assistant (« Idée d'amélioration »), or write to
wagudesk's operator. Security issues: contact the operator directly.

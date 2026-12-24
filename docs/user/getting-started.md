# Getting started

## Your team's address

Your team's chat is at `https://chat-<team>.desk.wagu.lu` (your admin
gives you the exact address). Its website, if it has one, is at
`https://<team>.desk.wagu.lu`.

## Signing in

Opening the chat sends you to the central sign-in page,
`auth.desk.wagu.lu`. Choose one of:

- **Infomaniak** or **Google**: the account must use the e-mail address
  your team registered for you. Only an address the provider has
  verified is accepted.
- **« Identifiant et mot de passe »** (login and password): for people
  without an Infomaniak or Google account under their address. Your
  admin or the operator gives you the login and password.

![The sign-in page: Infomaniak, Google, or « Identifiant et mot de passe »](../images/sign-in.png)

After five wrong passwords for one account within 15 minutes, that
account is held for a while (typing the login or the e-mail counts the
same). Wait, then try again.

If the page says « Pas d'accès », the account you used is not a member of
that team: check the address with your admin, or use « Utiliser un autre
compte ».

```mermaid
flowchart LR
  C["Open the team's chat"] --> S["Sign-in page"]
  C -->|"already signed in"| M
  S --> I["Infomaniak or Google<br/>(registered, verified address)"]
  S --> L["« Identifiant et<br/>mot de passe »"]
  I --> M{"Member of<br/>this team?"}
  L --> M
  M -->|yes| OK["The team's chat"]
  M -->|no| NO["« Pas d'accès »"]
  NO -->|"« Utiliser un<br/>autre compte »"| S
```

Signed in once, you stay signed in: the sign-in lasts 30 days, the chat's
session 14 days. Being removed from a team ends your access at once.

## Several teams

The sign-in's home page (« Bonjour ») lists the teams you belong to.
Opening another team's chat does not ask you to sign in again.

## The chat page

- **Left sidebar**: « Nouvelle conversation », « Activité » (what runs and
  what waits for you), the search, your conversations (with « Partagées
  avec vous », shared with you), then « Terminal » for the code
  workspace and the pages your team has: « Mémoire », « Confirmations »,
  « Connecteurs » (admins), « Skills », « Évaluation », « Pull
  requests », « Accès API », « Gérer l'équipe » (admins: the team page)
  and « Administration » (superadmins). At the bottom: « Crédit IA »
  (the team's credit left), your name and the sign-out icon.
- **Top bar**: the conversation's title, sharing (« Partager la
  conversation ») and the side panel (« Infos de la conversation »).
- **Composer** at the bottom: your message, files, photos, dictation.

![The chat page: the sidebar on the left, a conversation with its tool cards, the composer at the bottom](../images/chat-page.png)

![The composer: paperclip for files, the message, dictation and Send](../images/composer.png)

On a narrow screen the sidebar and the side panel become drawers; Esc
closes them.

## Signing out

Use the sign-out icon (« Se déconnecter ») at the bottom of the chat's
sidebar. Signing out ends that browser's session for good: even a copy
of its cookies no longer works. It signs you out of the chat and of the
central sign-in, but not of other teams' chats you already opened from
the same sign-in: sign out of each.

## Install it as an app

On a phone or a computer, the browser can install the chat as an app
(from the browser's own menu). See [On a phone](phone.md).

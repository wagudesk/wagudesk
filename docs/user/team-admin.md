# Team administration

For a team's **admins**. Your team page is at
`https://auth.desk.wagu.lu/team/<team>`, linked from the sign-in's home
page (« Bonjour »). Every change made there is saved in the team's
workspace with your name, and listed under « Changements de l'équipe ».

## Members (« Membres »)

- Add a member: e-mail, name, role, and optionally a GitHub account
  (invited to the team's repository). They then sign in with Infomaniak
  or Google under that address; the chat recognises them within a
  minute. A login and password is set by the operator.
- « Rendre admin » / « Retirer admin », « Retirer » (remove).
- Removing someone signs them out at once and revokes their API tokens;
  their conversations are deleted 30 days later.

![The « Membres » section of the team page (e-mail addresses blurred)](../images/team-members.png)

Admins can publish the site, write in the accounting and DNS, accept
memory proposals, change the confirmation rules, manage connectors,
authorise GitHub repositories, change the model and buy credit. Members
prepare and propose.

## Secrets (« Secrets de l'équipe »)

The credentials the team's tools use: a mailbox's password, the DNS
token, the Dolibarr key, the Telegram bot's token, the MQTT broker's
password. **Write only**: a secret is never shown again, only replaced or
removed. Saving one restarts the service that uses it (a few seconds).

## Sites (« Sites »)

Add a site (« Ajouter un site »; up to three with the main one by
default): it is created from a basic template, built and served at
`<name>-<team>.desk.wagu.lu`. « Retirer le site » takes it offline.

## GitHub (« GitHub de l'équipe »)

Install wagudesk's GitHub App on your organisation or account, then pick
the repositories the team works on (« Ajouter un dépôt »). They become
available to the code tools and, once authorised on the « Pull
requests » page, to draft pull requests.

## AI model and credit

« Modèle », « Acheter du crédit », « Votre propre clé OpenRouter »: see
[AI credit and models](credit-and-models.md).

## In the chat, for admins

- « **Confirmations** »: edit the team's rules
  ([Confirmations](confirmations.md)).
- « **Mémoire** » › « Équipe » › « Propositions »: accept or reject
  members' proposals ([Memory](memory.md)).
- « **Connecteurs** » ([Connectors](connectors-and-github.md)).
- « **Activité** » › « **Journal** »: the whole team's sensitive actions,
  with CSV export ([Tasks and activity](tasks-and-activity.md#journal)).
- « **Évaluation** » (trajectories module): export chosen conversations,
  reviewed and masked, to evaluate models. You preview each case (e-mails
  and phone numbers masked by default, secrets always), tick your
  consent, add the expected outcome, then download the file. A member
  exports her own conversations; an invitee cannot export. Exports are
  journaled.

## What only the superadmin changes

The team's name, its modules (the server machine options among them),
its monthly credit and its number of sites are set by wagudesk's
superadmin (« Réglages de l'équipe »). Its fallback model and its memory
format are set by the operator (`wgd team <id> set`).

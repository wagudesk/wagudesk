# Skills

A **skill** is a written method the assistant follows for a recurring
job: how to write a product page, how to chase an unpaid invoice. Skills
live in memory, the team's or yours, as a `SKILL.md` text. The assistant
looks for a matching skill before improvising.

Some skills come with wagudesk for every team (read only). Your team and
you can add your own:

- by asking the assistant (« fais-en un skill »): it proposes one (a
  « Skill proposé » card) that you save;
- from the **catalogue** or by **import**, on the « Skills » page, when
  your team has it on.

## The « Skills » page

Each skill of wagudesk's catalogue with its state for the team and for
you: not installed, installed (version N), « modifiée depuis » (changed
since), or another skill under that name. A newer version is shown, never
applied on its own.

![The « Skills » page: wagudesk's catalogue, each skill with its state and « Lire et installer »](../images/skills-page.png)

« **Lire et installer** »: choose a version, see what changed, what it
asks for and its whole text, then:

- « Installer pour l'équipe » (admins) or « Proposer à l'équipe »
  (members: a proposal an admin accepts in « Mémoire »);
- « Installer pour moi ».

Going back to an older version is the same click (« Revenir à … »).
Installing calls nothing and costs nothing: it is one change in memory,
kept in its history.

## Importing a skill

With import on, « **Importer un skill** » takes a third-party `SKILL.md`
(pasted or opened from a file, 32 KiB at most). Before anything is saved,
a **review** shows:

- the tools it names (and those that ask for confirmation), the web
  addresses it uses, its code blocks;
- warnings: contact data, a skill like one you have, a skill that makes
  the assistant contact outside sites.

It is **refused** when it contains a secret, hidden characters, raw HTML
or scripts, a long encoded block, or dangerous instructions (replacing
the assistant's instructions, bypassing a confirmation, looking for
secrets, destructive commands). Only the text of `SKILL.md` comes in: its
scripts and extra files are left out, and fields such as
`allowed-tools` grant nothing.

## Imported skills are handled with care

Once the assistant has read an imported skill in a conversation, every
action that could send data out asks for your confirmation until the end
of that conversation (see [Confirmations](confirmations.md)). Skills from
wagudesk's catalogue do not trigger this.

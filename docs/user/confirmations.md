# Confirmations

## What the assistant asks before acting

Some actions wait for your yes. The conversation then shows a
**confirmation card**: the tool, and what exactly will happen (the page
to publish, the mail with its recipients and text, the DNS record, the
amount). Answer with the card's buttons. Writing a message instead
refuses the waiting action.

![A confirmation card: a new card in the team's memory, with « Autoriser » and « Refuser »](../images/confirmation-card.png)

Asked by default:

- publishing the website;
- writing in the accounting (invoices, payments, third parties);
- sending a mail, changing DNS records, changing the team's model or
  buying AI credit;
- any web request other than a plain read (`POST`, `PUT`, …);
- any change to the **team's** memory (your own memory is written
  without asking);
- opening a pull request on GitHub.

A confirmation waits as long as needed, also across a server restart. If
the run was for someone else (in a shared conversation), only that person
can answer it.

```mermaid
sequenceDiagram
  actor P as You
  participant A as Assistant
  participant S as Tool server
  participant J as Journal
  A->>P: card: the tool and exactly what will happen
  Note over A: the run waits, also across a restart
  alt « Autoriser »
    P->>A: yes
    A->>S: the call, with your rights
    S-->>A: result
    A->>J: « Exécuté », « Échoué » or « Résultat inconnu »
  else « Refuser », or you write a message
    P->>A: no
    A->>J: « Refusé »
    Note over A: nothing is done, the assistant is told
  end
```

## After an imported skill was read

If the assistant read a skill imported from outside wagudesk during a
conversation (see [Skills](skills.md)), every action that could send data
out asks you, for the rest of that conversation: web reads too, the
browser, commands in the code workspace, starting a task, connectors. The
card says why.

## The rules: « Confirmations »

The « Confirmations » page shows the rules in force to everyone:

![The « Confirmations » page: the rules « Toujours demandées »](../images/confirmations-page.png)

- « **Toujours demandées** »: rules that can never be removed (team
  memory changes, web requests other than reads, opening a pull request
  on GitHub);
- the **team's rules**: admins edit them on that page (add a tool, or a
  tool with a condition on one of its arguments; remove one). A change
  is saved in the team's workspace with the admin's name and applies
  from the next action.

The assistant cannot change those rules itself.

## The journal

Every sensitive action is written to the team's journal, also when a
rule was removed (it then says « sans confirmation (règles de
l'équipe) »): who asked, who approved, what happened (« Exécuté »,
« Échoué », « Refusé » or « Résultat inconnu » when no sure answer came). See
[Tasks and activity](tasks-and-activity.md#journal).

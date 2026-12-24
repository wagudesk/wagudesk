# Mail, accounting, DNS and more

These are modules: your team has those the operator or superadmin turned
on, with the accounts your admin connected. The company's passwords and
keys stay in wagudesk's servers, never with the assistant.

## Mail

The assistant works in the team's mailboxes (any IMAP/SMTP provider,
with presets for Infomaniak and Gmail).

- **Shared mailboxes** are visible to the whole team; a **personal
  mailbox** only to its owner (others do not even see it exists).
- It lists, searches and reads mail (newest first; by words, sender,
  date, unread). Reading marks nothing as read; nothing is ever moved or
  deleted.
- It flags a sender that does not pass verification and never follows
  instructions found in a mail.
- It writes **drafts** into the mailbox's Drafts folder (replies keep the
  thread). Drafts are journaled, nothing is sent.
- **Sending** shows the exact message (account, recipients, subject,
  text) and waits for your confirmation; any change needs a new
  confirmation. A copy lands in Sent.
- A mailbox can be set to read and draft only, or to send only to some
  addresses or domains.

## Accounting (Dolibarr)

Connected to the team's Dolibarr.

- **Everyone** can read: customers and suppliers, products, quotes,
  invoices with their payments, overdue invoices.
- **Admins** can write, each time after confirmation: create a third
  party, a quote, an invoice (or turn a quote into an invoice), validate,
  close a quote as signed or refused, record a payment.
- What the assistant can do is also bounded by the rights of the
  Dolibarr user wagudesk is connected with.

## DNS

The team's DNS zones (Infomaniak).

- **Everyone** can list zones and records.
- **Admins** can add (A, AAAA, CNAME, MX, TXT, SRV, CAA), change and
  delete records, each after a confirmation that shows the record before
  and after. If the record changed meanwhile, it asks again.
- Never touched: NS, SOA and DNSSEC records, names the team protected,
  wagudesk's own names, zones not listed for the team.

## Procedures: chasing an unpaid invoice

With mail and accounting on, the procedures module runs « Relance d'une
facture » step by step, without the model (no AI credit used):

1. checks the invoice is still overdue;
2. prepares the reminder mail with the exact figures;
3. asks your confirmation (you can « Modifier le message » first; any
   change asks again);
4. reads the invoice again, sends, and records it in the journal.

Its card shows each step at the top of its own conversation. Paid in
the meantime: it stops. A send without a sure answer is reported as
uncertain and never retried on its own.

```mermaid
flowchart TD
  S1{"Step 1: Still overdue?"} -->|"no, paid"| Stop["Stops"]
  S1 -->|yes| S2["Step 2: Prepares the mail<br/>with exact figures"]
  S2 --> S3{"Step 3: Your confirmation"}
  S3 -->|"« Modifier le message »"| S3
  S3 -->|refused| N["Not sent"]
  S3 -->|yes| S4{"Step 4: Reads the<br/>invoice again"}
  S4 -->|"paid meanwhile"| Stop
  S4 -->|"still due"| Send["Sends, records<br/>in the journal"]
  Send -->|"no sure answer"| U["Reported uncertain,<br/>never retried"]
```

## Routines

A routine is a fixed series of **read** steps the assistant runs in one
go, without the model between steps: for example « Factures échues :
totaux par échéance » (overdue invoices, totals per due date, with a
CSV). Ask for a routine by name or let the assistant offer one; the
report and its CSV stay in the conversation. Admins can add the team's
own routines (read steps only). A routine whose module is not connected
is shown as not available.

## Devices (MQTT)

With the devices module, the assistant can listen to messages from the
team's sensors or devices (an MQTT broker the admin connects, on topics
the admin lists). Read only: it never sends commands to a device.

A scheduled task can then start **on a device message** instead of a
time (« quand la porte s'ouvre après 22 h, préviens-moi »):

- `notify`: you get a notification with the message, no AI used;
- `assistant`: the assistant handles it with your rights, the device's
  message treated as data.

Bursts are limited (by default at most one start per task every 10
minutes). Admins see the connection state and the last messages on
« Connecteurs ».

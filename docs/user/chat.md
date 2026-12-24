# Chat

## Conversations

« Nouvelle conversation » starts one; it gets a title from its first
messages. Your conversations are yours: other members never see them
unless you [share](sharing.md) one. Delete a conversation from its menu
in the sidebar; its files go with it.

**Search**: « Rechercher dans les messages » in the sidebar finds words,
an exact "phrase" or excludes a -word in your past messages and those of
conversations shared with you (accents do not matter). A result opens
the conversation on that message.

## Writing to the assistant

Type and press Enter (Shift+Enter for a new line). The assistant answers
as it goes; its tool calls appear as small cards (« Lecture web »,
« Publication du site », …) between its texts. While it works, a small
dot at the bottom shows it is busy.

![A question, the « Lecture web » tool card (done), then the answer](../images/tool-card.png)

*Click a tool card to see the detail of the call.*

**Write while it works.** A message sent during a run is not lost and
does not interrupt a tool in the middle: « Envoyer maintenant » queues it
and the assistant reads it at its next step (« Sera lu à la prochaine
étape »).

**Stop.** « Arrêter » stops the run at once. The page then says
« Réponse arrêtée. » under the last answer. Messages you queued are kept,
unanswered.

## Files, images and photos

- Attach up to 8 files per message (20 MB each), by the paperclip, by
  pasting or by dropping them on the page. On a phone, « Prendre une
  photo » opens the camera.
- The assistant gets each file's name, type and size; it reads the text
  of small text files directly and can open the others with its tools.
- Images (PNG, JPEG, WebP or GIF, up to 4 per message, 5 MB each) are
  shown to the model when it can see images; otherwise it reads them
  with a vision tool when needed. Other images are attached as files.
- Every file of a conversation is listed in the side panel, under
  « Fichiers », including the files the assistant produces for you (a
  CSV export, a file from the code workspace). Click to open or download.

## Dictation

With the dictation module, a microphone button in the composer records a
voice note (5 minutes at most), or takes an audio file you pick, paste or
drop. The transcript lands in the input field, after what is already
there, for you to read and correct; nothing is sent until you press
Send. The audio is not kept anywhere. Transcription uses the team's AI
credit.

## The side panel (« Infos »)

Open it from the top bar.

![The side panel « Infos »: state, sharing, steps, AI credit, links, files and « Affichage des actions »](../images/side-panel.png)

It shows:

- the run's **state**: in progress (with the current action), waiting
  for your confirmation (with a link to each), messages waiting for the
  next step, a failure;
- the team's **AI credit**;
- the **links** found in the conversation, newest first (« Aperçu » for a
  site preview);
- the conversation's **files**;
- « **Affichage des actions** »: how tool calls are shown —
  « Ouvert » (every detail open), « Normal » (one line per call) or
  « Compact » (one line per series of calls, click to unfold). Your
  choice is remembered in this browser;
- « **Partage** » (see [Sharing](sharing.md)).

## When the network drops

A band says « Hors connexion ». A message sent without network stays in
the field with « Pas de réseau : le message n'est pas parti » — text,
images and files kept. Send it again once you are back online; it is
never sent twice.

## When something goes wrong

- A tool that fails shows its error in its card; the assistant usually
  explains and tries another way, and stops after two failures.
- If a run was cut by a server restart, it resumes once on its own and
  says so in the conversation.
- The assistant can note an idea to improve its own tools (« Idée
  d'amélioration » card); « Publier sur GitHub » opens a pre-filled issue
  for wagudesk's developers.

# Connectors and GitHub

## Connectors

Connectors add third-party tools to the assistant, from a catalogue
wagudesk keeps and checks. They are **read only**. The first one is
DeepWiki (questions about public GitHub repositories' documentation).

The « **Connecteurs** » page (admins only):

- what each connector can read and what leaves the team when it is used;
- « **Activer…** »: tick that you read it, type its credential if it
  needs one, « Activer ». The connector is reached first and refused if it
  does not answer;
- « **Vérifier** » (lists its tools), « **Changer l'identifiant** » (its
  credential), « **Désactiver** ».

Once on, every member's assistant can use it. A credential is never
shown again after it is saved. What a connector returns is treated as
data, not instructions. Members do not see the page; their assistant
still uses the connectors that are on.

## Pull requests on GitHub

If your team connected its own GitHub (team page, « GitHub de
l'équipe »), the assistant can open **draft** pull requests on the
repositories an admin authorised:

- The « **Pull requests** » page lists your GitHub repositories; an admin
  authorises or withdraws each one.
- The assistant works on a branch (in the code workspace or through its
  git tools). When you ask, it proposes a pull request: the confirmation
  card shows the repository, `branch → base`, files and commits as GitHub
  sees them.
- After your yes, a card shows the link, the draft state and the checks
  (« en attente », « en cours », « réussi », « échoué », « aucun
  test »), with « Actualiser ».
- Never: a pull request from the default or a protected branch, a merge,
  or a duplicate (it finds the one already open).

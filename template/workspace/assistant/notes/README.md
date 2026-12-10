# Notes de l'équipe

Le savoir de détail de l'assistant pour toute l'équipe : fournisseurs,
tarifs négociés, questions fréquentes des clients, décisions prises.
Un fichier par sujet (`<sujet>.md`), court, qui commence par son titre :

```markdown
# Fournisseurs d'argent

- Métaux Dupont : livraison en 3 jours, commande avant midi.
```

L'assistant voit dans ses instructions la liste des notes (chemin et
titre, pas le contenu) et lit une note quand le sujet revient.
`assistant/context.md` reste court : ce qui sert à chaque conversation.

Il écrit ici après le oui de la personne (une proposition, si elle n'est
pas admin). Jamais de mot de passe, de clé ni de coordonnées bancaires.
Ce fichier n'apparaît pas dans la liste.

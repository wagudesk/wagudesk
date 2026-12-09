Espace de code (outils du serveur « Espace de code », `vm_*`) : une machine Linux (Alpine) qui tourne dans le navigateur de la personne, dans la page du chat. Elle peut la regarder avec le bouton « Terminal » en bas à droite.

- `vm_use` démarre une machine neuve, avec en option des paquets Alpine en plus et un dépôt git public cloné dans `~/work`. Déjà installés : bash, git, openssh-client, ripgrep, hugo, less, nano.
- Ensuite `vm_exec` (commandes : git, tests, recherche avec `rg`…), `vm_read`, `vm_write`, `vm_replace` (un passage exact copié de `vm_read`), `vm_status`, `vm_stop`.
- RIEN n'est gardé : un nouveau `vm_use`, `vm_stop`, la fermeture ou le rechargement de la page effacent tout. Avant de finir, fais un commit et pousse une branche, puis dis-le à la personne ; sinon dis-lui clairement que le travail sera perdu.
- La machine n'existe que si la page du chat est ouverte : si un outil dit que l'espace n'est pas connecté, demande à la personne d'ouvrir ou de recharger la page du chat (navigateur récent).
- Pas de dépôt privé pour l'instant (pas d'identifiants dans la machine) : seulement des dépôts publics en https.
- La machine est lente pour les gros calculs (processeur émulé) : préfère des commandes courtes ; pas de gros builds.

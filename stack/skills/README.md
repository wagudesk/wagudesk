# Skills communs (wagudesk)

Des skills pour **toutes les équipes**, en lecture seule (docs/MEMORY.md
M7) : un dossier par skill, `<nom>/SKILL.md` (en-tête YAML `name` et
`description`, puis les étapes), comme les skills d'une équipe
(`skills/` du dépôt `workspace`) ou d'un membre (`skills/` de
`user-<login>`).

- Livrés dans l'image de l'agent (`/srv/skills`, `AGENT_SKILLS_DIR` ;
  contexte de build `skills`, `stack/images.yml`), lus au démarrage :
  un changement ici part avec la prochaine image (`wgd deploy`).
- Listés dans l'index des skills du prompt avec la mention « commun »,
  lus par `skill_read`.
- Priorité par nom : le skill du membre passe avant celui de l'équipe,
  celui de l'équipe avant le commun. Une équipe adapte donc un skill
  commun en écrivant le sien du même nom.
- Ce fichier (et tout ce qui n'est pas `<nom>/SKILL.md`) est ignoré.

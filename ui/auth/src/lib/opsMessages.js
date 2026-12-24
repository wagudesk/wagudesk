// The words of a team's operations, backups and deletion (superadmin page;
// stack/auth/src/api_ops.rs, cp/src/serve_ops.rs): task labels and error codes.

export const OPS_ACTIONS = {
  'op.deploy': "Redéploiement de l'équipe",
  'op.sync-users': 'Resynchronisation des membres',
  'op.connect-mcp': 'Accès MCP régénérés',
  'op.persona': 'Persona régénérée',
  'op.sites': 'Reconstruction des sites',
  'op.pull': "Mise à jour de l'espace depuis GitHub",
  'backup.run': 'Sauvegarde',
  'backup.restore': "Restauration d'une sauvegarde",
  'team.delete': "Suppression de l'équipe",
}

/** The message of an operation's error code, or null (not one of ours). */
export function opsError(code) {
  switch (code) {
    case 'superadmin': return 'Réservé aux superadmins de wagudesk.'
    case 'confirm': return "Confirmation incorrecte : tapez exactement l'identifiant de l'équipe."
    case 'backup': return 'Sauvegarde inconnue : rechargez la liste.'
    case 'backups': return 'La liste des sauvegardes est indisponible (stockage S3 injoignable ou non configuré).'
    case 'op': return 'Opération inconnue.'
    default: return null
  }
}

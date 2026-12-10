// Tools as people read them: "<server>__<tool>" → a label in French.

const SERVERS = { site: 'Site', git: 'Code', code: 'Espace de code', memory: 'Mémoire', compta: 'Compta', mail: 'Mail', dns: 'DNS', llm: 'IA' }

const TOOLS = {
  site_overview: 'Plan du site', site_read: 'Lecture d\'une page', proposal_start: 'Nouvelle proposition',
  page_edit: 'Modification d\'une page', piece_upsert: 'Fiche produit', page_delete: 'Suppression d\'une page',
  proposal_preview: 'Aperçu', proposal_publish: 'Publication du site', proposal_discard: 'Abandon d\'une proposition',
  proposal_list: 'Propositions en attente', site_history: 'Historique du site', publication_revert: 'Annulation d\'une publication',
  image_read: 'Lecture d\'une image', whoami: 'Qui suis-je',
  repo_list: 'Dépôts', branch_list: 'Branches', branch_create: 'Nouvelle branche', git_log: 'Historique',
  git_diff: 'Différences', file_list: 'Fichiers', file_read: 'Lecture d\'un fichier', src_get: 'Lecture de fichiers',
  file_write: 'Écriture d\'un fichier', file_replace: 'Modification d\'un fichier', file_delete: 'Suppression d\'un fichier',
  src_apply: 'Modifications de fichiers',
  memory_list: 'Contenu de la mémoire', memory_read: 'Lecture de la mémoire', memory_write: 'Mémorisation', memory_delete: 'Oubli',
  memory_proposals: 'Propositions pour la mémoire', memory_accept: 'Acceptation d\'une proposition', memory_reject: 'Refus d\'une proposition',
  skill_read: 'Lecture d\'un skill',
  vm_use: 'Démarrage de l\'espace de code', vm_exec: 'Commande', vm_read: 'Lecture d\'un fichier', vm_write: 'Écriture d\'un fichier',
  vm_replace: 'Modification d\'un fichier', vm_git_clone: 'Clonage d\'un dépôt', vm_stop: 'Arrêt de l\'espace de code', vm_status: 'État de l\'espace de code',
  compta_thirdparties: 'Clients et fournisseurs', compta_thirdparty: 'Fiche client', compta_products: 'Catalogue',
  compta_proposals: 'Devis', compta_proposal: 'Devis', compta_invoices: 'Factures', compta_invoice: 'Facture',
  compta_payment_setup: 'Moyens de paiement', compta_create_thirdparty: 'Nouveau client', compta_create_proposal: 'Nouveau devis',
  compta_validate_proposal: 'Validation d\'un devis', compta_close_proposal: 'Clôture d\'un devis', compta_create_invoice: 'Nouvelle facture',
  compta_validate_invoice: 'Validation d\'une facture', compta_add_payment: 'Enregistrement d\'un paiement',
  mail_accounts: 'Boîtes mail', mail_folders: 'Dossiers', mail_list: 'Messages', mail_read: 'Lecture d\'un mail',
  mail_draft: 'Brouillon', mail_send: 'Envoi d\'un mail',
  dns_zones: 'Domaines', dns_records: 'Enregistrements DNS', dns_add: 'Ajout DNS', dns_update: 'Modification DNS', dns_delete: 'Suppression DNS',
  llm_usage: 'Crédit IA', llm_models: 'Modèles', llm_use_model: 'Changement de modèle', llm_add_credit: 'Achat de crédit',
}

export function toolLabel(name) {
  const [server, tool] = name?.includes('__') ? name.split('__', 2) : [null, name ?? '']
  return {
    server: server ? SERVERS[server] ?? server : null,
    label: TOOLS[tool] ?? tool.replace(/_/g, ' '),
    raw: name,
  }
}

/** Arguments as short "key: value" lines (long values cut). */
export function argLines(args) {
  if (!args || typeof args !== 'object') return []
  return Object.entries(args).map(([k, v]) => {
    let s = typeof v === 'string' ? v : JSON.stringify(v)
    if (s.length > 400) s = s.slice(0, 400) + '…'
    return [k, s]
  })
}

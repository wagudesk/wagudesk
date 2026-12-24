// Tools as people read them: "<server>__<tool>" → a label in French.

const SERVERS = { agent: 'Assistant', site: 'Site', git: 'Code', code: 'Espace de code', memory: 'Mémoire', compta: 'Compta', mail: 'Mail', dns: 'DNS', llm: 'IA', browser: 'Navigateur' }

const TOOLS = {
  site_overview: 'Plan du site', site_read: 'Lecture d\'une page', proposal_start: 'Nouvelle proposition',
  page_edit: 'Modification d\'une page', piece_upsert: 'Fiche produit', page_delete: 'Suppression d\'une page',
  proposal_preview: 'Aperçu', proposal_publish: 'Publication du site', proposal_discard: 'Abandon d\'une proposition',
  proposal_list: 'Propositions en attente', site_history: 'Historique du site', publication_revert: 'Annulation d\'une publication',
  page_check: 'Vérification d\'une page en ligne',
  image_read: 'Lecture d\'une image', photo_upload: 'Photo ajoutée au site', whoami: 'Qui suis-je',
  repo_list: 'Dépôts', branch_list: 'Branches', branch_create: 'Nouvelle branche', git_log: 'Historique',
  git_diff: 'Différences', file_list: 'Fichiers', file_read: 'Lecture d\'un fichier', src_get: 'Lecture de fichiers',
  file_write: 'Écriture d\'un fichier', file_replace: 'Modification d\'un fichier', file_delete: 'Suppression d\'un fichier',
  src_apply: 'Modifications de fichiers',
  memory_list: 'Contenu de la mémoire', memory_read: 'Lecture de la mémoire', memory_search: 'Recherche dans la mémoire', memory_write: 'Mémorisation', memory_append: 'Ajout en mémoire',
  memory_edit: 'Correction de la mémoire', memory_delete: 'Oubli',
  memory_proposals: 'Propositions pour la mémoire', memory_accept: 'Acceptation d\'une proposition', memory_reject: 'Refus d\'une proposition',
  skill_read: 'Lecture d\'un skill',
  card_list: 'Fiches de la mémoire', card_read: 'Lecture d\'une fiche', card_add: 'Nouvelle fiche', card_edit: 'Modification d\'une fiche', card_delete: 'Suppression d\'une fiche',
  vm_use: 'Démarrage de l\'espace de code', vm_exec: 'Commande', vm_read: 'Lecture d\'un fichier', vm_write: 'Écriture d\'un fichier',
  vm_replace: 'Modification d\'un fichier', vm_git_clone: 'Clonage d\'un dépôt', vm_stop: 'Arrêt de l\'espace de code', vm_status: 'État de l\'espace de code',
  vm_put: 'Fichier mis dans la machine', vm_get: 'Fichier pour vous', vm_exec_background: 'Commande en arrière-plan', vm_job: 'Suivi d\'une commande',
  compta_thirdparties: 'Clients et fournisseurs', compta_thirdparty: 'Fiche client', compta_products: 'Catalogue',
  compta_proposals: 'Devis', compta_proposal: 'Devis', compta_invoices: 'Factures', compta_invoice: 'Facture',
  compta_payment_setup: 'Moyens de paiement', compta_create_thirdparty: 'Nouveau client', compta_create_proposal: 'Nouveau devis',
  compta_validate_proposal: 'Validation d\'un devis', compta_close_proposal: 'Clôture d\'un devis', compta_create_invoice: 'Nouvelle facture',
  compta_validate_invoice: 'Validation d\'une facture', compta_add_payment: 'Enregistrement d\'un paiement',
  mail_accounts: 'Boîtes mail', mail_folders: 'Dossiers', mail_list: 'Messages', mail_read: 'Lecture d\'un mail',
  mail_draft: 'Brouillon', mail_send: 'Envoi d\'un mail',
  dns_zones: 'Domaines', dns_records: 'Enregistrements DNS', dns_add: 'Ajout DNS', dns_update: 'Modification DNS', dns_delete: 'Suppression DNS',
  llm_usage: 'Crédit IA', llm_models: 'Modèles', llm_use_model: 'Changement de modèle', llm_add_credit: 'Achat de crédit',
  list_tools: 'Liste des outils', task_history: 'Tâches passées', conversation_search: 'Recherche dans les conversations', http_fetch: 'Lecture web', improvement_note: 'Idée d\'amélioration',
  skill_suggest: 'Suggestion de skill',
  wagudesk_release: 'Mise en production de wagudesk', wagudesk_release_status: 'Suivi de la mise en production',
  github_pr_open: 'Ouverture d\'une pull request', github_pr_status: 'Suivi d\'une pull request', github_pr_merge: 'Merge d\'une pull request',
  browser_open: 'Navigation', browser_handover: 'Main donnée à la personne', browser_close: 'Fermeture du navigateur',
  procedure_start: 'Procédure de relance',
  routine_list: 'Routines', routine_run: 'Routine',
  task_start: 'Sous-agent', task_status: 'État des sous-agents', task_wait: 'Attente des sous-agents', task_cancel: 'Arrêt d\'un sous-agent',
}

/** args: the call's, when known (an http_fetch that sends, not reads, says so). */
export function toolLabel(name, args) {
  const [server, tool] = name?.includes('__') ? name.split('__', 2) : [null, name ?? '']
  const sends = tool === 'http_fetch' && typeof args?.method === 'string' && !['GET', 'HEAD'].includes(args.method.trim().toUpperCase())
  return {
    server: server ? SERVERS[server] ?? server : null,
    label: sends ? 'Envoi web' : TOOLS[tool] ?? tool.replace(/_/g, ' '),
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

/** The assistant's improvement note (agent/src/builtin.rs): shown as a card. */
export const isNote = (name) => name === 'improvement_note' || !!name?.endsWith('__improvement_note')

const KINDS = { fait: 'fait', preference: 'préférence', note: 'note', skill: 'skill', tache: 'tâche' }

/** A write to the member's own memory that went through (docs/MEMORY.md
 *  M3): the « Retenu » card's {path, commit, passage, old, whole, title,
 *  kind}; else null. Relies on the result's text, `<path>: saved
 *  (<commit>)` (agent/src/memory.rs `change_on`, cards.rs `card_change`),
 *  checked by tests/agent.mjs. A card (card_add, card_edit: §12.3) shows
 *  its title and kind; its path comes from the result. */
export function remembered(call, result) {
  const card = /^(?:memory__)?card_(add|edit)$/.exec(call?.name ?? '')
  const m = card ?? /^(?:memory__)?memory_(append|edit|write)$/.exec(call?.name ?? '')
  const a = call?.args
  if (!m || a?.scope !== 'me' || !result?.ok || (!card && typeof a.path !== 'string')) return null
  const saved = /^([^\s:]+): saved \(([0-9a-f]{7,40})\)/m.exec(result.text || '')
  if (!saved) return null
  const commit = saved[2]
  if (card) {
    let passage = String((a.old != null ? a.new : a.body) ?? '').trim()
    if (passage.length > 600) passage = passage.slice(0, 600) + '…'
    const kind = KINDS[m[1] === 'add' ? a.kind : a.kind ?? ''] ?? null
    return { path: saved[1], commit, passage, old: a.old != null ? String(a.old) : null, whole: false, title: a.title ?? (m[1] === 'edit' ? String(a.id ?? '') : null), kind }
  }
  let passage = String((m[1] === 'append' ? a.text : m[1] === 'edit' ? a.new : a.content) ?? '').trim()
  if (passage.length > 600) passage = passage.slice(0, 600) + '…'
  return { path: a.path, commit, passage, old: m[1] === 'edit' ? String(a.old ?? '') : null, whole: m[1] === 'write' }
}

/** A gate rule (agent/src/tools.rs) in words: {tool, when, rule}. */
export function ruleText(rule) {
  const [tool, cond] = rule.includes('+') ? [rule.slice(0, rule.indexOf('+')), rule.slice(rule.indexOf('+') + 1)] : [rule, null]
  let when = 'à chaque appel'
  if (cond?.includes('!=')) { const [a, v] = cond.split('!='); when = `quand ${a} n'est pas ${v}` }
  else if (cond?.includes('=')) { const [a, v] = cond.split('='); when = `quand ${a} = ${v}` }
  else if (cond) when = `quand « ${cond} » est donné (l'appel qui confirme)`
  return { tool, when, rule, ...toolLabel(tool) }
}

/** Whether a rule names this tool ("server__tool" or "tool"). */
export function ruleNames(rule, name) {
  const tool = rule.split('+')[0]
  return tool === name || tool === name.split('__').at(-1)
}

/** A sub-agent started (task_start, agent/src/subtasks.rs): its id from the
 *  result `Sub-agent started: <id>.`; else null. */
export function subAgentId(result) {
  if (!result?.ok) return null
  return /^Sub-agent started: ([0-9a-f-]{36})\./.exec(result.text || '')?.[1] ?? null
}

/** A skill suggested (skill_suggest, agent/src/suggest.rs): its id from the
 *  result `Skill suggestion <id> …`; else null (refused: a tool line). */
export function suggestionId(call, result) {
  if (!/^(?:agent__)?skill_suggest$/.test(call?.name ?? '') || !result?.ok) return null
  return /^Skill suggestion ([0-9a-f-]{36}) /.exec(result.text || '')?.[1] ?? null
}

/** A pull request on GitHub (agent/src/github.rs, docs/BACKLOG.md 13):
 *  github_pr_open or github_pr_status that answered with one (`Pull
 *  request #<n> …`): {repo, branch, number}; else null (refused, none yet:
 *  a tool line). */
export function pullRequest(call, result) {
  if (!/^(?:agent__)?github_pr_(open|status)$/.test(call?.name ?? '') || !result?.ok) return null
  const n = /^Pull request #(\d+) /.exec(result.text || '')?.[1]
  const a = call.args ?? {}
  if (!n || typeof a.repo !== 'string' || typeof a.branch !== 'string') return null
  return { repo: a.repo, branch: a.branch, number: Number(n) }
}

/** A procedure started (procedure_start, agent/src/procedure.rs): its id
 *  from the result `Procedure started: <id>.`; else null. */
export function procedureId(call, result) {
  if (!/^(?:agent__)?procedure_start$/.test(call?.name ?? '') || !result?.ok) return null
  return /^Procedure started: ([0-9a-f-]{36})\./.exec(result.text || '')?.[1] ?? null
}

/** A release of wagudesk (agent/src/release_tool.rs): wagudesk_release
 *  started (`Release started: …`) or wagudesk_release_status that found a
 *  run (`Release of <short> (commit <sha>)…`): {commit}; else null (refused,
 *  no run yet: a tool line). */
export function releaseOf(call, result) {
  if (!/^(?:agent__)?wagudesk_release(_status)?$/.test(call?.name ?? '') || !result?.ok) return null
  const text = result.text || ''
  if (!/^Release (started:|of )/.test(text)) return null
  const commit = /\(commit ([0-9a-f]{40})\)/.exec(text)?.[1] ?? (typeof call.args?.commit === 'string' && /^[0-9a-f]{40}$/.test(call.args.commit) ? call.args.commit : null)
  return commit ? { commit } : null
}

/** Whether a call releases wagudesk (its gate shows the server's preview). */
export const opensRelease = (name) => /^(?:agent__)?wagudesk_release$/.test(name ?? '')

/** Whether a call opens a pull request (its gate shows a preview). */
export const opensPr = (name) => /^(?:agent__)?github_pr_open$/.test(name ?? '')

/** Whether a call merges a pull request (its gate shows the server's preview: agent/src/merge.rs). */
export const mergesPr = (name) => /^(?:agent__)?github_pr_merge$/.test(name ?? '')

/** A call of the interactive browser (agent/src/browser.rs, docs/BACKLOG.md 12). */
export const isBrowser = (name) => /^browser__browser_(open|handover|close)$/.test(name ?? '')
/** A routine's run (routine_run, agent/src/routine.rs): its card opens on
 *  its report, the result as wgd-agent computed it. */
export const isRoutine = (name) => /^(?:agent__)?routine_run$/.test(name ?? '')

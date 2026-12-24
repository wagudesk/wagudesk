import { base } from './base.js'

// wgd-agent's API (docs/PROJECT.md §4, Agent container), same origin: the gateway signs people
// in and adds who speaks; in dev, vite's proxy does (vite.config.js).

export class ApiError extends Error {
  /** `data`: the whole JSON answer (e.g. the thread of a run already going). */
  constructor(status, message, data = null) {
    super(message)
    this.status = status
    this.data = data
  }
}

// No network (fetch itself fails, « Failed to fetch »): status 0, said in French.
export const OFFLINE = 'Réseau injoignable : réessayez au retour du réseau.'
async function reach(url, init) {
  try { return await fetch(url, init) } catch { throw new ApiError(0, OFFLINE) }
}

async function call(method, path, body) {
  const res = await reach(`${base}/api/v1${path}`, {
    method,
    headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    cache: 'no-store',
  })
  let json = null
  try { json = await res.json() } catch {}
  if (!res.ok) throw new ApiError(res.status, json?.error || `erreur ${res.status}`, json)
  return json
}

export const api = {
  me: () => call('GET', '/me'),
  threads: () => call('GET', '/threads').then((r) => r.threads),
  create: (id) => call('PUT', `/threads/${id}`),
  thread: (id) => call('GET', `/threads/${id}`),
  remove: (id) => call('DELETE', `/threads/${id}`),
  // Shared conversations (agent/src/share.rs, docs/BACKLOG.md 09): role "read" or "write".
  shares: (id) => call('GET', `/threads/${id}/shares`),
  share: (id, login, role, acknowledged) => call('PUT', `/threads/${id}/shares/${encodeURIComponent(login)}`, { role, acknowledged }),
  unshare: (id, login) => call('DELETE', `/threads/${id}/shares/${encodeURIComponent(login)}`),
  follow: (id, login) => call('PUT', `/threads/${id}/follow`, { login }),
  // Full-text search of my messages (agent/src/search.rs): [{thread, title, kind, message, role, at, snippet: [{text, hit}]}].
  search: (q, limit) => call('GET', `/search?${new URLSearchParams({ q, ...(limit ? { limit } : {}) })}`).then((r) => r.results),
  send: (id, msg) => call('POST', `/threads/${id}/messages`, msg),
  cancel: (id) => call('POST', `/threads/${id}/cancel`),
  answer: (id, call_, allow) => call('POST', `/threads/${id}/gates/${encodeURIComponent(call_)}`, { allow }),
  permissions: () => call('GET', '/permissions'),
  // Connectors (agent/src/connectors.rs, docs/BACKLOG.md 11): the catalogue, which are on; admins change them.
  connectors: () => call('GET', '/connectors'),
  connectorOn: (id, credential, acknowledged) => call('PUT', `/connectors/${encodeURIComponent(id)}`, { credential: credential || null, acknowledged }),
  connectorOff: (id) => call('DELETE', `/connectors/${encodeURIComponent(id)}`),
  connectorCheck: (id) => call('POST', `/connectors/${encodeURIComponent(id)}/check`),
  setPermissions: (ask) => call('PUT', '/permissions', { ask }),
  tasks: () => call('GET', '/tasks').then((r) => r.tasks),
  // Notifications (agent/src/notify.rs): {ids} or {all: true}.
  notifications: () => call('GET', '/notifications'),
  notificationsRead: (which) => call('POST', '/notifications/read', which),
  // The journal of sensitive actions (agent/src/journal.rs): {kind, state, person, from, to, before}.
  journal: (f = {}) => call('GET', `/journal?${new URLSearchParams(f)}`),
  // Pull requests on GitHub (agent/src/github.rs, docs/BACKLOG.md 13): the
  // team's repositories (an admin authorises them), a branch's pull request.
  github: () => call('GET', '/github'),
  githubAllow: (name, on) => call(on ? 'PUT' : 'DELETE', `/github/repos/${encodeURIComponent(name)}`),
  githubPr: (repo, branch) => call('GET', `/github/pr?${new URLSearchParams({ repo, branch })}`),
  // wagudesk put in production (agent/src/release_tool.rs): the gate's preview, the run's card.
  releasePreview: (commit) => call('GET', `/release/preview?${new URLSearchParams({ commit })}`),
  releaseRun: (commit) => call('GET', `/release/run?${new URLSearchParams({ commit })}`),
  // The gate's preview of a merge (agent/src/merge.rs): what GitHub says now.
  githubMerge: (repo, number) => call('GET', `/github/merge?${new URLSearchParams({ repo, number: String(number) })}`),
  // Trajectories for the evaluation of models (agent/src/trajectory.rs, docs/BACKLOG.md 24):
  // the conversations I may export; a preview (nothing written) and its digest.
  trajectories: () => call('GET', '/trajectories'),
  trajectoriesPreview: (choice) => call('POST', '/trajectories/preview', choice),
  // The interactive browser (agent/src/browser.rs, docs/BACKLOG.md 12): my
  // session in a conversation; take or give back the control; as the person,
  // open a link or an address, send a form (after her yes).
  browser: (t) => call('GET', `/browser/${t}`),
  browserControl: (t, take) => call('POST', `/browser/${t}/control`, { take }),
  browserOpen: (t, target) => call('POST', `/browser/${t}/open`, target),
  browserSubmit: (t, form, values, button) => call('POST', `/browser/${t}/submit`, { form, values, button, v: 2, confirmed: true }),
  browserClose: (t) => call('DELETE', `/browser/${t}`),
  // Personal API tokens (agent/src/tokens.rs, docs/BACKLOG.md 19): mine; a new one is shown once.
  tokens: () => call('GET', '/tokens'),
  tokenCreate: (name, days) => call('POST', '/tokens', { name, days }),
  tokenRevoke: (id) => call('DELETE', `/tokens/${encodeURIComponent(id)}`),
  // Scheduled tasks (agent/src/schedule.rs): tasks/*.md, the team's and mine.
  schedules: () => call('GET', '/schedules'),
  scheduleRun: (scope, path) => call('POST', '/schedules/run', { scope, path }),
  scheduleEnabled: (scope, path, enabled) => call('POST', '/schedules/enabled', { scope, path, enabled }),
  // when: {schedule} (a cron) or {at} ("2026-12-18 09:00", once), and {tz} (a named zone).
  scheduleSet: (scope, path, when) => call('POST', '/schedules/schedule', { scope, path, ...when }),
  schedulePreview: (when) => call('GET', `/schedules/preview?${new URLSearchParams(when)}`),
  // The member's server machine (vm-runner): state, disk, background commands; reset.
  // of: another member's own task shared with me (docs/BACKLOG.md 09).
  scheduleTask: (scope, path, of) => call('GET', `/schedules/task?${new URLSearchParams({ scope, path, ...(of ? { of } : {}) })}`),
  scheduleBody: (scope, path, body, expect) => call('POST', '/schedules/body', { scope, path, body, expect }),
  // A whole scheduled task shared (its page and its runs): role "read" or "write".
  taskShare: (scope, path, login, role, acknowledged) => call('PUT', '/schedules/shares', { scope, path, login, role, acknowledged }),
  taskUnshare: (scope, path, login, of, owner) => call('DELETE', '/schedules/shares', { scope, path, login, of, owner }),
  // Web Push (agent/src/push.rs): the key, this device's subscription, a test.
  push: (endpoint) => call('GET', `/push${endpoint ? `?${new URLSearchParams({ endpoint })}` : ''}`),
  pushSubscribe: (s) => call('POST', '/push/subscribe', s),
  pushUnsubscribe: (endpoint) => call('POST', '/push/unsubscribe', { endpoint }),
  pushTest: () => call('POST', '/push/test', {}),
  // Telegram (agent/src/telegram.rs): the team's bot, my link, a one-time code.
  telegram: () => call('GET', '/telegram'),
  telegramCode: () => call('POST', '/telegram/code', {}),
  telegramSet: (s) => call('PUT', '/telegram', s),
  telegramUnlink: () => call('DELETE', '/telegram'),
  // Devices (agent/src/mqtt.rs, docs/BACKLOG.md 23): the broker, its topics, the last messages (admins).
  mqtt: () => call('GET', '/mqtt'),
  serverVm: () => call('GET', '/vm/server'),
  serverVmReset: () => call('POST', '/vm/server/reset', {}),
  // Its background commands (agent/src/vm/jobs.rs).
  serverJobs: () => call('GET', '/vm/jobs'),
  serverJob: (id) => call('GET', `/vm/jobs/${id}`),
  serverJobStop: (id) => call('POST', `/vm/jobs/${id}/stop`, {}),
  // The machine of a conversation, browser or server (docs/BACKGROUND.md §6b).
  vmHost: (thread) => call('GET', `/vm/host${thread ? `?thread=${encodeURIComponent(thread)}` : ''}`),
  setVmHost: (body) => call('PUT', '/vm/host', body),
  // The « Fichiers » tab on the server machine.
  serverVmOp: (op, args) => call('POST', '/vm/server/op', { op, args }),
  // The page « Mémoire » (agent/src/memory_api.rs): scope "me" or "team".
  memoryFiles: (s) => call('GET', `/memory/${s}/files`),
  // rev: a commit of its history instead of main (a card's old version).
  memoryFile: (s, p, rev) => call('GET', `/memory/${s}/file?path=${encodeURIComponent(p)}${rev ? `&rev=${encodeURIComponent(rev)}` : ''}`),
  memoryLog: (s, p) => call('GET', `/memory/${s}/log${p ? `?path=${encodeURIComponent(p)}` : ''}`).then((r) => r.entries),
  memoryRevert: (s, commit) => call('POST', `/memory/${s}/revert`, { commit }),
  // Memory as cards (docs/MEMORY.md §12; 404 without AGENT_MEMORY_CARDS).
  memoryCards: (s) => call('GET', `/memory/${s}/cards`),
  memoryUnmigrate: (s) => call('POST', `/memory/${s}/migrate/undo`, {}),
  // The preview (dry_run), then the one commit at the previewed commit (expect).
  memoryMigrate: (s, body) => call('POST', `/memory/${s}/migrate`, body),
  // Import from another assistant (docs/BACKLOG.md 16): the preview (dry_run, files) or the cards picked.
  memoryImport: (s, body) => call('POST', `/memory/${s}/import`, body),
  // « Revenir à cette version » of a card (its id may hold a /): {status, message}.
  memoryRestore: (s, id, commit, expect) => call('POST', `/memory/${s}/cards/${id.split('/').map(encodeURIComponent).join('/')}/restore`, { commit, expect }),
  // The cards' editor (§12.6, lot 5): {status: saved|proposed|unchanged, message, id}.
  memoryCardAdd: (s, card) => call('POST', `/memory/${s}/cards`, card),
  memoryCardEdit: (s, id, card) => call('POST', `/memory/${s}/cards/${id.split('/').map(encodeURIComponent).join('/')}`, card),
  memoryCardDelete: (s, id, expect) => call('POST', `/memory/${s}/cards/${id.split('/').map(encodeURIComponent).join('/')}/delete`, { expect }),
  proposals: () => call('GET', '/memory/proposals'),
  // A card's proposal: accept, reject or replace (a conflict; main: the commit main was shown at).
  decideCard: (login, card, action, expect, main) => call('POST', `/memory/proposals/${encodeURIComponent(login)}/cards/${card.split('/').map(encodeURIComponent).join('/')}/${action}`, { expect, main }),
  // card: a card's proposal (wagu/fiche-<login>/<id>, docs/MEMORY.md §12.4); its id may hold a /.
  decide: (login, accept, expect, card) => call('POST', `/memory/proposals/${encodeURIComponent(login)}/${card ? `cards/${card.split('/').map(encodeURIComponent).join('/')}/` : ''}${accept ? 'accept' : 'reject'}`, { expect }),
  // A skill the assistant suggested (agent/src/suggest.rs): action me, team or ignore.
  skillSuggestion: (id) => call('GET', `/skill-suggestions/${id}`),
  // Procedures in several steps (agent/src/procedure.rs, docs/BACKLOG.md 06):
  // its steps and message; the message changed while it waits for the yes.
  procedure: (id) => call('GET', `/procedures/${id}`),
  procedureMessage: (id, subject, body) => call('POST', `/procedures/${id}/message`, { subject, body }),
  decideSuggestion: (id, action, content) => call('POST', `/skill-suggestions/${id}`, { action, content }),
  // The catalogue of skills and the import of a SKILL.md (agent/src/skill_catalog.rs, docs/BACKLOG.md 15).
  skills: () => call('GET', '/skills'),
  skillInstall: (id, version, scope, expect) => call('POST', `/skills/${encodeURIComponent(id)}/install`, { version, scope, expect }),
  skillReview: (text) => call('POST', '/skills/import/review', { text }),
  skillImport: (text, scope, expect) => call('POST', '/skills/import', { text, scope, expect }),
  image: (thread, message, n) => `${base}/api/v1/threads/${thread}/messages/${encodeURIComponent(message)}/images/${n}`,
  files: (id) => call('GET', `/threads/${id}/files`).then((r) => r.files),
  file: (thread, file) => `${base}/api/v1/threads/${thread}/files/${encodeURIComponent(file)}`,
  /** A file for the thread, before the message that names it: {id, name, mime, size}. */
  upload: async (id, file) => {
    const res = await reach(`${base}/api/v1/threads/${id}/files?name=${encodeURIComponent(file.name)}`, {
      method: 'POST',
      headers: { 'Content-Type': file.type || 'application/octet-stream' },
      body: file,
      cache: 'no-store',
    })
    let json = null
    try { json = await res.json() } catch {}
    if (!res.ok) throw new ApiError(res.status, res.status === 413 ? `${file.name} : trop grand` : json?.error || `erreur ${res.status}`)
    return json.file
  },
}

export const FILES_MAX = 8

/** A size as people read it: 820 o, 12 Ko, 3,4 Mo. */
export function size(n) {
  if (typeof n !== 'number') return ''
  if (n < 1024) return `${n} o`
  if (n < 1 << 20) return `${Math.ceil(n / 1024)} Ko`
  return `${(n / (1 << 20)).toFixed(1).replace('.', ',')} Mo`
}

/** The thread's events (run, delta, message, gate, partial). On a lost
 *  connection: `onLost`, and the caller re-reads the thread then reopens. */
export function listen(id, on, onLost) {
  const es = new EventSource(`${base}/api/v1/threads/${id}/events`)
  for (const name of ['run', 'delta', 'message', 'gate', 'partial']) {
    es.addEventListener(name, (e) => {
      try { on(name, JSON.parse(e.data)) } catch (err) { console.warn(name, err) }
    })
  }
  es.onerror = () => {
    es.close()
    onLost?.()
  }
  return () => es.close()
}

/** The member's events across their threads (tasks, task, gate, resync, notification, notifications_read, threads: my list of conversations changed, a share).
 *  On a lost connection: `onLost` (the caller reopens; `tasks` comes again). */
export function listenTasks(on, onLost) {
  const es = new EventSource(`${base}/api/v1/events`)
  for (const name of ['tasks', 'task', 'gate', 'resync', 'notification', 'notifications_read', 'threads']) {
    es.addEventListener(name, (e) => {
      try { on(name, JSON.parse(e.data)) } catch (err) { console.warn(name, err) }
    })
  }
  es.onerror = () => {
    es.close()
    onLost?.()
  }
  return () => es.close()
}

/** A file as {mime, data} (base64), for a message. */
export function readImage(file) {
  return new Promise((ok, ko) => {
    const r = new FileReader()
    r.onload = () => {
      const s = String(r.result)
      ok({ mime: file.type, data: s.slice(s.indexOf(',') + 1), url: s, name: file.name })
    }
    r.onerror = () => ko(r.error)
    r.readAsDataURL(file)
  })
}

export const IMAGE_TYPES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif']
export const IMAGES_MAX = 4
export const IMAGE_MAX = 5 << 20

/** The team's credit (the gateway's /__wgd/credit); null when none. */
export async function credit() {
  try {
    const r = await fetch('/__wgd/credit', { cache: 'no-store' })
    if (!r.ok) return null
    return await r.json()
  } catch { return null }
}

/** Whether the central sign-in is on (a sign-out link then). */
export async function sso() {
  try {
    const r = await fetch('/__wgd/auth/mode', { cache: 'no-store' })
    return r.ok && (await r.text()).trim() === 'sso'
  } catch { return false }
}

/** Before signing out: this device no longer gets the member's
 *  notifications (Web Push, push.rs); the browser's subscription goes too.
 *  Never holds the sign-out up (2 s at most). */
export async function forgetPushDevice() {
  if (typeof navigator === 'undefined' || !('serviceWorker' in navigator)) return
  const drop = (async () => {
    const reg = await navigator.serviceWorker.getRegistration(`${base}/`)
    const s = await reg?.pushManager?.getSubscription()
    if (!s) return
    await api.pushUnsubscribe(s.endpoint).catch(() => {})
    await s.unsubscribe().catch(() => {})
  })().catch(() => {})
  await Promise.race([drop, new Promise((ok) => setTimeout(ok, 2000))])
}

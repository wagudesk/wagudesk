// The member's tasks (docs/BACKGROUND.md §3): the list from /api/v1/events
// (`tasks` first, then `task` and `gate` as they come), and their
// notifications (docs/BACKLOG.md 01, agent/src/notify.rs): a task ended,
// failed or waits for a confirmation. The notifications are the server's
// (kept, read once); the same stream brings the new ones.
import { api, listenTasks } from './api.js'
// A cycle (state.svelte.js starts this module), used only once both are loaded.
import { refreshThreads } from './state.svelte.js'

export const ACTIVE = ['queued', 'running', 'waiting']

export const tasks = $state({
  list: [],
  loaded: false,
  /** The thread on screen (its notifications are read at once). */
  viewing: null,
})

export const notes = $state({ list: [], unread: 0, loaded: false, /** The page « Notifications » is on screen. */ onPage: false, /** The last one, shown a moment (layout). */ toast: null })
let toastTimer

let stop = null

export function startTasks() {
  stop?.()
  stop = listenTasks(on, () => setTimeout(startTasks, 3000))
  loadNotes()
}

export async function loadNotes() {
  try {
    const r = await api.notifications()
    notes.list = r.notifications
    notes.unread = r.unread
    notes.loaded = true
  } catch {}
}

function on(name, d) {
  if (name === 'tasks') {
    tasks.list = d.tasks ?? []
    tasks.loaded = true
  } else if (name === 'task') {
    const i = tasks.list.findIndex((t) => t.id === d.id)
    const prev = i >= 0 ? tasks.list[i] : null
    const t = { ...(prev ?? {}), ...d, summary: 'summary' in d ? d.summary : prev?.summary ?? null, updated_at: new Date().toISOString() }
    if (d.status !== 'waiting') t.gates = []
    if (i >= 0) tasks.list.splice(i, 1)
    tasks.list.unshift(t)
  } else if (name === 'gate') {
    const t = tasks.list.find((x) => x.id === d.thread)
    if (t) { t.gates = d.gates; t.status = 'waiting' }
  } else if (name === 'notification') {
    if (notes.list.some((n) => n.id === d.id)) return
    // Its thread on screen: seen already.
    if (tasks.viewing === d.thread) {
      api.notificationsRead({ ids: [d.id] }).catch(() => {})
    } else if (!notes.onPage) {
      // A short notice in the page (layout), gone by itself.
      notes.toast = d
      clearTimeout(toastTimer)
      toastTimer = setTimeout(() => { if (notes.toast?.id === d.id) notes.toast = null }, 7000)
    }
    // The list again: with each sub-agent's parent conversation (grouped in the page).
    loadNotes()
  } else if (name === 'notifications_read') {
    loadNotes()
  } else if (name === 'threads') {
    // A conversation shared with me, or no longer (docs/BACKLOG.md 09).
    refreshThreads()
  } else if (name === 'resync') {
    api.tasks().then((l) => (tasks.list = l)).catch(() => {})
    loadNotes()
  }
}

/** The thread is on screen (opening it marks its notifications read, server side). */
export function viewing(id) {
  tasks.viewing = id
}

/** Notifications marked read from the list (`ids`) or all of them. */
export async function readNotes(ids) {
  const all = !ids
  for (const n of notes.list) if (all || ids.includes(n.id)) n.read = true
  notes.unread = all ? 0 : Math.max(0, notes.unread - ids.length)
  try { await api.notificationsRead(all ? { all: true } : { ids }) } catch {}
}

/** A gate answered from the list: gone from it at once. */
export function answered(thread, call) {
  const t = tasks.list.find((x) => x.id === thread)
  if (t) {
    t.gates = (t.gates ?? []).filter((g) => g.id !== call)
    if (!t.gates.length) t.status = 'running'
  }
}

export function count() {
  const waiting = tasks.list.filter((t) => t.status === 'waiting').length
  const running = tasks.list.filter((t) => t.status === 'running' || t.status === 'queued').length
  return { waiting, running, unread: notes.unread }
}

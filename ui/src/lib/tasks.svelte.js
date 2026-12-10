// The member's tasks (docs/BACKGROUND.md §3): the list from /api/v1/events
// (`tasks` first, then `task` and `gate` as they come), and what the badge
// counts: tasks waiting for a confirmation, tasks that ended while I was
// elsewhere (in-app only for now, D1).
import { api, listenTasks } from './api.js'

export const ACTIVE = ['queued', 'running', 'waiting']
const ENDED = ['done', 'failed', 'cancelled', 'interrupted']

export const tasks = $state({
  list: [],
  loaded: false,
  /** Threads whose task ended unseen (id → true). */
  unseen: {},
  /** The thread on screen (its end is seen). */
  viewing: null,
  /** The list is on screen (every end is seen). */
  onList: false,
})

let stop = null

export function startTasks() {
  stop?.()
  stop = listenTasks(on, () => setTimeout(startTasks, 3000))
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
    if (ENDED.includes(d.status) && prev && ACTIVE.includes(prev.status) && tasks.viewing !== d.id && !tasks.onList) tasks.unseen[d.id] = true
  } else if (name === 'gate') {
    const t = tasks.list.find((x) => x.id === d.thread)
    if (t) { t.gates = d.gates; t.status = 'waiting' }
  } else if (name === 'resync') {
    api.tasks().then((l) => (tasks.list = l)).catch(() => {})
  }
}

/** The thread is on screen: its end is seen. */
export function viewing(id) {
  tasks.viewing = id
  if (id) delete tasks.unseen[id]
}

export function seeAll() {
  tasks.unseen = {}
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
  return { waiting, running, unseen: Object.keys(tasks.unseen).length }
}

// What the whole page shares: who I am, my threads, the team's credit.
import { api, credit as getCredit, sso as getSso } from './api.js'
import { initVm } from './vm.svelte.js'
import { loadPrefs } from './prefs.svelte.js'
import { startTasks } from './tasks.svelte.js'

export const app = $state({
  me: null,
  error: null,
  threads: [],
  credit: null,
  sso: false,
  side: false, // the threads' panel, open on a small screen
  /** The thread on screen, as loaded (Chat.svelte): {id, title, kind, origin, readonly}. */
  view: null,
  /** A sub-agent's thread open beside the conversation (ThreadPeek.svelte). */
  peek: null,
})

export async function boot() {
  try {
    app.me = await api.me()
  } catch (e) {
    app.error = e
    return
  }
  loadPrefs(app.me.login)
  if (app.me.code) initVm()
  startTasks()
  refreshThreads()
  refreshCredit()
  getSso().then((v) => (app.sso = v))
  setInterval(refreshCredit, 5 * 60 * 1000)
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') { refreshCredit(); refreshThreads() }
  })
}

export async function refreshThreads() {
  try { app.threads = await api.threads() } catch {}
}

export async function refreshCredit() {
  app.credit = await getCredit()
}

/** A thread just made or renamed: shown at once, before the server says. */
export function touchThread(id, title) {
  const t = app.threads.find((x) => x.id === id)
  if (t) {
    t.updated_at = new Date().toISOString()
    if (!t.title && title) t.title = title
    app.threads = [t, ...app.threads.filter((x) => x.id !== id)]
  } else {
    app.threads = [{ id, title, updated_at: new Date().toISOString(), running: true }, ...app.threads]
  }
}

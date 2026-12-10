// What each person sets for the page, kept in this browser per login
// (localStorage; a private window or blocked storage: the defaults).
//   tools: how the assistant's actions show: 'open' (details always open),
//          'normal' (one line each), 'compact' (one line per run of them).
//   panel: the side panel (remembered on a wide screen only).

export const TOOL_MODES = [['open', 'Ouvert'], ['normal', 'Normal'], ['compact', 'Compact']]

export const prefs = $state({ tools: 'normal', panel: false })

let key = 'wgd:prefs'
const saved = { tools: 'normal', panel: false }
export const narrow = () => typeof matchMedia === 'function' && matchMedia('(max-width: 860px)').matches

export function loadPrefs(login) {
  key = `wgd:${login}:prefs`
  try {
    const v = JSON.parse(localStorage.getItem(key) || '{}')
    if (TOOL_MODES.some(([m]) => m === v.tools)) saved.tools = v.tools
    saved.panel = v.panel === true
  } catch {}
  prefs.tools = saved.tools
  prefs.panel = saved.panel && !narrow()
}

export function setPref(name, value) {
  prefs[name] = value
  // On a phone the panel covers the chat: open for now, not for next time.
  if (name === 'panel' && narrow()) return
  saved[name] = value
  try { localStorage.setItem(key, JSON.stringify(saved)) } catch {}
}

// The console of the member's server machine (docs/BACKGROUND.md §6b), in
// the chat page's Terminal drawer when the conversation uses the server:
// xterm over the agent's /vm/server/console (the agent relays to the
// vm-runner). The shell lives on the server: closing the drawer or
// reloading keeps it, and the last screen comes back on opening.
//
// Page -> agent: {t: "in", data: base64} | {t: "resize", cols, rows} | {t: "open", cols, rows}
// Agent -> page: {event: "pty_out", data: base64, replay?} | {event: "pty_end", text}
//                | {event: "state", state, text}
// To the chat page (postMessage): {type: "wgd-vm-server", state, text}.
import { Terminal } from './xterm/xterm.mjs'

const framed = window.parent !== window
if (framed) document.documentElement.classList.add('framed')
const statusEl = document.getElementById('status')
function status(state, text = '') {
  statusEl.textContent = text || state
  if (framed) window.parent.postMessage({ type: 'wgd-vm-server', state, text }, location.origin)
}

const NORD = {
  background: '#262b35', foreground: '#d8dee9', cursor: '#d8dee9', cursorAccent: '#262b35', selectionBackground: 'rgba(136, 192, 208, 0.3)',
  black: '#3b4252', red: '#bf616a', green: '#a3be8c', yellow: '#ebcb8b', blue: '#81a1c1', magenta: '#b48ead', cyan: '#88c0d0', white: '#e5e9f0',
  brightBlack: '#4c566a', brightRed: '#bf616a', brightGreen: '#a3be8c', brightYellow: '#ebcb8b', brightBlue: '#81a1c1', brightMagenta: '#b48ead', brightCyan: '#8fbcbb', brightWhite: '#eceff4',
}
const host = document.getElementById('term')
const term = new Terminal({ fontSize: 13, cursorBlink: true, scrollback: 5000, theme: NORD })
term.open(host)

const enc = new TextEncoder()
const toB64 = (s) => { let b = ''; for (const c of enc.encode(s)) b += String.fromCharCode(c); return btoa(b) }
const fromB64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0))

let ws = null
let ended = false
let retry = 1000
const send = (o) => { if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(o)) }

function fit() {
  const cell = term._core?._renderService?.dimensions?.css?.cell
  if (!cell?.width || !host.clientWidth) return
  const cols = Math.max(20, Math.floor((host.clientWidth - 8) / cell.width))
  const rows = Math.max(5, Math.floor((host.clientHeight - 8) / cell.height))
  if (cols !== term.cols || rows !== term.rows) { term.resize(cols, rows); send({ t: 'resize', cols, rows }) }
}
new ResizeObserver(fit).observe(host)

term.onData((d) => {
  if (ended) {
    if (d === '\r') { ended = false; term.write('\r\n'); send({ t: 'open', cols: term.cols, rows: term.rows }); status('booting', 'Machine serveur : nouveau shell…') }
    return
  }
  send({ t: 'in', data: toB64(d) })
})

function connect() {
  fit()
  status('booting', 'Machine serveur : connexion…')
  const url = new URL(`server/console?cols=${term.cols}&rows=${term.rows}`, location.href)
  url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
  ws = new WebSocket(url)
  let replayed = false
  ws.onopen = () => { retry = 1000 }
  ws.onmessage = (e) => {
    let m
    try { m = JSON.parse(e.data) } catch { return }
    if (m.event === 'pty_out') {
      if (m.replay) {
        if (replayed) return
        replayed = true
        term.reset()
        term.write(fromB64(m.data))
        term.write('\r\n\x1b[2m── reprise de la session sur le serveur ──\x1b[0m\r\n')
        return
      }
      if (!ended) status('ready', 'Machine serveur prête')
      term.write(fromB64(m.data))
    } else if (m.event === 'pty_end') {
      ended = true
      term.write(`\r\n\x1b[2m[${m.text || 'terminé'} · Entrée pour relancer]\x1b[0m\r\n`)
      status('off', `Machine serveur : ${m.text || 'shell terminé'}`)
    } else if (m.event === 'state') {
      const t = { booting: 'Démarrage de la machine serveur…', ready: 'Machine serveur prête', off: 'Machine serveur éteinte', error: 'Machine serveur : erreur' }
      status(m.state, m.text || t[m.state] || m.state)
    }
  }
  ws.onclose = (e) => {
    ws = null
    if (e.code === 1008 || e.code === 4404) { status('error', 'Pas de machine serveur pour cette équipe'); return }
    status('off', 'Machine serveur : connexion perdue, nouvel essai…')
    setTimeout(connect, retry)
    retry = Math.min(retry * 2, 30_000)
  }
}

// The chat page asks for the focus when the drawer opens on this tab.
addEventListener('message', (e) => {
  if (e.origin !== location.origin) return
  if (e.data?.type === 'wgd-vm-server-focus') term.focus()
})

connect()

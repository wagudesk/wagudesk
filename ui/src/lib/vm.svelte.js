// The user's code workspace (module `code`, docs/PROJECT.md §11a): a Linux
// VM in this tab, which the assistant drives through the agent's vm_* tools
// (agent/src/vm).
// - The bridge: a WebSocket to the agent (<base>/vm/bridge, signed in by the
//   gateway, which adds the login): the tool calls arrive here, and go to
//   the machine.
// - The machine: the agent's frame (<base>/vm/frame.html: unkernel in workers,
//   its own CSP) in an iframe that Terminal.svelte holds, in the layout:
//   it stays across threads. Its files stay in this browser (OPFS) until
//   "Réinitialiser". A reload starts it again if it was running.
// Every tab of a user has its bridge: the calls go to the tab whose machine
// runs, else to the one focused last (agent/src/vm/hub.rs). This tab
// answers the agent's pings at once (a tab the browser put to sleep does
// not, and the agent turns to another or tells the model).

import { base } from './base.js'
import { api } from './api.js'

export const BASE = `${base}/vm/`
export const STATES = { off: 'Éteint', booting: 'Démarrage…', ready: 'Prêt', error: 'Erreur' }

export const vm = $state({
  src: null, // the frame's address while the machine runs, else null
  gen: 0, // a new frame each time it (re)starts
  open: false, // the drawer
  state: 'off',
  text: '',
  // The machine of the conversation on screen (docs/BACKGROUND.md §6b):
  // 'tab' (this browser's, above) or 'server' (the member's on the server,
  // when the team may: app.me.server_chat), with what /api/v1/vm/host said.
  host: 'tab',
  choice: null,
  // The server machine's console frame (server.html), once shown.
  srv: { src: null, gen: 0, state: 'off', text: '' },
})

/** The machine the drawer shows: this browser's or the server's. */
export const cur = () => (vm.host === 'server' ? vm.srv : vm)

let frame = null // the iframe (Terminal.svelte)
let waiter = null // until the current frame is ready
let alive = null // at the frame's first message: it listens from then on
let onAlive = null
let ws = null
let retry = 1000
let seq = 0
const calls = new Map()
let started = false

const UI_KEY = 'wgd-vm-ui'
const saveUi = () => { try { sessionStorage.setItem(UI_KEY, JSON.stringify({ running: !!vm.src, open: vm.open })) } catch {} }
const loadUi = () => { try { return JSON.parse(sessionStorage.getItem(UI_KEY) || '{}') } catch { return {} } }

const send = (o) => { if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(o)) }

function setState(s, text = '') {
  vm.state = s
  vm.text = text
  send({ event: 'state', state: s, text })
}

/** Start the machine (a running one is closed first; the files stay). reset: wipe them first. */
export function start(reset = false) {
  stop()
  vm.gen++
  vm.src = BASE + (reset ? 'frame.html?reset=1' : 'frame.html')
  alive = new Promise((resolve) => { onAlive = resolve })
  const ready = new Promise((resolve, reject) => { waiter = { resolve, reject } })
  ready.catch(() => {})
  saveUi()
  return ready
}

export function stop() {
  if (!vm.src) return
  vm.src = null
  waiter?.reject(new Error('the machine was stopped'))
  waiter = null
  for (const [, c] of calls) c.reject(new Error('the machine was stopped'))
  calls.clear()
  setState('off')
  saveUi()
}

export function show(on) {
  if (on && vm.host === 'server') openServer()
  else if (on && !vm.src) start()
  vm.open = on
  saveUi()
}

/** The server machine's console in the drawer (the shell lives on the server). */
export function openServer() {
  if (vm.srv.src) return
  vm.srv.gen++
  vm.srv.state = 'booting'
  vm.srv.text = 'Machine serveur : connexion…'
  vm.srv.src = BASE + 'server.html'
}

/** The machine of the conversation `thread` (null: a new one), from the agent. */
export async function loadHost(thread) {
  try {
    const c = await api.vmHost(thread)
    vm.choice = { ...c, threadId: thread ?? null }
    vm.host = c.host
    if (vm.open) show(true)
  } catch {
    vm.choice = null
    vm.host = 'tab'
  }
}

/**
 * Choose the machine: of the conversation `thread` (its owner), or, with
 * none on screen or `asDefault`, the member's default for her conversations.
 */
export async function chooseHost(thread, host, asDefault = false) {
  const c = await api.setVmHost(asDefault || !thread ? { host } : { thread, host })
  if (asDefault && thread) return loadHost(thread)
  vm.choice = { ...c, threadId: thread ?? null }
  vm.host = c.host
  if (vm.open) show(true)
}

/** The page's own operations on the machine (Editor.svelte: ls, open, write). */
export function vmCall(op, args) {
  if (vm.host === 'server') return api.serverVmOp(op, args).then((r) => r.result)
  if (!vm.src) return Promise.reject(new Error('La machine est éteinte.'))
  return frameCall(op, args)
}

// The machine's size: per user, in this browser (it depends on this
// device: a phone cannot give what a desktop can; the disk is this
// browser's too). frame.js reads it at boot and checks the same bounds.
const CONFIG_KEY = (login) => `wgd-vm-config:${login}`

/** What this browser can give: CPUs need cross-origin isolation (shared memory). */
export function vmLimits() {
  const cpus = crossOriginIsolated ? Math.max(1, Math.min(4, navigator.hardwareConcurrency || 2)) : 1
  const memoryMiB = navigator.deviceMemory ? Math.min(4096, Math.max(1024, navigator.deviceMemory * 512)) : 2048
  return { cpus, memoryMiB }
}

export function loadVmConfig(login) {
  let c = {}
  try { c = JSON.parse(localStorage.getItem(CONFIG_KEY(login)) || '{}') || {} } catch {}
  const max = vmLimits()
  return {
    cpus: Math.min(max.cpus, Math.max(1, Number(c.cpus) || Math.min(2, max.cpus))),
    memoryMiB: Math.min(max.memoryMiB, Math.max(512, Number(c.memoryMiB) || 1024)),
    diskGiB: [2, 4, 8, 16].includes(Number(c.diskGiB)) ? Number(c.diskGiB) : 0,
  }
}

export function saveVmConfig(login, c) {
  try { localStorage.setItem(CONFIG_KEY(login), JSON.stringify({ cpus: c.cpus, memoryMiB: c.memoryMiB, diskGiB: c.diskGiB })) } catch {}
}

async function frameCall(op, args) {
  const gen = vm.gen
  await alive
  if (!vm.src || vm.gen !== gen || !frame?.contentWindow) throw new Error('the machine was stopped')
  return new Promise((resolve, reject) => {
    const id = ++seq
    calls.set(id, { resolve, reject })
    frame.contentWindow.postMessage({ type: 'wgd-vm-call', id, op, args }, location.origin)
  })
}

async function handle(req) {
  try {
    let result
    if (req.op === 'use') {
      // The running machine if there is one, else it starts again from this
      // browser's disk. The frame answers `setup` once booted.
      if (!vm.src) start()
      result = await frameCall('setup', req.args)
    } else if (req.op === 'stop') {
      const had = !!vm.src
      stop()
      result = had ? "Stopped. Its files stay in the user's browser: the next vm_use starts it again with them." : 'No machine was running.'
    } else {
      if (!vm.src) throw new Error('No workspace machine running: call vm_use first (it starts again with the files kept in the browser).')
      result = await frameCall(req.op, req.args)
    }
    send({ id: req.id, ok: true, result })
  } catch (e) {
    send({ id: req.id, ok: false, error: String(e?.message ?? e) })
  }
}

function connect() {
  if (ws && ws.readyState <= WebSocket.OPEN) return
  ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${BASE}bridge`)
  ws.onopen = () => {
    retry = 1000
    send({ event: 'hello', ping: true })
    send({ event: 'state', state: vm.state, text: vm.text })
  }
  ws.onmessage = (e) => {
    let m
    try { m = JSON.parse(e.data) } catch { return }
    if (m.ping != null) return send({ pong: m.ping })
    if (m.id != null && m.op) void handle(m)
  }
  ws.onclose = () => {
    ws = null
    setTimeout(connect, retry)
    retry = Math.min(retry * 2, 30_000)
  }
}

/** Terminal.svelte's iframe, or null. */
export function setFrame(el) { frame = el }

let srvFrame = null
/** Terminal.svelte's iframe of the server console, or null. */
export function setServerFrame(el) { srvFrame = el }

/** Once, when /me says the team has the module. */
export function initVm() {
  if (started) return
  started = true
  addEventListener('message', (e) => {
    if (e.origin !== location.origin) return
    if (srvFrame && e.source === srvFrame.contentWindow && e.data?.type === 'wgd-vm-server') {
      vm.srv.state = e.data.state
      vm.srv.text = e.data.text || ''
      return
    }
    if (!vm.src || !frame || e.source !== frame.contentWindow) return
    const d = e.data
    if (d?.type === 'wgd-vm') {
      onAlive?.()
      setState(d.state, d.text)
      if (d.state === 'ready') waiter?.resolve()
      if (d.state === 'error') waiter?.reject(new Error(d.text))
    } else if (d?.type === 'wgd-vm-reply') {
      const c = calls.get(d.id)
      if (!c) return
      calls.delete(d.id)
      d.ok ? c.resolve(d.result) : c.reject(new Error(d.error))
    }
  })
  // The tab used last gets the calls when no machine runs.
  addEventListener('focus', () => send({ event: 'active' }))
  connect()
  const ui = loadUi()
  if (ui.running) {
    start()
    vm.open = !!ui.open
  }
}

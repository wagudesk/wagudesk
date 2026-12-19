// The code workspace: an unkernel VM (Alpine, fixed image) in this frame,
// with a terminal. Served by wgd-agent at <page>/vm/ (src/vm), embedded in
// the chat page (ui/src/lib/vm.svelte.js), which relays the assistant's
// calls here.
//
// Kept in this browser only (nothing on the server):
// - the machine's files: a data disk in the origin private file system
//   (OPFS), one per login; unkernel keeps the root's changes on it too
//   (installed packages). frame.html?reset=1 wipes it first (the drawer's
//   "Réinitialiser" button). Another tab already using it: this one runs a
//   temporary machine (in memory) and says so.
// - the base image: in Cache Storage once downloaded, served to the VM's
//   range reads by sw.js (it falls back to the network until then).
// - the terminal's screen: in sessionStorage across a reload of the tab.
// Running programs do not survive a reload: the machine boots again from
// its disk.
//
// The machine's size (CPUs, memory, disk): the user's choice in the drawer
// (Terminal.svelte, localStorage wgd-vm-config:<login>, this browser only:
// it depends on this device), checked again here (vmConfig), used at boot.
import * as unkernel from './unkernel/web.mjs'
import { Terminal } from './xterm/xterm.mjs'
import { createOps, cut, SYSTEM_SETUP } from './ops.js'

const BASE = new URL('.', import.meta.url)
const IMAGE_PATH = new URL('alpine-dev.erofs', BASE).href
const IMAGE_CACHE = 'wgd-vm-image'
const WISP = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${BASE.pathname}wisp/`
const BASH = '/bin/bash'
const { ops: fileOps, run, WORK, AS_USER, AS_ROOT } = createOps()
const SCREEN_MAX = 200_000 // characters of terminal output kept across a reload

/** The user's machine size, within what this browser can give (same bounds as Terminal.svelte). */
function vmConfig(login) {
  let c = {}
  try { c = JSON.parse(localStorage.getItem(`wgd-vm-config:${login}`) || '{}') || {} } catch {}
  const maxCpus = crossOriginIsolated ? Math.max(1, Math.min(4, navigator.hardwareConcurrency || 2)) : 1
  const maxMem = navigator.deviceMemory ? Math.min(4096, Math.max(1024, navigator.deviceMemory * 512)) : 2048
  const cpus = Math.min(maxCpus, Math.max(1, Math.round(Number(c.cpus) || Math.min(2, maxCpus))))
  const memoryMiB = Math.min(maxMem, Math.max(512, Math.round(Number(c.memoryMiB) || 1024)))
  const diskGiB = [2, 4, 8, 16].includes(Number(c.diskGiB)) ? Number(c.diskGiB) : 0 // 0: the template's size
  return { cpus, memoryMiB, diskGiB }
}

if (window.top !== window) document.body.classList.add('framed')
const statusEl = document.getElementById('status')
const status = (state, text) => {
  statusEl.textContent = text
  console.log('[wgd-vm]', state, text)
  parent.postMessage({ type: 'wgd-vm', state, text }, location.origin)
}

/** The signed-in login (the agent's /me): one disk and one screen per user of this browser. */
async function whoami() {
  try {
    const r = await fetch(new URL('../api/v1/me', BASE), { cache: 'no-store' })
    const t = r.ok ? String((await r.json()).login ?? '') : ''
    if (r.ok && /^[A-Za-z0-9._-]{1,64}$/.test(t)) return t
  } catch {}
  return 'user'
}

/** The image's URL, versioned by its ETag (sw.js keys the cache on it), and sw.js in control. */
async function imageUrl() {
  let v = ''
  try {
    const r = await fetch(IMAGE_PATH, { method: 'HEAD', cache: 'no-store' })
    v = (r.headers.get('etag') || r.headers.get('last-modified') || '').replace(/[^A-Za-z0-9.-]/g, '')
  } catch {}
  const url = v ? `${IMAGE_PATH}?v=${v}` : IMAGE_PATH
  if ('serviceWorker' in navigator && v) {
    try {
      await navigator.serviceWorker.register(new URL('sw.js', BASE).href, { scope: BASE.pathname })
      await navigator.serviceWorker.ready
      if (!navigator.serviceWorker.controller) {
        await Promise.race([
          new Promise((r) => navigator.serviceWorker.addEventListener('controllerchange', r, { once: true })),
          new Promise((r) => setTimeout(r, 2000))
        ])
      }
    } catch (e) { console.warn('[wgd-vm] no service worker (image not cached):', e) }
  }
  return url
}

/** Once the machine runs: the whole image into Cache Storage (next boots read it from there), older versions out. */
async function cacheImage(url) {
  if (!('caches' in window) || !url.includes('?v=')) return
  try {
    const cache = await caches.open(IMAGE_CACHE)
    for (const req of await cache.keys()) if (req.url !== url) await cache.delete(req)
    if (await cache.match(url)) return
    const r = await fetch(url, { cache: 'no-store' })
    if (!r.ok || r.status !== 200) return
    await cache.put(url, r)
    console.log('[wgd-vm] image kept in this browser')
  } catch (e) { console.warn('[wgd-vm] image not cached:', e) }
}

const isBusy = (e) => /DiskInUse|in use|another (tab|worker)/i.test(`${e?.name} ${e?.message}`)
const isNoOpfs = (e) => /OpfsUnavailable|OPFS/i.test(`${e?.name} ${e?.message}`)

async function wipe(name) {
  // The previous frame's worker may still be closing the disk: wait a little.
  for (let i = 0; i < 20; i++) {
    try { await unkernel.resetDataDisk({ name, backend: 'opfs' }); return }
    catch (e) {
      if (!isBusy(e)) { console.warn('[wgd-vm] reset:', e); return }
      await new Promise((r) => setTimeout(r, 500))
    }
  }
  throw new Error('the machine is still open in another tab: close it there, then reset again')
}

async function boot(login, reset) {
  status('booting', reset ? 'Réinitialisation de la machine…' : 'Démarrage de la machine…')
  const t0 = performance.now()
  const disk = `wgd-${login}`
  if (reset) await wipe(disk)
  const distro = await imageUrl()
  const size = vmConfig(login)
  const disk0 = size.diskGiB ? { size: size.diskGiB * 1024 ** 3 } : {}
  const options = (data) => ({
    worker: true,
    cpus: size.cpus,
    memoryMiB: size.memoryMiB,
    memoryFallbackMiB: [1024, 768, 512].filter((m) => m < size.memoryMiB),
    distro,
    disks: [data],
    net: { kind: 'net', backend: { kind: 'wisp', servers: WISP } },
    onDiskError: (i, e) => console.error(`disk ${i}:`, e)
  })
  let kernel, kept = true, why = ''
  try {
    kernel = await unkernel.createKernel(options({ kind: 'data', template: 'bundled', backend: 'opfs', name: disk, ...disk0 }))
  } catch (e) {
    if (!isBusy(e) && !isNoOpfs(e)) throw e
    // Another tab has this disk, or no OPFS (private window): a temporary machine.
    kept = false
    why = isBusy(e) ? 'ouverte dans un autre onglet' : 'navigateur sans stockage (fenêtre privée ?)'
    console.warn('[wgd-vm] temporary machine:', e)
    kernel = await unkernel.createKernel(options({ kind: 'data', template: 'bundled', mode: 'snapshot', snapshotLimit: -1 }))
  }
  // unkernel 0.3 no longer throws when the disk is busy (or OPFS refused):
  // it boots on a fresh disk in memory and says why in the disk's state.
  const d0 = kernel.disks?.[0]
  if (kept && d0 && !d0.persistent) {
    kept = false
    why = /in use|another tab/i.test(d0.notice ?? '') ? 'ouverte dans un autre onglet' : 'navigateur sans stockage (fenêtre privée ?)'
    console.warn('[wgd-vm] temporary machine:', d0.notice)
  }
  addEventListener('pagehide', () => void kernel.stop?.())
  // Up once kwtty answers.
  for (;;) {
    try { await kernel.exec('/bin/sh', ['-c', 'true'], { ...AS_ROOT, timeout: 60_000 }); break }
    catch { await new Promise((r) => setTimeout(r, 200)) }
  }
  // Written data reaches the disk within ~2 s (a reload loses at most that);
  // bash appends its history after each command.
  await kernel.exec('/bin/sh', ['-c',
    'sysctl -qw vm.dirty_expire_centisecs=200 vm.dirty_writeback_centisecs=100 2>/dev/null; ' +
    "printf '%s\\n' 'shopt -s histappend; PROMPT_COMMAND=\"history -a${PROMPT_COMMAND:+; $PROMPT_COMMAND}\"' > /etc/profile.d/wgd-history.sh; " +
    SYSTEM_SETUP
  ], AS_ROOT)
  await kernel.exec(BASH, ['-c', `mkdir -p ${WORK}`], AS_USER)
  const df = await run(kernel, 'df -m / | tail -n 1', [], { as: AS_ROOT, cwd: '/' }).catch(() => null)
  const diskMiB = Number(df?.out?.trim().split(/\s+/)[1]) || 0
  return { kernel, seconds: (performance.now() - t0) / 1000, kept, why, distro, size: { ...size, diskMiB } }
}

const ops = {
  async setup(kernel, { packages = [], repo = null } = {}, info) {
    const keep = info.kept
      ? `Files are kept in the user's browser (until they press "Réinitialiser"): ${WORK} may hold earlier work, look before you start.`
      : `TEMPORARY machine (${info.why}): nothing is kept, commit and push before finishing.`
    const { cpus, memoryMiB, diskMiB } = info.size
    const lines = [`Machine ready (booted in ${info.seconds.toFixed(1)} s): Alpine Linux (aarch64), ${cpus} CPU, ${memoryMiB} MiB of memory${diskMiB ? `, ${diskMiB} MiB disk` : ''} (the user sets these in the drawer), user \`user\` (sudo), working directory ${WORK}. ${keep} Running programs do not survive a reload of the page.`]
    if (packages.length) {
      status('booting', `Installation : ${packages.join(' ')}…`)
      const r = await run(kernel, 'apk add --no-progress -q "$@"', packages, { as: AS_ROOT, cwd: '/', merge: true, timeoutMs: 400_000 })
      if (r.code !== 0) { ready(info); throw new Error(`apk add failed (exit ${r.code}):\n${cut(r.out)}`) }
      lines.push(`installed: ${packages.join(' ')}`)
    }
    if (repo) {
      status('booting', `Clonage de ${repo}…`)
      // Into ~/work if it is empty, else into ~/work/<name of the repository>.
      const r = await run(kernel, 'if [ -z "$(ls -A .)" ]; then d=.; else d=$(basename "$1" .git); fi; git clone -q -- "$1" "$d" && cd "$d" && pwd',
        [repo], { merge: true, timeoutMs: 400_000 })
      if (r.code !== 0) { ready(info); throw new Error(`git clone failed (exit ${r.code}):\n${cut(r.out)}`) }
      const dir = r.out.trim().split('\n').pop()
      const head = await run(kernel, 'git log --oneline -1; git ls-files | wc -l', [], { merge: true, cwd: dir })
      lines.push(`cloned ${repo} into ${dir}: ${head.out.trim().replace('\n', ', ')} files`)
    }
    ready(info)
    return lines.join('\n')
  },
  ...fileOps,
}

function ready(info) {
  status('ready', info.kept
    ? `Machine prête (${info.seconds.toFixed(1)} s, ${info.size.cpus} CPU, ${info.size.memoryMiB >= 1024 ? `${info.size.memoryMiB / 1024} Go` : `${info.size.memoryMiB} Mo`}) · fichiers gardés dans ce navigateur`
    : `Machine temporaire (${info.why}) · rien n'est gardé`)
}

/** The terminal; its output is kept (SCREEN_MAX) and shown again after a reload of the tab. */
function terminal(kernel, login, reset) {
  const key = `wgd-vm-screen:${login}`
  const host = document.getElementById('term')
  // Nord (nordtheme.com), as the chat page (ui/src/app.css); the background
  // is the page's code blocks'.
  const NORD = {
    background: '#262b35', foreground: '#d8dee9', cursor: '#d8dee9', cursorAccent: '#262b35', selectionBackground: 'rgba(136, 192, 208, 0.3)',
    black: '#3b4252', red: '#bf616a', green: '#a3be8c', yellow: '#ebcb8b', blue: '#81a1c1', magenta: '#b48ead', cyan: '#88c0d0', white: '#e5e9f0',
    brightBlack: '#4c566a', brightRed: '#bf616a', brightGreen: '#a3be8c', brightYellow: '#ebcb8b', brightBlue: '#81a1c1', brightMagenta: '#b48ead', brightCyan: '#8fbcbb', brightWhite: '#eceff4',
  }
  const term = new Terminal({ fontSize: 13, cursorBlink: true, scrollback: 5000, theme: NORD })
  term.open(host)
  const dec = new TextDecoder()
  let screen = ''
  try { screen = reset ? '' : sessionStorage.getItem(key) ?? '' } catch {}
  if (reset) try { sessionStorage.removeItem(key) } catch {}
  if (screen) term.write(screen + '\r\n\x1b[2m── page rechargée : nouvelle session (les fichiers sont là) ──\x1b[0m\r\n')
  const keep = (s) => { screen = (screen + s).slice(-SCREEN_MAX) }
  const save = () => { try { sessionStorage.setItem(key, screen) } catch {} }
  addEventListener('pagehide', save)
  document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'hidden') save() })
  let pty = null
  const fit = () => {
    const cell = term._core?._renderService?.dimensions?.css?.cell
    if (!cell?.width || !host.clientWidth) return
    const cols = Math.max(20, Math.floor((host.clientWidth - 8) / cell.width))
    const rows = Math.max(5, Math.floor((host.clientHeight - 8) / cell.height))
    if (cols !== term.cols || rows !== term.rows) { term.resize(cols, rows); pty?.resize(cols, rows) }
  }
  new ResizeObserver(fit).observe(host)
  term.onData((d) => void pty?.write(d))
  const start = async () => {
    fit()
    pty = await kernel.spawn(BASH, ['-l'], { ...AS_USER, cols: term.cols, rows: term.rows, cwd: WORK })
    void pty.ended.then(() => { term.write('\r\n\x1b[2m[terminé · Entrée pour relancer]\x1b[0m\r\n'); pty = null; const d = term.onData((k) => { if (k === '\r') { d.dispose(); void start() } }) })
    const reader = pty.output.getReader()
    for (;;) {
      const { value, done } = await reader.read().catch(() => ({ done: true }))
      if (done) break
      if (value?.length) { term.write(value); keep(dec.decode(value, { stream: true })) }
    }
  }
  void start()
}

const reset = new URLSearchParams(location.search).has('reset')
let machine = null
const booting = whoami().then(async (login) => {
  const m = await boot(login, reset)
  machine = m
  window.wgdVm = { kernel: m.kernel, exec: (command, o = {}) => ops.exec(m.kernel, { command, ...o }) }
  ready(m)
  terminal(m.kernel, login, reset)
  setTimeout(() => void cacheImage(m.distro), 3000)
  return m
}).catch((e) => {
  status('error', `La machine n'a pas démarré : ${e?.message ?? e}`)
  console.error(e)
  throw e
})

// Calls relayed by vm.js (same origin only).
addEventListener('message', async (e) => {
  if (e.origin !== location.origin || e.source !== parent || e.data?.type !== 'wgd-vm-call') return
  const { id, op, args } = e.data
  const reply = (o) => parent.postMessage({ type: 'wgd-vm-reply', id, ...o }, location.origin)
  try {
    const m = machine ?? await booting
    const f = ops[op]
    if (!f) throw new Error(`unknown operation: ${op}`)
    reply({ ok: true, result: await f(m.kernel, args ?? {}, m) })
  } catch (err) {
    reply({ ok: false, error: String(err?.message ?? err) })
  }
})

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
import * as unkernel from './unkernel/web.mjs'
import { Terminal } from './xterm/xterm.mjs'

const BASE = new URL('.', import.meta.url)
const IMAGE_PATH = new URL('alpine-dev.erofs', BASE).href
const IMAGE_CACHE = 'wgd-vm-image'
const WISP = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${BASE.pathname}wisp/`
const BASH = '/bin/bash'
const HOME = '/home/user'
const WORK = `${HOME}/work`
const PATH = '/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin'
const AS_USER = { user: 'user', env: { PATH, HOME, TERM: 'xterm-256color', LANG: 'C.UTF-8' } }
const AS_ROOT = { user: 'root', env: { PATH, HOME: '/root' } }
const MAX_READ = 256 * 1024
const MAX_OUTPUT = 30_000
const SCREEN_MAX = 200_000 // characters of terminal output kept across a reload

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
  const options = (data) => ({
    worker: true,
    cpus: crossOriginIsolated ? 2 : 1,
    memoryMiB: 1024,
    memoryFallbackMiB: [768, 512],
    distro,
    disks: [data],
    net: { kind: 'net', backend: { kind: 'wisp', servers: WISP } },
    onDiskError: (i, e) => console.error(`disk ${i}:`, e)
  })
  let kernel, kept = true, why = ''
  try {
    kernel = await unkernel.createKernel(options({ kind: 'data', template: 'bundled', backend: 'opfs', name: disk }))
  } catch (e) {
    if (!isBusy(e) && !isNoOpfs(e)) throw e
    // Another tab has this disk, or no OPFS (private window): a temporary machine.
    kept = false
    why = isBusy(e) ? 'ouverte dans un autre onglet' : 'navigateur sans stockage (fenêtre privée ?)'
    console.warn('[wgd-vm] temporary machine:', e)
    kernel = await unkernel.createKernel(options({ kind: 'data', template: 'bundled', mode: 'snapshot', snapshotLimit: -1 }))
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
    "printf '%s\\n' 'shopt -s histappend; PROMPT_COMMAND=\"history -a${PROMPT_COMMAND:+; $PROMPT_COMMAND}\"' > /etc/profile.d/wgd-history.sh"
  ], AS_ROOT)
  await kernel.exec(BASH, ['-c', `mkdir -p ${WORK}`], AS_USER)
  return { kernel, seconds: (performance.now() - t0) / 1000, kept, why, distro }
}

/** A bash script with positional arguments (never pasted into the script). */
async function run(kernel, script, args = [], { as = AS_USER, cwd, input, timeoutMs = 120_000, merge = false } = {}) {
  const abort = new AbortController()
  const timer = setTimeout(() => abort.abort(), timeoutMs)
  try {
    const r = await kernel.exec(BASH, ['-c', (merge ? 'exec 2>&1\n' : '') + script, 'bash', ...args],
      { ...as, cwd: cwd ?? WORK, signal: abort.signal, ...(input != null ? { input: new TextEncoder().encode(input) } : {}) })
    return { code: r.exitCode ?? 128 + (r.signal ?? 0), out: r.stdout ?? '', err: r.stderr ?? '' }
  } catch (e) {
    if (abort.signal.aborted) throw new Error(`stopped after ${timeoutMs / 1000} s (timeout)`)
    throw e
  } finally {
    clearTimeout(timer)
  }
}

const cut = (s) => s.length <= MAX_OUTPUT ? s : s.slice(0, MAX_OUTPUT / 2) + `\n[... ${s.length - MAX_OUTPUT} characters cut ...]\n` + s.slice(-MAX_OUTPUT / 2)

const READ = `f=$1
[ -e "$f" ] || { echo "no such file: $f" >&2; exit 2; }
[ -f "$f" ] || { echo "not a regular file: $f" >&2; exit 2; }
s=$(stat -c %s -- "$f")
[ "$s" -le ${MAX_READ} ] || { echo "too big: $s bytes (max ${MAX_READ}): read parts with vm_exec (sed -n, head, rg)" >&2; exit 3; }
cat -- "$f"`
const WRITE = 'mkdir -p -- "$(dirname -- "$1")" && cat > "$1" && wc -c < "$1"'

async function readText(kernel, path) {
  const r = await run(kernel, READ, [path])
  if (r.code !== 0) throw new Error(r.err.trim() || `read failed (${r.code})`)
  return r.out
}

async function writeText(kernel, path, content) {
  const r = await run(kernel, WRITE, [path], { input: content })
  if (r.code !== 0) throw new Error(r.err.trim() || `write failed (${r.code})`)
  return `written: ${path} (${r.out.trim()} bytes)`
}

const ops = {
  async setup(kernel, { packages = [], repo = null } = {}, info) {
    const keep = info.kept
      ? `Files are kept in the user's browser (until they press "Réinitialiser"): ${WORK} may hold earlier work, look before you start.`
      : `TEMPORARY machine (${info.why}): nothing is kept, commit and push before finishing.`
    const lines = [`Machine ready (booted in ${info.seconds.toFixed(1)} s): Alpine Linux (aarch64), user \`user\` (sudo), working directory ${WORK}. ${keep} Running programs do not survive a reload of the page.`]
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
  async exec(kernel, { command, cwd, timeoutMs }) {
    const r = await run(kernel, command, [], { cwd: cwd || WORK, timeoutMs: timeoutMs ?? 120_000, merge: true })
    return `exit ${r.code}\n${cut(r.out)}`
  },
  async read(kernel, { path }) {
    return readText(kernel, path)
  },
  async write(kernel, { path, content }) {
    return writeText(kernel, path, content)
  },
  async replace(kernel, { path, old, new: next }) {
    if (!old) throw new Error('`old` is empty')
    const body = await readText(kernel, path)
    const n = body.split(old).length - 1
    if (n === 0) throw new Error(`passage not found in ${path}: copy it exactly from vm_read`)
    if (n > 1) throw new Error(`passage found ${n} times in ${path}: include more surrounding text so it appears once`)
    const at = body.indexOf(old)
    await writeText(kernel, path, body.slice(0, at) + next + body.slice(at + old.length))
    return `replaced in ${path}`
  }
}

function ready(info) {
  status('ready', info.kept
    ? `Machine prête (${info.seconds.toFixed(1)} s) · fichiers gardés dans ce navigateur`
    : `Machine temporaire (${info.why}) · rien n'est gardé`)
}

/** The terminal; its output is kept (SCREEN_MAX) and shown again after a reload of the tab. */
function terminal(kernel, login, reset) {
  const key = `wgd-vm-screen:${login}`
  const host = document.getElementById('term')
  const term = new Terminal({ fontSize: 13, cursorBlink: true, scrollback: 5000, theme: { background: '#12142a', foreground: '#f3f1ec', cursor: '#a08bff', selectionBackground: 'rgba(160, 139, 255, 0.3)' } })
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

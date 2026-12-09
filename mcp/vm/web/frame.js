// The code workspace: an unkernel VM (Alpine, fixed image) in this frame,
// with a terminal. Served at /__wgd/vm/ by the gateway, embedded in the
// WebUI by vm.js, which relays the assistant's calls (mcp-vm) here.
// Throwaway: the root's changes live in memory only; a new frame is a new machine.
import * as unkernel from './unkernel/web.mjs'
import { Terminal } from './xterm/xterm.mjs'

const BASE = new URL('.', import.meta.url)
const IMAGE = new URL('alpine-dev.erofs', BASE).href
const WISP = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${BASE.pathname}wisp/`
const BASH = '/bin/bash'
const HOME = '/home/user'
const WORK = `${HOME}/work`
const PATH = '/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin'
const AS_USER = { user: 'user', env: { PATH, HOME, TERM: 'xterm-256color', LANG: 'C.UTF-8' } }
const AS_ROOT = { user: 'root', env: { PATH, HOME: '/root' } }
const MAX_READ = 256 * 1024
const MAX_OUTPUT = 30_000

const statusEl = document.getElementById('status')
const status = (state, text) => {
  statusEl.textContent = text
  console.log('[wgd-vm]', state, text)
  parent.postMessage({ type: 'wgd-vm', state, text }, location.origin)
}

async function boot() {
  status('booting', 'Démarrage de la machine…')
  const t0 = performance.now()
  const kernel = await unkernel.createKernel({
    worker: true,
    cpus: crossOriginIsolated ? 2 : 1,
    memoryMiB: 1024,
    memoryFallbackMiB: [768, 512],
    distro: IMAGE,
    disks: [{ kind: 'data', template: 'bundled', mode: 'snapshot', snapshotLimit: -1 }],
    net: { kind: 'net', backend: { kind: 'wisp', servers: WISP } },
    onDiskError: (i, e) => console.error(`disk ${i}:`, e)
  })
  addEventListener('pagehide', () => void kernel.stop?.())
  // Up once kwtty answers.
  for (;;) {
    try { await kernel.exec('/bin/sh', ['-c', 'true'], { ...AS_ROOT, timeout: 60_000 }); break }
    catch { await new Promise((r) => setTimeout(r, 200)) }
  }
  await kernel.exec(BASH, ['-c', `mkdir -p ${WORK}`], AS_USER)
  return { kernel, seconds: (performance.now() - t0) / 1000 }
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

// Archives for the site editor (mcp-vm <-> mcp-site), base64 over the bridge.
// Generated folders, dependencies and git are left out.
const EXPORT_TAR = `d=$1
[ -d "$d" ] || { echo "no such folder: $d" >&2; exit 2; }
cd -- "$d" || exit 2
find . \\( -name .git -o -name public -o -name resources -o -name node_modules \\) -prune -o \\( -type f -print \\) |
  tar -czf - -T - | base64 -w0`
const IMPORT_TAR = `d=$1
if [ -e "$d" ] && [ -n "$(ls -A -- "$d" 2>/dev/null)" ]; then echo "folder not empty: $d (choose another folder, or remove it first)" >&2; exit 2; fi
mkdir -p -- "$d" && cd -- "$d" || exit 2
base64 -d | tar -xzf - || exit 3
git init -q && git add -A && git -c user.name=Wagu -c user.email=wagu@localhost commit -qm "$2" || exit 4
echo "unpacked in $(pwd) (git: one commit, \\"$2\\")"`

const ops = {
  async export_tar(kernel, { dir }) {
    const r = await run(kernel, EXPORT_TAR, [dir], { timeoutMs: 240_000 })
    if (r.code !== 0) throw new Error(r.err.trim() || `export failed (${r.code})`)
    return { b64: r.out.trim() }
  },
  async import_tar(kernel, { b64, dir, label }) {
    const r = await run(kernel, IMPORT_TAR, [dir, label || 'Import'], { input: b64, timeoutMs: 240_000 })
    if (r.code !== 0) throw new Error(r.err.trim() || `import failed (${r.code})`)
    return r.out.trim()
  },
  async setup(kernel, { packages = [], repo = null } = {}, info) {
    const lines = [`Fresh machine ready in ${info.seconds.toFixed(1)} s: Alpine Linux (aarch64), user \`user\` (sudo), working directory ${WORK}. Nothing is kept: commit and push before finishing.`]
    if (packages.length) {
      status('booting', `Installation : ${packages.join(' ')}…`)
      const r = await run(kernel, 'apk add --no-progress -q "$@"', packages, { as: AS_ROOT, cwd: '/', merge: true, timeoutMs: 400_000 })
      if (r.code !== 0) throw new Error(`apk add failed (exit ${r.code}):\n${cut(r.out)}`)
      lines.push(`installed: ${packages.join(' ')}`)
    }
    if (repo) {
      status('booting', `Clonage de ${repo}…`)
      const r = await run(kernel, 'git clone -q -- "$1" .', [repo], { merge: true, timeoutMs: 400_000 })
      if (r.code !== 0) throw new Error(`git clone failed (exit ${r.code}):\n${cut(r.out)}`)
      const head = await run(kernel, 'git log --oneline -1; git ls-files | wc -l', [], { merge: true })
      lines.push(`cloned ${repo} into ${WORK}: ${head.out.trim().replace('\n', ', ')} files`)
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
  status('ready', `Machine prête (${info.seconds.toFixed(1)} s) · Alpine · rien n'est gardé à la fermeture`)
}

function terminal(kernel) {
  const host = document.getElementById('term')
  const term = new Terminal({ fontSize: 13, cursorBlink: true, scrollback: 5000, theme: { background: '#0d1117' } })
  term.open(host)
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
      if (value?.length) term.write(value)
    }
  }
  void start()
}

let machine = null
const booting = boot().then((m) => {
  machine = m
  window.wgdVm = { kernel: m.kernel, exec: (command, o = {}) => ops.exec(m.kernel, { command, ...o }) }
  ready(m)
  terminal(m.kernel)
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

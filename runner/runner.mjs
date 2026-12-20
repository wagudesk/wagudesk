// vm-runner (docs/BACKGROUND.md §6, lot 4): the code workspace's machine on
// the server, for the tasks nobody watches (scheduled, background). The
// same VM as in the members' browsers (unkernel, the image the agent serves
// at /vm/alpine-dev.erofs) and the same operations (ops.js, shared with the
// browser's frame), driven by the agent over one WebSocket.
//
// Protocol (JSON text frames, multiplexed by login):
//   agent -> runner  {"id": n, "login": "...", "op": "use|exec|read|...", "args": {...}}
//   runner -> agent  {"id": n, "ok": true, "result": ...} | {"id": n, "ok": false, "error": "..."}
//   runner -> agent  {"event": "state", "login": "...", "state": "booting|ready|error|off", "text": "..."}
//   runner -> agent  {"event": "job", "login": "...", "id": "j…", "state": "done|failed|timeout|stopped|lost",
//                     "exit": n, "seconds": n, "output": "its last 64 KiB", "text": "why (lost)"}
//
// One machine per member, booted at their first call, on a disk file of
// their own (DATA/disks/<login>.img: made from unkernel's bundled template,
// sparse; kept until the member's machine is reset). Stopped after IDLE_S
// without a call (not while a background command runs; MAX_S at most),
// at most MAX_VMS at once. Written data reaches the disk within ~2 s, and
// on every stop (sync). Its network: the agent's WISP (the same egress
// policy as the browsers'), nothing else.
//
// Background commands (vm_exec_background, docs/BACKLOG.md 17): their
// timeout shortened to what the machine has left before MAX_S; their end
// told to the agent (the `job` event, within ~10 s), or their loss when the
// machine stops first; their folders (~/.wgd/jobs/<id>, the default log in
// it) deleted after JOBS_DAYS.
//
// env: RUNNER_AGENT (http://agent:3000), RUNNER_KEY (the agent's
// RUNNER_KEY), RUNNER_DATA (/data), RUNNER_IDLE_S (600), RUNNER_MAX_S
// (3600), RUNNER_MAX_VMS (2), RUNNER_CPUS (1), RUNNER_MEMORY_MIB (1024).
import { createKernel, bundledBoot, createImageFromKwsparse, bundledKernelUrl } from 'unkernel/node'
import { createOps, cut, SYSTEM_SETUP } from './ops.js'
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, createWriteStream, statSync } from 'node:fs'
import { join } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { Readable } from 'node:stream'

const env = (k, d) => process.env[k]?.trim() || d
const num = (k, d) => { const n = Number(env(k, '')); return Number.isFinite(n) && n > 0 ? n : d }
const AGENT = env('RUNNER_AGENT', 'http://agent:3000').replace(/\/+$/, '')
const KEY = env('RUNNER_KEY', '')
const DATA = env('RUNNER_DATA', '/data')
const IDLE_S = num('RUNNER_IDLE_S', 600)
const MAX_S = num('RUNNER_MAX_S', 3600)
const MAX_VMS = num('RUNNER_MAX_VMS', 2)
const CPUS = num('RUNNER_CPUS', 1)
const MEMORY_MIB = num('RUNNER_MEMORY_MIB', 1024)
// The agent shows the same (agent/src/vm/jobs.rs KEEP_DAYS).
const JOBS_DAYS = 14
const JOB_OUTPUT = 64 * 1024
const WS = AGENT.replace(/^http/, 'ws')
const LOGIN = /^[A-Za-z0-9._-]{1,64}$/
const log = (...a) => console.log(new Date().toISOString(), ...a)

if (KEY.length < 32) { console.error('RUNNER_KEY: missing or too short'); process.exit(2) }
for (const d of ['disks', 'image']) mkdirSync(join(DATA, d), { recursive: true })

const { ops: fileOps, run, WORK, AS_USER, AS_ROOT } = createOps()
const BASH = '/bin/bash'

// ---------- the image: the agent's, kept here by its ETag ----------
let image = null
async function fetchImage() {
  const url = `${AGENT}/vm/alpine-dev.erofs`
  const head = await fetch(url, { method: 'HEAD' })
  if (!head.ok) throw new Error(`image: ${url} answered ${head.status}`)
  const tag = (head.headers.get('etag') || head.headers.get('last-modified') || 'x').replace(/[^A-Za-z0-9.-]/g, '')
  const path = join(DATA, 'image', `alpine-dev-${tag}.erofs`)
  if (!existsSync(path)) {
    log('image: downloading', url)
    const r = await fetch(url)
    if (!r.ok || !r.body) throw new Error(`image: ${url} answered ${r.status}`)
    await pipeline(Readable.fromWeb(r.body), createWriteStream(`${path}.part`))
    renameSync(`${path}.part`, path)
    for (const f of readdirSync(join(DATA, 'image'))) if (join(DATA, 'image', f) !== path) rmSync(join(DATA, 'image', f), { force: true })
    log('image: kept', path, statSync(path).size, 'bytes')
  }
  return path
}

let template = null
async function diskTemplate() {
  template ??= bundledBoot(await WebAssembly.compile(readFileSync(bundledKernelUrl))).datadisk
  if (!template) throw new Error('unkernel: no bundled data disk template')
  return template
}

// ---------- the machines ----------
/** login -> { kernel, booting, last, busy, started, info } */
const vms = new Map()

function state(login, s, text = '') {
  send({ event: 'state', login, state: s, text })
}

async function boot(login) {
  const t0 = performance.now()
  state(login, 'booting', 'Démarrage de la machine serveur…')
  image ??= await fetchImage()
  const disk = join(DATA, 'disks', `${login}.img`)
  if (!existsSync(disk)) await createImageFromKwsparse(disk, await diskTemplate())
  const kernel = await createKernel({
    worker: true,
    cpus: CPUS,
    memoryMiB: MEMORY_MIB,
    distro: image,
    disks: [{ kind: 'file', path: disk }],
    net: { kind: 'net', backend: { kind: 'wisp', servers: `${WS}/vm/wisp/`, headers: { 'x-wgd-runner-key': KEY } } },
    onDiskError: (i, e) => log(login, `disk ${i}:`, e),
  })
  for (let i = 0; ; i++) {
    try { await kernel.exec('/bin/sh', ['-c', 'true'], { ...AS_ROOT, timeout: 60_000 }); break }
    catch (e) { if (i > 300) throw e; await new Promise((r) => setTimeout(r, 200)) }
  }
  // Written data reaches the disk within ~2 s; a sync at every stop.
  await kernel.exec('/bin/sh', ['-c', 'sysctl -qw vm.dirty_expire_centisecs=200 vm.dirty_writeback_centisecs=100 2>/dev/null; ' + SYSTEM_SETUP], AS_ROOT)
  await kernel.exec(BASH, ['-c', `mkdir -p ${WORK}`], AS_USER)
  const df = await run(kernel, 'df -m / | tail -n 1', [], { as: AS_ROOT, cwd: '/' }).catch(() => null)
  const diskMiB = Number(df?.out?.trim().split(/\s+/)[1]) || 0
  const info = { seconds: (performance.now() - t0) / 1000, diskMiB }
  log(login, `booted in ${info.seconds.toFixed(1)} s`)
  state(login, 'ready', `Machine serveur prête (${info.seconds.toFixed(1)} s)`)
  return { kernel, info }
}

/**
 * The cap (MAX_VMS) reached: for the model in English (`message`), for the
 * page in French (`fr`), with `code: 'full'` (the agent answers 429).
 */
function full() {
  const min = Math.round(IDLE_S / 60)
  const e = new Error(`the server's machines are all in use (${MAX_VMS} at once, other members'): one is free again when another stops, ${min} min after its last call (later if a background command runs there). Meanwhile the user can switch this conversation to their browser's machine (the Terminal drawer's selector); a task can try again later.`)
  e.code = 'full'
  e.fr = `les machines serveur sont toutes occupées (${MAX_VMS} à la fois, par d'autres membres). Une se libère quand une autre s'arrête, ${min} min après son dernier usage (plus tard si une commande de fond y tourne). En attendant, choisissez « Navigateur » dans le tiroir.`
  return e
}

async function machine(login) {
  let m = vms.get(login)
  if (!m) {
    if (vms.size >= MAX_VMS) throw full()
    m = { kernel: null, booting: null, last: Date.now(), busy: 0, started: Date.now(), info: null, jobs: new Set() }
    vms.set(login, m)
    m.booting = boot(login).then((b) => { m.kernel = b.kernel; m.info = b.info; return m }).catch((e) => {
      vms.delete(login)
      state(login, 'error', String(e?.message ?? e))
      throw e
    })
  }
  return m.kernel ? m : m.booting
}

async function stop(login, why) {
  const m = vms.get(login)
  if (!m) return false
  vms.delete(login)
  try {
    const k = m.kernel ?? (await m.booting.catch(() => null))?.kernel
    // The jobs that ended meanwhile told as such; the others are lost.
    if (k && m.jobs.size) await jobsCheck(login, m, k).catch(() => {})
    for (const id of m.jobs) send({ event: 'job', login, id, state: 'lost', text: why })
    m.jobs.clear()
    if (k) {
      await k.exec('/bin/sh', ['-c', 'sync'], { ...AS_ROOT, timeout: 30_000 }).catch(() => {})
      await k.stop?.()
    }
  } catch (e) { log(login, 'stop:', e?.message ?? e) }
  log(login, 'stopped:', why)
  state(login, 'off')
  return true
}

/** A background command still running (ops.js jobs). */
async function jobsRunning(kernel) {
  const r = await run(kernel, 'for j in "$HOME"/.wgd/jobs/*; do [ -d "$j" ] && [ ! -f "$j/exit" ] && kill -0 "$(cat "$j/wpid" 2>/dev/null)" 2>/dev/null && echo run; done; true', [], { timeoutMs: 20_000 }).catch(() => null)
  return !!r?.out?.includes('run')
}

// The tracked jobs that ended: "<id> <exit> <seconds> <stopped 0|1> <timeout>", or "<id> gone".
const JOBS_DONE = `for id in "$@"; do j=$HOME/.wgd/jobs/$id
  if [ -f "$j/exit" ]; then s=$(cat "$j/start" 2>/dev/null || echo 0); e=$(cat "$j/end" 2>/dev/null || echo "$s")
    printf '%s %s %s %s %s\\n' "$id" "$(cat "$j/exit")" "$((e - s))" "$([ -f "$j/stopped" ] && echo 1 || echo 0)" "$(cat "$j/timeout" 2>/dev/null || echo 0)"
  elif ! kill -0 "$(cat "$j/wpid" 2>/dev/null)" 2>/dev/null; then echo "$id gone"; fi
done; true`

/** The agent told of the jobs of `m` that ended (kept until it can be told). */
async function jobsCheck(login, m, kernel) {
  if (!m.jobs.size || m.checking || ws?.readyState !== 1) return
  m.checking = true
  try {
    const r = await run(kernel, JOBS_DONE, [...m.jobs], { timeoutMs: 20_000 })
    for (const line of r.out.split('\n').filter(Boolean)) {
      const [id, a, b, c, d] = line.trim().split(/\s+/)
      if (!m.jobs.has(id)) continue
      let e
      if (a === 'gone') e = { state: 'lost', text: 'its process is gone' }
      else {
        const [exit, seconds, stopped, timeout] = [Number(a), Number(b), c === '1', Number(d)]
        const state = stopped ? 'stopped' : exit === 124 || (exit >= 128 && seconds >= timeout) ? 'timeout' : exit === 0 ? 'done' : 'failed'
        const out = await run(kernel, `tail -c ${JOB_OUTPUT} -- "$(cat "$HOME/.wgd/jobs/$1/out")" 2>&1`, [id], { timeoutMs: 20_000 }).catch(() => null)
        e = { state, exit, seconds, output: out?.out ?? '' }
      }
      if (ws?.readyState !== 1) break
      send({ event: 'job', login, id, ...e })
      m.jobs.delete(id)
    }
  } finally { m.checking = false }
}

setInterval(() => {
  for (const [login, m] of vms) if (m.kernel && m.jobs.size) void jobsCheck(login, m, m.kernel).catch((e) => log(login, 'jobs:', e?.message ?? e))
}, 10_000).unref()

// ---------- the member's console (docs/BACKGROUND.md §6b) ----------
// One shell per member on her machine, kept while the drawer is closed;
// the last CONSOLE_KEEP bytes of screen replayed to a page that opens it.
// Frames (agent -> runner): {event: pty_open|pty_in|pty_resize, login,
// data (base64), cols, rows}; (runner -> agent): {event: pty_out, login,
// data (base64), replay?}, {event: pty_end, login, text}.
const CONSOLE_KEEP = 64 * 1024
const b64 = (u8) => Buffer.from(u8).toString('base64')

async function consoleOpen(login, { cols = 80, rows = 24 } = {}) {
  const m = await machine(login)
  m.last = Date.now()
  if (m.console?.screen?.length) send({ event: 'pty_out', login, data: b64(m.console.screen), replay: true })
  if (m.console?.pty) { m.console.pty.resize?.(cols, rows); return }
  const pty = await m.kernel.spawn(BASH, ['-l'], { ...AS_USER, cols, rows, cwd: WORK })
  const c = m.console ??= { pty: null, screen: Buffer.alloc(0) }
  c.pty = pty
  void pty.ended.then(() => {
    if (c.pty === pty) c.pty = null
    send({ event: 'pty_end', login, text: 'terminé' })
  }, () => {
    if (c.pty === pty) c.pty = null
    send({ event: 'pty_end', login, text: 'machine arrêtée' })
  })
  void (async () => {
    const reader = pty.output.getReader()
    for (;;) {
      const { value, done } = await reader.read().catch(() => ({ done: true }))
      if (done) break
      if (!value?.length) continue
      c.screen = Buffer.concat([c.screen, Buffer.from(value)])
      if (c.screen.length > CONSOLE_KEEP) c.screen = c.screen.subarray(c.screen.length - CONSOLE_KEEP)
      send({ event: 'pty_out', login, data: b64(value) })
    }
  })()
}

// A shell being opened (the machine may be booting): keys and sizes sent
// meanwhile wait for it instead of being lost.
const opening = new Map()

async function consoleEvent(e) {
  const login = e.login
  if (!LOGIN.test(login ?? '')) return
  try {
    if (e.event === 'pty_open') {
      const p = consoleOpen(login, e)
      opening.set(login, p)
      try { return await p } finally { if (opening.get(login) === p) opening.delete(login) }
    }
    await opening.get(login)?.catch(() => {})
    const m = vms.get(login)
    const pty = m?.console?.pty
    if (!pty) return
    if (e.event === 'pty_in') { m.last = Date.now(); await pty.write(Buffer.from(String(e.data ?? ''), 'base64')) }
    else if (e.event === 'pty_resize') pty.resize?.(Math.max(20, e.cols | 0), Math.max(5, e.rows | 0))
  } catch (err) {
    send({ event: 'pty_end', login, text: err?.fr ?? String(err?.message ?? err) })
  }
}

setInterval(async () => {
  const now = Date.now()
  for (const [login, m] of vms) {
    if (!m.kernel || m.busy) continue
    // Someone typing in the console: not stopped for its age.
    const typing = m.console?.pty && now - m.last < IDLE_S * 1000
    if (now - m.started > MAX_S * 1000 && !typing) { await stop(login, `on for ${MAX_S} s (the most)`); continue }
    if (now - m.last > IDLE_S * 1000 && !(await jobsRunning(m.kernel))) await stop(login, `idle for ${IDLE_S} s`)
  }
}, 30_000).unref()

// ---------- the operations ----------
const ops = {
  async use(kernel, { packages = [], repo = null } = {}, m) {
    const lines = [`Server machine ready (booted in ${m.info.seconds.toFixed(1)} s): Alpine Linux (aarch64), ${CPUS} CPU, ${MEMORY_MIB} MiB of memory${m.info.diskMiB ? `, ${m.info.diskMiB} MiB disk` : ''}, user \`user\` (sudo), working directory ${WORK}. This machine is on the server (not in the user's page): its files are this member's and kept between tasks and conversations (${WORK} may hold earlier work, look before you start); they are NOT the files of the user's browser workspace (exchange through git). The user can watch it in the chat page's Terminal when this conversation uses it. It stops after ${Math.round(IDLE_S / 60)} min without a call: commit and push what matters.`]
    if (packages.length) {
      const r = await run(kernel, 'apk add --no-progress -q "$@"', packages, { as: AS_ROOT, cwd: '/', merge: true, timeoutMs: 400_000 })
      if (r.code !== 0) throw new Error(`apk add failed (exit ${r.code}):\n${cut(r.out)}`)
      lines.push(`installed: ${packages.join(' ')}`)
    }
    if (repo) {
      const r = await run(kernel, 'if [ -z "$(ls -A .)" ]; then d=.; else d=$(basename "$1" .git); fi; git clone -q -- "$1" "$d" && cd "$d" && pwd',
        [repo], { merge: true, timeoutMs: 400_000 })
      if (r.code !== 0) throw new Error(`git clone failed (exit ${r.code}):\n${cut(r.out)}`)
      const dir = r.out.trim().split('\n').pop()
      const head = await run(kernel, 'git log --oneline -1; git ls-files | wc -l', [], { merge: true, cwd: dir })
      lines.push(`cloned ${repo} into ${dir}: ${head.out.trim().replace('\n', ', ')} files`)
    }
    return lines.join('\n')
  },
  ...fileOps,
  /** A background command: its timeout within what the machine has left (MAX_S); then watched (jobsCheck). */
  async bg(kernel, args, m) {
    const left = Math.floor(MAX_S - (Date.now() - m.started) / 1000) - 30
    if (left < 60) throw new Error(`the server machine reaches its maximum age (${MAX_S} s after it started) in ${Math.max(0, left + 30)} s: stop it (vm_stop), then start the job again on a fresh one (its files are kept)`)
    const asked = Math.max(1, Number(args.timeoutS) || 300)
    const timeoutS = Math.min(asked, left)
    // Folders of jobs older than JOBS_DAYS: gone (their default log with them).
    await run(kernel, 'find "$HOME/.wgd/jobs" -mindepth 1 -maxdepth 1 -type d -mtime +"$1" -exec rm -rf {} + 2>/dev/null; true', [String(JOBS_DAYS)], { timeoutMs: 20_000 }).catch(() => {})
    let text = await fileOps.bg(kernel, { ...args, timeoutS })
    m.jobs.add(args.id)
    if (timeoutS < asked) text += `\nNOTE: timeout shortened from ${asked} s to ${timeoutS} s: this server machine stops at its maximum age (${MAX_S} s after it started).`
    return { text, timeout_s: timeoutS }
  },
}

async function handle({ id, login, op, args }) {
  try {
    if (!LOGIN.test(login ?? '')) throw new Error('bad login')
    if (op === 'stop') return reply(id, { ok: true, result: (await stop(login, 'asked')) ? 'Server machine stopped (its files stay on the server).' : 'The server machine was not running.' })
    if (op === 'info') {
      // The member's machine as the page shows it, without starting it.
      const m = vms.get(login)
      let disk = null
      try { const st = statSync(join(DATA, 'disks', `${login}.img`)); disk = { size: st.size, used: st.blocks * 512 } } catch {}
      let jobs = ''
      if (m?.kernel) jobs = await fileOps.job(m.kernel, {}).catch(() => '')
      // full: no machine of hers, and none can start now (MAX_VMS).
      return reply(id, { ok: true, result: { state: !m ? 'off' : m.kernel ? 'ready' : 'booting', full: !m && vms.size >= MAX_VMS, max_vms: MAX_VMS, disk, jobs, idle_s: IDLE_S, max_s: MAX_S, jobs_days: JOBS_DAYS, started: m ? new Date(m.started).toISOString() : null, last: m ? new Date(m.last).toISOString() : null } })
    }
    if (op === 'reset') {
      await stop(login, 'reset')
      rmSync(join(DATA, 'disks', `${login}.img`), { force: true })
      return reply(id, { ok: true, result: 'Server machine reset: its disk is gone.' })
    }
    const f = ops[op]
    if (!f) throw new Error(`unknown operation: ${op}`)
    const m = await machine(login)
    m.busy++
    try { reply(id, { ok: true, result: await f(m.kernel, args ?? {}, m) }) }
    finally { m.busy--; m.last = Date.now() }
  } catch (e) {
    reply(id, { ok: false, error: String(e?.message ?? e), ...(e?.code === 'full' ? { code: 'full', text: e.fr } : {}) })
  }
}

// ---------- the agent ----------
let ws = null
const send = (o) => { if (ws?.readyState === 1) ws.send(JSON.stringify(o)) }
const reply = (id, o) => send({ id, ...o })
let retry = 1000

function connect() {
  ws = new WebSocket(`${WS}/vm/runner`, { headers: { 'x-wgd-runner-key': KEY } })
  ws.onopen = () => {
    retry = 1000
    log('connected to', WS)
    for (const [login, m] of vms) state(login, m.kernel ? 'ready' : 'booting')
  }
  ws.onmessage = (e) => {
    let m
    try { m = JSON.parse(String(e.data)) } catch { return }
    if (m.id != null && m.op) void handle(m)
    else if (typeof m.event === 'string' && m.event.startsWith('pty_')) void consoleEvent(m)
  }
  ws.onclose = () => {
    log(`agent gone, again in ${retry / 1000} s`)
    setTimeout(connect, retry)
    retry = Math.min(retry * 2, 30_000)
  }
  ws.onerror = () => {}
}

async function shutdown() {
  log('stopping')
  await Promise.all([...vms.keys()].map((l) => stop(l, 'runner stopping')))
  // The last events (jobs lost) out to the agent first.
  await new Promise((r) => setTimeout(r, 300))
  process.exit(0)
}
process.on('SIGTERM', shutdown)
process.on('SIGINT', shutdown)

connect()

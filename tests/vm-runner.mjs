// The server's machines (vm-runner, docs/BACKGROUND.md §6, lot 4), end to
// end: a throwaway Postgres, a fake OpenRouter that calls the vm_* tools, the
// agent (AGENT_VM=on, RUNNER_KEY) and the real runner under Bun with a real
// unkernel VM (the browsers' image).
// Run: VM_IMAGE=<alpine-dev.erofs> nix shell nixpkgs#nodejs nixpkgs#postgresql nixpkgs#bun -c node tests/vm-runner.mjs
// env: WGD_AGENT_BIN (default target/debug/wgd-agent), VM_IMAGE (the agent
// image's /srv/vm/alpine-dev.erofs: `docker cp <agent>:/srv/vm/alpine-dev.erofs .`).
// The drawer in a browser too with CHROMIUM, PUPPETEER (puppeteer-core.js),
// AGENT_UI_DIR (ui/build) and XTERM_DIR (an @xterm/xterm package: lib/, css/).
// The runner's packages first: (cd runner && bun install).
import http from 'node:http'
import { spawn, spawnSync } from 'node:child_process'
import { randomBytes, randomUUID } from 'node:crypto'
import { mkdtempSync, mkdirSync, writeFileSync, copyFileSync, cpSync, existsSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(typeof detail === 'string' ? detail : JSON.stringify(detail)).slice(0, 1500)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const IMAGE = process.env.VM_IMAGE
if (!IMAGE || !existsSync(IMAGE)) { console.log('VM_IMAGE: the path of alpine-dev.erofs (docker cp <agent container>:/srv/vm/alpine-dev.erofs .)'); process.exit(2) }
if (!existsSync('runner/node_modules/unkernel')) { console.log('runner/node_modules: (cd runner && bun install) first'); process.exit(2) }
const dir = mkdtempSync(join(tmpdir(), 'wgd-vm-runner-'))

// ---------- Postgres ----------
const pgPort = 25000 + Math.floor(Math.random() * 2000)
const pgData = join(dir, 'pg')
let r = spawnSync('initdb', ['-D', pgData, '-U', 'postgres', '--auth=trust', '-E', 'UTF8'], { encoding: 'utf8' })
if (r.status !== 0) { console.log(r.stderr); process.exit(1) }
r = spawnSync('pg_ctl', ['-D', pgData, '-o', `-p ${pgPort} -k ${dir} -c listen_addresses=127.0.0.1`, '-l', join(dir, 'pg.log'), '-w', 'start'], { encoding: 'utf8' })
if (r.status !== 0) { console.log(r.stdout, r.stderr); process.exit(1) }
const psql = (sql) => spawnSync('psql', ['-h', '127.0.0.1', '-p', String(pgPort), '-U', 'postgres', '-tAc', sql], { encoding: 'utf8' }).stdout.trim()

// ---------- fake OpenRouter: scripts per conversation (RUN-<k> in its first message) ----------
const scripts = {}
const api = http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', () => {
    if (req.url.startsWith('/api/v1/models')) {
      res.writeHead(200, { 'Content-Type': 'application/json' })
      return res.end(JSON.stringify({ data: [{ id: 'test/model', name: 'Test', context_length: 100000, supported_parameters: ['tools'], pricing: { prompt: '0', completion: '0' } }] }))
    }
    const b = JSON.parse(body || '{}')
    const first = JSON.stringify(b.messages?.find((m) => m.role === 'user') ?? {})
    const k = /RUN-([A-Z0-9]+)/.exec(first)?.[1]
    const next = scripts[k]?.shift()
    const gid = `gen-${randomBytes(6).toString('hex')}`
    const chunk = (delta, finish) => `data: ${JSON.stringify({ id: gid, object: 'chat.completion.chunk', created: 1, model: 'test/model', choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`
    res.writeHead(200, { 'Content-Type': 'text/event-stream' })
    if (next?.tool) {
      res.write(chunk({ role: 'assistant', content: '', tool_calls: [{ index: 0, id: `call_${randomBytes(4).toString('hex')}`, type: 'function', function: { name: next.tool, arguments: JSON.stringify(next.args ?? {}) } }] }, null))
      res.write(chunk({}, 'tool_calls'))
    } else {
      res.write(chunk({ role: 'assistant', content: next?.text ?? 'Fini.' }, null))
      res.write(chunk({}, 'stop'))
    }
    res.write('data: [DONE]\n\n')
    res.end()
  })
})
await new Promise((ok) => api.listen(0, '127.0.0.1', ok))

// ---------- the agent and the runner ----------
const KEY = randomBytes(24).toString('hex')
const RUNNER_KEY = randomBytes(24).toString('hex')
const vmDir = join(dir, 'vm')
mkdirSync(vmDir)
copyFileSync(IMAGE, join(vmDir, 'alpine-dev.erofs'))
// The drawer in a real browser (optional): the frame's files and xterm, as in
// the agent's image (cp/src/shards.rs), and the chat page.
const UI = !!(process.env.CHROMIUM && process.env.PUPPETEER && process.env.AGENT_UI_DIR && process.env.XTERM_DIR)
if (UI) {
  cpSync('agent/vm-web', vmDir, { recursive: true })
  mkdirSync(join(vmDir, 'xterm'))
  copyFileSync(join(process.env.XTERM_DIR, 'lib/xterm.mjs'), join(vmDir, 'xterm/xterm.mjs'))
  copyFileSync(join(process.env.XTERM_DIR, 'css/xterm.css'), join(vmDir, 'xterm/xterm.css'))
}
writeFileSync(join(dir, 'members.json'), JSON.stringify([{ login: 'ana', email: 'ana@x.example', name: 'Ana', role: 'admin', bearer: 'wmcp_ana_0123456789' }, { login: 'bob', email: 'bob@x.example', name: 'Bob', role: 'member', bearer: 'wmcp_bob_0123456789' }]))
writeFileSync(join(dir, 'tools.json'), JSON.stringify({ servers: [] }))
writeFileSync(join(dir, 'SYSTEM.md'), 'Tu es Wagu.')
const port = 27000 + Math.floor(Math.random() * 2000)
const BASE = `http://127.0.0.1:${port}`
const agent = spawn(process.env.WGD_AGENT_BIN ?? 'target/debug/wgd-agent', [], {
  env: {
    ...process.env, AGENT_LISTEN: `127.0.0.1:${port}`, DATABASE_URL: `postgres://postgres@127.0.0.1:${pgPort}/postgres`, AGENT_GATEWAY_KEY: KEY,
    AGENT_MEMBERS: join(dir, 'members.json'), AGENT_TOOLS: join(dir, 'tools.json'), AGENT_SYSTEM: join(dir, 'SYSTEM.md'), AGENT_NAME: 'Wagu', AGENT_TEAM: 'atelier',
    LLM_API_KEY: 'or-test-key', LLM_MODEL: 'test/model', LLM_BASE_URL: `http://127.0.0.1:${api.address().port}/api/v1`,
    AGENT_VM: 'on', AGENT_VM_DIR: vmDir, RUNNER_KEY, AGENT_VM_SERVER_CHAT: 'on', AGENT_UI_DIR: UI ? process.env.AGENT_UI_DIR : '', WISP_DENY: '', RUST_LOG: 'warn,wgd_agent=info',
  },
  stdio: ['ignore', 'inherit', 'inherit'],
})
for (let i = 0; i < 100; i++) { try { if ((await fetch(`${BASE}/health`)).ok) break } catch {} await sleep(100) }
const runnerData = join(dir, 'runner')
let runner = null
const startRunner = (extra = {}) => {
  runner = spawn('bun', ['runner/runner.mjs'], {
    env: { ...process.env, RUNNER_AGENT: BASE, RUNNER_KEY, RUNNER_DATA: runnerData, RUNNER_MAX_VMS: '1', ...extra },
    stdio: ['ignore', 'inherit', 'inherit'],
  })
}
const H = (login = 'ana') => ({ 'X-Wgd-Gateway-Key': KEY, 'X-Wgd-User': login, 'Content-Type': 'application/json' })
const call = async (method, path, body) => {
  const res = await fetch(BASE + path, { method, headers: H(), body: body === undefined ? undefined : JSON.stringify(body) })
  let json = null
  try { json = await res.json() } catch {}
  return { status: res.status, json }
}
/** A conversation of `kind` that runs `steps` (tool calls), then ends; the tool results. */
async function task(kind, key, steps, timeout = 120_000) {
  const id = randomUUID()
  await call('PUT', `/api/v1/threads/${id}`)
  psql(`update wgd_agent.threads set kind = '${kind}' where id = '${id}'`)
  scripts[key] = [...steps, { text: `Fini ${key}.` }]
  await call('POST', `/api/v1/threads/${id}/messages`, { id: randomUUID(), text: `Tâche RUN-${key}` })
  const end = Date.now() + timeout
  let t
  for (;;) {
    t = (await call('GET', `/api/v1/threads/${id}`)).json
    if (!t?.running && t?.messages?.some((m) => m.role === 'assistant' && m.parts?.some((p) => p.type === 'text' && p.text === `Fini ${key}.`))) break
    if (Date.now() > end) break
    await sleep(300)
  }
  return { id, results: (t?.messages ?? []).flatMap((m) => m.parts ?? []).filter((p) => p.type === 'tool_result') }
}

try {
  // The runner's door: its key only (a WebSocket upgrade: its status).
  const upgrade = (path, headers) => new Promise((ok) => {
    const req = http.request(BASE + path, { headers: { Connection: 'Upgrade', Upgrade: 'websocket', 'Sec-WebSocket-Version': '13', 'Sec-WebSocket-Key': 'dGhlIHNhbXBsZSBub25jZQ==', ...headers } })
    req.on('response', (res) => { ok(res.statusCode); res.resume() })
    req.on('upgrade', (res, socket) => { ok(101); socket.destroy() })
    req.on('error', (e) => ok(String(e)))
    req.end()
  })
  let x = await upgrade('/vm/runner', { 'x-wgd-runner-key': 'x'.repeat(48) })
  check(x === 401, `/vm/runner with a wrong key: 401 (${x})`)
  x = await upgrade('/vm/runner', {})
  check(x === 401, `/vm/runner without a key: 401 (${x})`)
  x = await upgrade('/vm/runner', { 'x-wgd-runner-key': RUNNER_KEY })
  check(x === 101, `/vm/runner with its key: upgraded (${x})`)
  x = await upgrade('/vm/wisp/', { 'x-wgd-runner-key': 'x'.repeat(48) })
  check(x === 401 || x === 403, `/vm/wisp/ with a wrong runner key and no member: refused (${x})`)
  x = await upgrade('/vm/wisp/', { 'x-wgd-runner-key': RUNNER_KEY })
  check(x === 101, `/vm/wisp/ with the runner's key: upgraded (${x})`)

  // No runner connected: a scheduled task is told, a conversation still needs its page.
  let t = await task('scheduled', 'A', [{ tool: 'code__vm_exec', args: { command: 'true' } }])
  check(t.results[0]?.ok === false && /server machine, and it is not available/.test(t.results[0]?.text || ''), 'scheduled task, no runner: told the server machine is not available', t.results)
  t = await task('chat', 'B', [{ tool: 'code__vm_exec', args: { command: 'true' } }])
  check(t.results[0]?.ok === false && /chat page/.test(t.results[0]?.text || ''), 'a conversation without its page: the page is needed (as before)', t.results)

  x = (await call('GET', '/api/v1/vm/server')).json
  check(x?.available === true && x.connected === false, 'GET /vm/server, no runner connected: available, not connected', x)
  startRunner()
  for (let i = 0; i < 50; i++) { await sleep(200) }
  // A scheduled task: the server machine boots, runs, keeps its files.
  t = await task('scheduled', 'C', [
    { tool: 'code__vm_status', args: {} },
    { tool: 'code__vm_use', args: {} },
    { tool: 'code__vm_exec', args: { command: 'uname -m; echo kept-$(date +%s) > ~/work/f.txt; cat ~/work/f.txt' } },
  ], 300_000)
  check(/this call uses the server machine/.test(t.results[0]?.text || ''), 'vm_status in a scheduled task: the server machine', t.results[0])
  check(t.results[1]?.ok && /Server machine ready/.test(t.results[1]?.text || '') && /NOT the files of the user's browser/.test(t.results[1]?.text || ''), 'vm_use: the server machine boots, says it is not the browser\'s', t.results[1])
  let kept = /kept-\d+/.exec(t.results[2]?.text || '')?.[0]
  check(t.results[2]?.ok && /aarch64/.test(t.results[2]?.text || '') && kept, 'vm_exec on it (aarch64), a file written', t.results[2])
  check(existsSync(join(runnerData, 'disks', 'ana.img')) && statSync(join(runnerData, 'disks', 'ana.img')).size > 1 << 30, 'its disk: a sparse file per member in the runner\'s volume')
  // « Machine serveur » (the page): its state and disk, without starting it.
  x = (await call('GET', '/api/v1/vm/server')).json
  check(x?.available === true && x.connected === true && x.machine?.state === 'ready' && x.machine.disk?.size > 1 << 30 && x.machine.disk.used > 0 && x.machine.disk.used < x.machine.disk.size, 'GET /vm/server: the member\'s server machine, on, its disk (used of size)', x)
  x = (await call('GET', '/api/v1/me')).json
  check(x?.server_vm === true, '/me: server_vm (the page shows « Machine serveur »)', x?.server_vm)
  // Background kind too; the same machine while it runs.
  t = await task('background', 'D', [{ tool: 'code__vm_read', args: { path: 'f.txt' } }])
  check(t.results[0]?.ok && t.results[0].text.includes(kept), 'a background task: the same member\'s server machine and files', t.results)
  // Stopped, then booted again: the files are still there.
  t = await task('scheduled', 'E', [{ tool: 'code__vm_stop', args: {} }, { tool: 'code__vm_exec', args: { command: 'cat ~/work/f.txt' } }], 300_000)
  check(/Server machine stopped/.test(t.results[0]?.text || '') && t.results[1]?.ok && t.results[1].text.includes(kept), 'stopped then started again: its files kept on the disk', t.results)
  // Its network: the agent's WISP and its egress policy (no private address).
  t = await task('scheduled', 'F', [{ tool: 'code__vm_exec', args: { command: `wget -q -T 5 -O- http://10.255.255.1/; echo exit=$?`, timeout_s: 30 } }], 120_000)
  check(t.results[0]?.ok && /exit=[1-9]/.test(t.results[0]?.text || '') && !/\nok\b/.test(t.results[0]?.text || ''), 'the server machine cannot reach a private address (the agent\'s WISP policy)', t.results)
  // apk on the emulated aarch64 (OpenSSL's ARM paths gave « BAD signature »,
  // 2026-12-19): the index refreshed with its signatures checked, as `user`
  // through sudo and in a login shell, and a package installed on demand.
  t = await task('scheduled', 'P', [
    { tool: 'code__vm_exec', args: { command: 'sudo sh -c \'echo sudo-env=$OPENSSL_armcap; whoami\'; sudo apk update 2>&1 | tail -3; echo apk-rc=${PIPESTATUS[0]}', timeout_s: 300 } },
    { tool: 'code__vm_exec', args: { command: 'bash -lc "sudo apk update -q >/dev/null 2>&1; echo login-rc=\\$?"', timeout_s: 300 } },
    { tool: 'code__vm_use', args: { packages: ['jq'] } },
    { tool: 'code__vm_exec', args: { command: 'echo \'{"a":42}\' | jq .a' } },
  ], 600_000)
  check(t.results[0]?.ok && /sudo-env=0\nroot/.test(t.results[0].text) && /apk-rc=0/.test(t.results[0].text) && !/BAD signature/.test(t.results[0].text) && /OK: \d+ distinct packages/.test(t.results[0].text), 'sudo apk update: both repositories, signatures checked, no « BAD signature »', t.results[0])
  check(t.results[1]?.ok && /login-rc=0/.test(t.results[1].text), 'sudo apk update from a login shell (the console\'s) too', t.results[1])
  check(t.results[2]?.ok && /installed: jq/.test(t.results[2].text) && t.results[3]?.ok && /\b42\b/.test(t.results[3].text), 'vm_use with a package: installed on demand, it runs', t.results.slice(2))
  // A conversation still uses the page, even with a runner.
  t = await task('chat', 'G', [{ tool: 'code__vm_exec', args: { command: 'true' } }])
  check(t.results[0]?.ok === false && /chat page/.test(t.results[0]?.text || ''), 'a conversation uses the page by default, even with the option (§6b)', t.results)
  // A file handed back to the user from the server machine (vm_get).
  t = await task('scheduled', 'H', [{ tool: 'code__vm_get', args: { path: 'f.txt' } }])
  check(t.results[0]?.ok && /api\/v1\/threads\/.*\/files\//.test(t.results[0]?.text || ''), 'vm_get from the server machine: a download link in the thread', t.results)

  // ---------- the server machine in conversations (docs/BACKGROUND.md §6b) ----------
  x = (await call('GET', '/api/v1/me')).json
  check(x?.server_chat === true, '/me: server_chat (the drawer shows the choice)', x?.server_chat)
  x = (await call('GET', '/api/v1/vm/host')).json
  check(x?.available === true && x.default === 'tab' && x.host === 'tab' && x.thread === null && x.can_change === true, 'GET /vm/host, no conversation: the browser by default', x)
  // A conversation switched to the server: its vm_* calls go there.
  const conv = randomUUID()
  await call('PUT', `/api/v1/threads/${conv}`)
  x = await call('PUT', '/api/v1/vm/host', { thread: conv, host: 'server' })
  check(x.status === 200 && x.json?.thread === 'server' && x.json.host === 'server', 'PUT /vm/host: this conversation on the server', [x.status, x.json])
  /** One more message in conversation `id` (its script `key`), its tool results. */
  const say = async (id, key, steps, n) => {
    scripts[key] = [...steps, { text: `Fini ${key}${n}.` }]
    await call('POST', `/api/v1/threads/${id}/messages`, { id: randomUUID(), text: n === 1 ? `Conversation RUN-${key}` : `encore ${n}` })
    const end = Date.now() + 300_000
    let th
    for (;;) {
      th = (await call('GET', `/api/v1/threads/${id}`)).json
      if (!th?.running && th?.messages?.some((m) => m.role === 'assistant' && m.parts?.some((p) => p.type === 'text' && p.text === `Fini ${key}${n}.`))) break
      if (Date.now() > end) break
      await sleep(300)
    }
    const all = (th?.messages ?? []).flatMap((m) => m.parts ?? []).filter((p) => p.type === 'tool_result')
    return all.slice(-steps.length)
  }
  let res = await say(conv, 'K', [{ tool: 'code__vm_exec', args: { command: 'cat ~/work/f.txt' } }], 1)
  check(res[0]?.ok && res[0].text.includes(kept) && !/NOTE/.test(res[0].text), 'a conversation on the server: vm_exec runs there (the member\'s server files), no note on its first call', res)
  x = await call('PUT', '/api/v1/vm/host', { thread: conv, host: 'tab' })
  res = await say(conv, 'K', [{ tool: 'code__vm_exec', args: { command: 'true' } }], 2)
  check(res[0]?.ok === false && /switched this conversation to the machine in their BROWSER/.test(res[0].text) && /chat page/.test(res[0].text), 'switched back to the browser: the model is told, then needs the page', res)
  x = await call('PUT', '/api/v1/vm/host', { thread: conv, host: 'server' })
  res = await say(conv, 'K', [{ tool: 'code__vm_exec', args: { command: 'echo back' } }, { tool: 'code__vm_exec', args: { command: 'echo again' } }], 3)
  check(res[0]?.ok && /switched this conversation to the SERVER machine/.test(res[0].text) && /back/.test(res[0].text) && res[1]?.ok && !/NOTE/.test(res[1].text), 'to the server again: told once, on the first call only', res)
  // The member's default: a new conversation follows it; back to the browser.
  x = await call('PUT', '/api/v1/vm/host', { host: 'server' })
  check(x.status === 200 && x.json?.default === 'server' && x.json.host === 'server', 'PUT /vm/host without a conversation: the member\'s default', [x.status, x.json])
  t = await task('chat', 'M', [{ tool: 'code__vm_exec', args: { command: 'cat ~/work/f.txt' } }], 300_000)
  check(t.results[0]?.ok && t.results[0].text.includes(kept), 'a new conversation with the default « server »: on the server', t.results)
  x = (await call('GET', `/api/v1/vm/host?thread=${t.id}`)).json
  check(x?.thread === null && x.host === 'server' && x.default === 'server', 'GET /vm/host of it: no choice of its own, the default', x)
  await call('PUT', '/api/v1/vm/host', { host: 'tab' })
  // Refused: a scheduled task's machine, an unknown conversation, a bad value.
  t = await task('scheduled', 'N', [])
  x = await call('PUT', '/api/v1/vm/host', { thread: t.id, host: 'tab' })
  check(x.status === 404, `PUT /vm/host of a scheduled task: refused (${x.status})`)
  x = (await call('GET', `/api/v1/vm/host?thread=${t.id}`)).json
  check(x?.fixed === true && x.host === 'server' && x.can_change === false, 'GET /vm/host of a scheduled task: the server, fixed', x)
  x = await call('PUT', '/api/v1/vm/host', { thread: randomUUID(), host: 'server' })
  check(x.status === 404, `PUT /vm/host of an unknown conversation: 404 (${x.status})`)
  x = await call('PUT', '/api/v1/vm/host', { thread: conv, host: 'cloud' })
  check(x.status === 400, `PUT /vm/host with a bad value: 400 (${x.status})`)
  // « Fichiers » on the server machine.
  x = await call('POST', '/api/v1/vm/server/op', { op: 'exec', args: { command: 'cat ~/work/f.txt' } })
  check(x.status === 200 && String(x.json?.result).includes(kept), 'POST /vm/server/op exec: the server machine\'s files', [x.status, x.json])
  x = await call('POST', '/api/v1/vm/server/op', { op: 'use', args: {} })
  check(x.status === 400, `POST /vm/server/op of another operation: 400 (${x.status})`)
  // #50: the cap (RUNNER_MAX_VMS, 1 here) reached by ana's machine: bob is
  // told before trying (GET /vm/server), then refused with 429, in French.
  const i50Get = async (login) => (await (await fetch(`${BASE}/api/v1/vm/server`, { headers: H(login) })).json())
  x = await i50Get('bob')
  check(x?.machine?.state === 'off' && x.machine.full === true && x.machine.max_vms === 1 && (await i50Get('ana'))?.machine?.full === false, '#50: GET /vm/server says the cap is reached (bob), not for the one who has a machine (ana)', x)
  x = await fetch(`${BASE}/api/v1/vm/server/op`, { method: 'POST', headers: H('bob'), body: JSON.stringify({ op: 'exec', args: { command: 'true' } }) })
  const i50 = await x.json().catch(() => null)
  check(x.status === 429 && i50?.code === 'full' && /^Les machines serveur sont toutes occupées \(1 à la fois/.test(i50.error) && /10 min/.test(i50.error) && /Navigateur/.test(i50.error) && !/in use/.test(i50.error), `#50: over the cap: 429, in French, when and what instead (${x.status})`, i50)

  // ---------- background commands on the server machine (docs/BACKLOG.md 17) ----------
  const jobsOf = async (login = 'ana') => (await (await fetch(`${BASE}/api/v1/vm/jobs`, { headers: H(login) })).json())
  const jobUntil = async (id, f, ms = 90_000) => { const end = Date.now() + ms; let j; while (Date.now() < end) { j = (await jobsOf()).jobs?.find((x) => x.job === id); if (j && f(j)) return j; await sleep(1000) } return j }
  res = await say(conv, 'K', [{ tool: 'code__vm_exec_background', args: { description: 'build de test', command: 'echo start; sleep 8; echo done-$((40+2))', timeout_s: 120 } }], 4)
  const j1 = /job (j[0-9a-f]{8}) started/.exec(res[0]?.text || '')?.[1]
  check(res[0]?.ok && j1 && /runs on the server machine: it goes on if the user closes the page/.test(res[0].text) && /kept 14 days/.test(res[0].text), 'i19: vm_exec_background in a conversation on the server: started there, the model told it goes on page closed', res)
  x = await jobsOf()
  let j = x.jobs?.find((y) => y.job === j1)
  check(x.keep_days === 14 && j?.state === 'running' && j.thread === conv && j.description === 'build de test' && j.timeout_s === 120 && j.deadline && j.keep_until, 'i19: GET /vm/jobs: the job, running, its conversation, its limit and how long it is kept', x)
  // The conversation's run is over (nobody watching): the job goes on and ends.
  j = await jobUntil(j1, (y) => y.state !== 'running')
  check(j?.state === 'done' && j.exit === 0 && /Terminée \(code 0\)/.test(j.summary), 'i19: the conversation done, the job went on to its end (done, exit 0)', j)
  x = (await call('GET', `/api/v1/vm/jobs/${j?.id}`)).json
  check(/start/.test(x?.output || '') && /done-42/.test(x.output) && /sleep 8/.test(x.command), 'i19: GET /vm/jobs/{id}: its command and output kept', x)
  let lr = await fetch(`${BASE}/api/v1/vm/jobs/${j?.id}/log`, { headers: H() })
  let lt = await lr.text()
  check(lr.status === 200 && /attachment/.test(lr.headers.get('content-disposition') || '') && /done-42/.test(lt), 'i19: its log downloads as a file', [lr.status, lr.headers.get('content-disposition'), lt.slice(0, 200)])
  x = (await call('GET', '/api/v1/notifications')).json
  let n = x?.notifications?.find((y) => y.kind === 'job' && y.thread === conv)
  check(n?.status === 'done' && /Commande de fond : build de test/.test(n.title) && /Terminée/.test(n.summary), 'i19: its end notified (« Notifications », kind job)', x?.notifications?.slice(0, 3))
  x = await fetch(`${BASE}/api/v1/vm/jobs/${j?.id}`, { headers: H('bob') })
  check(x.status === 404 && !(await jobsOf('bob')).jobs?.length, `i19: another member neither sees nor opens it (${x.status})`)
  // Stopped from the page: really stopped.
  res = await say(conv, 'K', [{ tool: 'code__vm_exec_background', args: { description: 'long', command: 'sleep 300', timeout_s: 600 } }], 5)
  const j2 = /job (j[0-9a-f]{8}) started/.exec(res[0]?.text || '')?.[1]
  j = await jobUntil(j2, (y) => y.state === 'running', 10_000)
  x = await fetch(`${BASE}/api/v1/vm/jobs/${j?.id}/stop`, { method: 'POST', headers: { ...H(), Origin: 'https://evil.example' } })
  check(x.status === 403, `i19: stop from another site: refused (${x.status})`)
  x = await call('POST', `/api/v1/vm/jobs/${j?.id}/stop`, {})
  check(x.status === 200, 'i19: POST /vm/jobs/{id}/stop: 200', [x.status, x.json])
  j = await jobUntil(j2, (y) => y.state !== 'running', 40_000)
  x = (await call('POST', '/api/v1/vm/server/op', { op: 'exec', args: { command: 'pgrep -x sleep || echo none' } })).json
  check(j?.state === 'stopped' && /none/.test(String(x?.result)), 'i19: stopped: its state « stopped », its process gone', [j, x])
  // Its timeout stops it for real.
  res = await say(conv, 'K', [{ tool: 'code__vm_exec_background', args: { description: 'trop long', command: 'sleep 200', timeout_s: 3 } }], 6)
  const j3 = /job (j[0-9a-f]{8}) started/.exec(res[0]?.text || '')?.[1]
  j = await jobUntil(j3, (y) => y.state !== 'running', 40_000)
  x = (await call('POST', '/api/v1/vm/server/op', { op: 'exec', args: { command: 'pgrep -x sleep || echo none' } })).json
  check(j?.state === 'timeout' && /Délai dépassé/.test(j.summary) && /none/.test(String(x?.result)), 'i19: its timeout reached: stopped (« Délai dépassé »), its process gone', [j, x])
  x = (await call('GET', '/api/v1/notifications')).json
  check(x?.notifications?.some((y) => y.kind === 'job' && y.status === 'failed' && /trop long/.test(y.title)), 'i19: a job that did not succeed: notified as « Échec »', x?.notifications?.slice(0, 3))
  // The machine stopped under it: lost, said why.
  t = await task('scheduled', 'L', [{ tool: 'code__vm_exec_background', args: { description: 'perdu', command: 'sleep 300', timeout_s: 600 } }, { tool: 'code__vm_stop', args: {} }], 120_000)
  const j4 = /job (j[0-9a-f]{8}) started/.exec(t.results[0]?.text || '')?.[1]
  j = await jobUntil(j4, (y) => y.state !== 'running', 30_000)
  check(j?.state === 'lost' && /vm_stop/.test(j.summary), 'i19: the machine stopped under a job: « Perdue », with the reason', j)
  x = (await call('GET', '/api/v1/vm/server')).json
  check(x?.machine?.max_s === 3600 && x.machine.jobs_days === 14 && x.machine.idle_s === 600, 'i19: GET /vm/server: its idle stop, its maximum age, how long jobs are kept', x?.machine)
  // The console: a shell on the server machine, through the agent.
  const WSURL = `${BASE.replace('http', 'ws')}/vm/server/console?cols=80&rows=24`
  const b64 = (s) => Buffer.from(s).toString('base64')
  const openConsole = (headers = H()) => new Promise((ok) => {
    const ws = new WebSocket(WSURL, { headers })
    const got = { ws, out: '', replay: '', ended: null, states: [] }
    ws.onmessage = (e) => {
      const m = JSON.parse(e.data)
      if (m.event === 'pty_out') m.replay ? (got.replay += Buffer.from(m.data, 'base64').toString()) : (got.out += Buffer.from(m.data, 'base64').toString())
      else if (m.event === 'pty_end') got.ended = m.text
      else if (m.event === 'state') got.states.push(m.state)
    }
    ws.onopen = () => ok(got)
    ws.onerror = () => ok({ ...got, error: true })
  })
  const until = async (f, ms = 60_000) => { const end = Date.now() + ms; while (!f() && Date.now() < end) await sleep(200); return f() }
  let con = await openConsole()
  check(!con.error, 'the console WebSocket opens (member signed in)')
  await until(() => con.out.length > 0)
  con.ws.send(JSON.stringify({ t: 'in', data: b64('echo con-$((6*7))\r') }))
  check(await until(() => /con-42/.test(con.out)), 'typed in the console: the shell answers', con.out.slice(-300))
  con.ws.send(JSON.stringify({ t: 'resize', cols: 100, rows: 30 }))
  con.ws.send(JSON.stringify({ t: 'in', data: b64('stty size\r') }))
  check(await until(() => /30 100/.test(con.out)), 'resized: the shell sees 30 rows, 100 columns', con.out.slice(-200))
  con.ws.close()
  await sleep(500)
  con = await openConsole()
  check(await until(() => /con-42/.test(con.replay)), 'opened again: the last screen replayed (the shell kept on the server)', con.replay.slice(-300))
  con.ws.send(JSON.stringify({ t: 'in', data: b64('exit\r') }))
  check(await until(() => con.ended != null), 'exit: the page is told the shell ended', con.ended)
  con.ws.send(JSON.stringify({ t: 'open', cols: 80, rows: 24 }))
  con.ws.send(JSON.stringify({ t: 'in', data: b64('echo new-$((2*21))\r') }))
  check(await until(() => /new-42/.test(con.out)), '« Entrée pour relancer »: a new shell', con.out.slice(-200))
  con.ws.close()
  x = await upgrade('/vm/server/console', { ...H(), Origin: 'https://evil.example' })
  check(x === 403, `/vm/server/console from another site: refused (${x})`)
  // #50: bob's console over the cap (ana's machine on): the drawer's text in French.
  con = await openConsole(H('bob'))
  check(await until(() => con.ended != null, 10_000) && /^les machines serveur sont toutes occupées/.test(con.ended) && !/in use/.test(con.ended), '#50: the console over the cap: told in French', con.ended)
  con.ws.close()
  x = await upgrade('/vm/server/console', {})
  check(x === 401 || x === 403, `/vm/server/console without a member: refused (${x})`)

  // The drawer in a browser: the choice, the server console, its files.
  if (UI) {
    const { default: puppeteer } = await import(process.env.PUPPETEER)
    const b = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
    try {
      const errs = []
      const p = await b.newPage()
      p.on('pageerror', (e) => errs.push(e.message))
      p.on('dialog', (d) => d.accept())
      await p.setExtraHTTPHeaders({ 'X-Wgd-Gateway-Key': KEY, 'X-Wgd-User': 'ana' })
      await p.setViewport({ width: 1280, height: 900, deviceScaleFactor: 1 })
      const until = async (f, arg, ms = 30_000) => { let v; for (let i = 0; i < ms / 200; i++) { v = await p.evaluate(f, arg).catch(() => null); if (v) return v; await sleep(200) } return v }
      const shot = (n) => process.env.SHOTS ? p.screenshot({ path: join(process.env.SHOTS, n) }).catch(() => {}) : null
      await call('PUT', '/api/v1/vm/host', { thread: conv, host: 'server' })
      await p.goto(`${BASE}/t/${conv}`, { waitUntil: 'domcontentloaded' })
      await until(() => document.querySelector('button.term'))
      await p.evaluate(() => document.querySelector('button.term').click())
      const on = await until(() => document.querySelector('.drawer .host [aria-checked="true"]')?.textContent.trim())
      check(on === 'Serveur', 'browser: the drawer shows the conversation\'s machine, « Serveur »', on)
      const ready = await until(() => /Machine serveur prête/.test(document.querySelector('.drawer .state')?.textContent || '') && document.querySelector('.drawer .state').textContent)
      check(!!ready, 'browser: the server console connects, « Machine serveur prête »', ready)
      const fh = await p.$('iframe[title="Machine serveur"]')
      const fr = await fh.contentFrame()
      await fr.waitForSelector('.xterm-helper-textarea', { timeout: 10_000 })
      await fr.focus('.xterm-helper-textarea')
      await p.keyboard.type('echo ui-$((5*5))\n', { delay: 5 })
      let seen = false
      for (let i = 0; i < 100 && !seen; i++) { seen = /ui-25/.test(await fr.evaluate(() => document.querySelector('.xterm-rows')?.innerText || '')); if (!seen) await sleep(200) }
      check(seen, 'browser: typed in the drawer, the server shell answers')
      await shot('vm-switch-serveur.png')
      // « Fichiers »: the server machine's ~/work.
      await p.evaluate(() => [...document.querySelectorAll('.drawer .tabs button')].find((x) => /Fichiers/.test(x.textContent))?.click())
      const files = await until(() => /f\.txt/.test(document.querySelector('.drawer')?.innerText || '') && document.querySelector('.drawer').innerText)
      check(!!files, 'browser: « Fichiers » lists the server machine\'s ~/work (f.txt)', (await p.evaluate(() => document.querySelector('.drawer')?.innerText || '')).slice(0, 400))
      await shot('vm-switch-fichiers.png')
      await p.evaluate(() => [...document.querySelectorAll('.drawer .tabs button')].find((x) => /Terminal/.test(x.textContent))?.click())
      // « Réglages »: the default for my conversations; no browser sizes.
      await p.evaluate(() => document.querySelector('.drawer .reset').click())
      const st = await until(() => document.querySelector('.drawer .settings')?.innerText)
      check(/Par défaut, mes conversations/.test(st || '') && /taille fixe/.test(st) && !/Processeurs/.test(st), 'browser: « Réglages » on the server: the default, the fixed size', st)
      await shot('vm-switch-reglages.png')
      await p.evaluate(() => [...document.querySelectorAll('.drawer .settings button')].find((x) => x.textContent.trim() === 'Fermer')?.click())
      // Back to the browser: the conversation's choice is saved.
      await p.evaluate(() => [...document.querySelectorAll('.drawer .host button')].find((x) => /Navigateur/.test(x.textContent))?.click())
      const nav = await until(() => document.querySelector('.drawer .host [aria-checked="true"]')?.textContent.trim() === 'Navigateur')
      x = (await call('GET', `/api/v1/vm/host?thread=${conv}`)).json
      check(nav && x?.thread === 'tab', 'browser: « Navigateur » clicked: saved for this conversation', x)
      await p.evaluate(() => [...document.querySelectorAll('.drawer .host button')].find((x) => /Serveur/.test(x.textContent))?.click())
      const back = await until(() => { const f = document.querySelector('iframe[title="Machine serveur"]'); return f && !f.classList.contains('away') && document.querySelector('.drawer .host [aria-checked="true"]')?.textContent.trim() === 'Serveur' })
      check(!!back, 'browser: « Serveur » again: the same console, shown')
      // « Activité › Planifiées › Machine serveur »: the jobs, their limits, how long they are kept.
      await p.goto(`${BASE}/activite?vue=planifiees`, { waitUntil: 'domcontentloaded' })
      await until(() => document.querySelector('.drawer'))
      await p.evaluate(() => document.querySelector('button[aria-label="Fermer le terminal"]')?.click())
      const jt = await until(() => document.querySelectorAll('.server .job').length >= 3 && document.querySelector('.server').innerText)
      check(/gardée 14 jours|gardée jusqu/.test(jt || '') && /14 jours/.test(jt) && /au plus tard 60 min/.test(jt) && /build de test/.test(jt) && /Terminée \(code 0\)/.test(jt) && /Délai dépassé/.test(jt), 'i19: browser: « Machine serveur » lists the jobs, their state, the machine\'s limits and how long they are kept', (jt || '').slice(0, 800))
      await p.evaluate(() => [...document.querySelectorAll('.server .job')].find((x) => /build de test/.test(x.innerText))?.querySelector('.actions button')?.click())
      const out = await until(() => /done-42/.test(document.querySelector('.server .job pre')?.innerText || ''))
      check(!!out, 'i19: browser: « Sortie » shows its output')
      await p.evaluate(() => document.querySelector('.server .jobs')?.scrollIntoView())
      await shot('i19-machine-serveur.png')
      await p.setViewport({ width: 390, height: 844, deviceScaleFactor: 1 })
      await sleep(300)
      check(await p.evaluate(() => document.documentElement.scrollWidth <= 390), 'i19: browser: the page fits a phone')
      await p.evaluate(() => document.querySelector('.server .jobs')?.scrollIntoView())
      await shot('i19-machine-serveur-phone.png')
      await p.setViewport({ width: 1280, height: 900, deviceScaleFactor: 1 })
      check(!errs.filter((e) => !/unkernel|SharedArrayBuffer|wasm|frame/i.test(e)).length, 'browser: no page error', errs)
    } finally { await b.close() }
  }

  // « Réinitialiser » (the page asked first): stopped, its disk deleted; the next task starts afresh.
  x = await call('POST', '/api/v1/vm/server/reset', {})
  check(x.status === 200 && !existsSync(join(runnerData, 'disks', 'ana.img')), 'POST /vm/server/reset: the server machine stopped, its disk deleted', [x.status, x.json])
  x = (await call('GET', '/api/v1/vm/server')).json
  check(x?.machine?.state === 'off' && x.machine.disk === null, 'after the reset: off, no disk until the next task', x?.machine)
  t = await task('scheduled', 'R', [{ tool: 'code__vm_exec', args: { command: 'cat ~/work/f.txt 2>&1; echo kept-$(date +%s) > ~/work/f.txt' } }], 300_000)
  check(t.results[0]?.ok && /No such file/.test(t.results[0].text), 'the next task: a fresh machine (the old file gone)', t.results)
  kept = /kept-\d+/.exec((await task('scheduled', 'S', [{ tool: 'code__vm_exec', args: { command: 'cat ~/work/f.txt' } }])).results[0]?.text || '')?.[0]
  // Idle: stopped by itself (RUNNER_IDLE_S), its files still there.
  runner.kill('SIGTERM'); await sleep(1500)
  startRunner({ RUNNER_IDLE_S: '3' })
  await sleep(1500)
  t = await task('scheduled', 'I', [{ tool: 'code__vm_exec', args: { command: 'cat ~/work/f.txt' } }], 300_000)
  check(t.results[0]?.ok && t.results[0].text.includes(kept), 'a runner restarted: the member\'s files are still there', t.results)
  let st = ''
  for (let i = 0; i < 50 && !/off/.test(st); i++) {
    await sleep(1000)
    t = await task('scheduled', `J${i}`, [{ tool: 'code__vm_status', args: {} }])
    st = t.results[0]?.text || ''
  }
  check(/server machine: off/.test(st), 'stopped after RUNNER_IDLE_S without a call', st)
  // Its maximum age (RUNNER_MAX_S): a job's timeout shortened to what the machine has left.
  runner.kill('SIGTERM'); await sleep(1500)
  startRunner({ RUNNER_MAX_S: '200' })
  await sleep(1500)
  t = await task('scheduled', 'X', [{ tool: 'code__vm_exec_background', args: { description: 'court', command: 'true', timeout_s: 600 } }], 300_000)
  const j5 = /job (j[0-9a-f]{8}) started/.exec(t.results[0]?.text || '')?.[1]
  const j5row = (await jobsOf()).jobs?.find((y) => y.job === j5)
  check(t.results[0]?.ok && /timeout shortened from 600 s/.test(t.results[0].text) && j5row?.timeout_s > 0 && j5row.timeout_s <= 170, 'i19: RUNNER_MAX_S: the job\'s timeout shortened to the machine\'s age, the model told', [t.results[0]?.text, j5row])
} catch (e) {
  check(false, 'exception', e.stack)
} finally {
  runner?.kill('SIGTERM')
  agent.kill()
  api.close()
  await sleep(500)
  spawnSync('pg_ctl', ['-D', pgData, '-m', 'fast', 'stop'])
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

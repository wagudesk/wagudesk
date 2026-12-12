// The server's machines (vm-runner, docs/BACKGROUND.md §6, lot 4), end to
// end: a throwaway Postgres, a fake OpenRouter that calls the vm_* tools, the
// agent (AGENT_VM=on, RUNNER_KEY) and the real runner under Bun with a real
// unkernel VM (the browsers' image).
// Run: VM_IMAGE=<alpine-dev.erofs> nix shell nixpkgs#nodejs nixpkgs#postgresql nixpkgs#bun -c node tests/vm-runner.mjs
// env: WGD_AGENT_BIN (default target/debug/wgd-agent), VM_IMAGE (the agent
// image's /srv/vm/alpine-dev.erofs: `docker cp <agent>:/srv/vm/alpine-dev.erofs .`).
// The runner's packages first: (cd runner && bun install).
import http from 'node:http'
import { spawn, spawnSync } from 'node:child_process'
import { randomBytes, randomUUID } from 'node:crypto'
import { mkdtempSync, mkdirSync, writeFileSync, copyFileSync, existsSync, statSync } from 'node:fs'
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
writeFileSync(join(dir, 'members.json'), JSON.stringify([{ login: 'ana', email: 'ana@x.example', name: 'Ana', role: 'admin', bearer: 'wmcp_ana_0123456789' }]))
writeFileSync(join(dir, 'tools.json'), JSON.stringify({ servers: [] }))
writeFileSync(join(dir, 'SYSTEM.md'), 'Tu es Wagu.')
const port = 27000 + Math.floor(Math.random() * 2000)
const BASE = `http://127.0.0.1:${port}`
const agent = spawn(process.env.WGD_AGENT_BIN ?? 'target/debug/wgd-agent', [], {
  env: {
    ...process.env, AGENT_LISTEN: `127.0.0.1:${port}`, DATABASE_URL: `postgres://postgres@127.0.0.1:${pgPort}/postgres`, AGENT_GATEWAY_KEY: KEY,
    AGENT_MEMBERS: join(dir, 'members.json'), AGENT_TOOLS: join(dir, 'tools.json'), AGENT_SYSTEM: join(dir, 'SYSTEM.md'), AGENT_NAME: 'Wagu', AGENT_TEAM: 'atelier',
    LLM_API_KEY: 'or-test-key', LLM_MODEL: 'test/model', LLM_BASE_URL: `http://127.0.0.1:${api.address().port}/api/v1`,
    AGENT_VM: 'on', AGENT_VM_DIR: vmDir, RUNNER_KEY, WISP_DENY: '', RUST_LOG: 'warn,wgd_agent=info',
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
  check(t.results[0]?.ok === false && /no server machine/.test(t.results[0]?.text || ''), 'scheduled task, no runner: told there is no server machine', t.results)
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
  check(/server machine: not started yet|this task uses the server machine/.test(t.results[0]?.text || ''), 'vm_status in a scheduled task: the server machine', t.results[0])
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
  // A conversation still uses the page, even with a runner.
  t = await task('chat', 'G', [{ tool: 'code__vm_exec', args: { command: 'true' } }])
  check(t.results[0]?.ok === false && /chat page/.test(t.results[0]?.text || ''), 'a conversation never uses the server machine (D3)', t.results)
  // A file handed back to the user from the server machine (vm_get).
  t = await task('scheduled', 'H', [{ tool: 'code__vm_get', args: { path: 'f.txt' } }])
  check(t.results[0]?.ok && /api\/v1\/threads\/.*\/files\//.test(t.results[0]?.text || ''), 'vm_get from the server machine: a download link in the thread', t.results)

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

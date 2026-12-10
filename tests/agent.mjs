// wgd-agent (agent/), lot 1, end to end: a throwaway Postgres, a fake
// OpenRouter that streams (in this script), the agent binary.
// Run: nix shell nixpkgs#nodejs nixpkgs#postgresql -c node tests/agent.mjs
// env: WGD_AGENT_BIN (default agent/target/release/wgd-agent).
import http from 'node:http'
import { spawn, spawnSync } from 'node:child_process'
import { randomBytes, randomUUID } from 'node:crypto'
import { mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(typeof detail === 'string' ? detail : JSON.stringify(detail)).slice(0, 1200)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const dir = mkdtempSync(join(tmpdir(), 'wgd-agent-'))

// ---------- Postgres ----------
const pgPort = 25000 + Math.floor(Math.random() * 2000)
const pgData = join(dir, 'pg')
let r = spawnSync('initdb', ['-D', pgData, '-U', 'postgres', '--auth=trust', '-E', 'UTF8'], { encoding: 'utf8' })
if (r.status !== 0) { console.log(r.stderr); process.exit(1) }
r = spawnSync('pg_ctl', ['-D', pgData, '-o', `-p ${pgPort} -k ${dir} -c listen_addresses=127.0.0.1`, '-l', join(dir, 'pg.log'), '-w', 'start'], { encoding: 'utf8' })
if (r.status !== 0) { console.log(r.stdout, r.stderr); process.exit(1) }
const stopPg = () => spawnSync('pg_ctl', ['-D', pgData, '-m', 'fast', 'stop'])

// ---------- fake OpenRouter ----------
const requests = []
let mode = 'normal' // normal | slow | error
const api = http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', async () => {
    if (req.headers.authorization !== 'Bearer or-test-key') { res.writeHead(401); return res.end('{}') }
    if (req.url.startsWith('/api/v1/models')) {
      res.writeHead(200, { 'Content-Type': 'application/json' })
      return res.end(JSON.stringify({ data: [{ id: 'test/model', name: 'Test', context_length: 100000, supported_parameters: ['tools'], pricing: { prompt: '0', completion: '0' } }] }))
    }
    if (req.method === 'POST' && req.url.startsWith('/api/v1/chat/completions')) {
      const b = JSON.parse(body)
      requests.push(b)
      if (mode === 'error') { res.writeHead(500, { 'Content-Type': 'application/json' }); return res.end(JSON.stringify({ error: { message: 'boom', code: 500 } })) }
      res.writeHead(200, { 'Content-Type': 'text/event-stream' })
      const words = mode === 'slow' ? ['Je ', 'réfléchis ', 'longuement ', 'à ', 'ta ', 'question ', 'très ', 'lentement.'] : ['Bonjour ', 'à ', 'toi !']
      const chunk = (delta, finish) => `data: ${JSON.stringify({ id: 'gen-1', object: 'chat.completion.chunk', created: Math.floor(Date.now() / 1000), model: 'test/model', choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`
      res.write(chunk({ role: 'assistant', content: '' }, null))
      for (const w of words) {
        if (res.destroyed) return
        res.write(chunk({ content: w }, null))
        await sleep(mode === 'slow' ? 400 : 20)
      }
      res.write(chunk({}, 'stop'))
      res.write(`data: ${JSON.stringify({ id: 'gen-1', object: 'chat.completion.chunk', created: 1, model: 'test/model', choices: [], usage: { prompt_tokens: 12, completion_tokens: 5, total_tokens: 17 } })}\n\n`)
      res.write('data: [DONE]\n\n')
      return res.end()
    }
    res.writeHead(404); res.end('{}')
  })
})
await new Promise((ok) => api.listen(0, '127.0.0.1', ok))
const apiUrl = `http://127.0.0.1:${api.address().port}`

// ---------- the agent ----------
const KEY = randomBytes(24).toString('hex')
writeFileSync(join(dir, 'members.json'), JSON.stringify([
  { login: 'ana', email: 'ana@atelier.example', name: 'Ana Lopes', role: 'admin' },
  { login: 'max', email: 'max@atelier.example', name: 'Max', role: 'member' },
]))
writeFileSync(join(dir, 'SYSTEM.md'), 'Tu es Wagu (PERSONA-V1), l\'assistant de L\'Atelier.')
const port = 27000 + Math.floor(Math.random() * 2000)
const BASE = `http://127.0.0.1:${port}`
let agent
const startAgent = async () => {
  agent = spawn(process.env.WGD_AGENT_BIN ?? 'agent/target/release/wgd-agent', [], {
    env: {
      ...process.env, AGENT_LISTEN: `127.0.0.1:${port}`, DATABASE_URL: `postgres://postgres@127.0.0.1:${pgPort}/postgres`, AGENT_GATEWAY_KEY: KEY,
      AGENT_MEMBERS: join(dir, 'members.json'), AGENT_SYSTEM: join(dir, 'SYSTEM.md'), AGENT_NAME: 'Wagu',
      LLM_API_KEY: 'or-test-key', LLM_MODEL: 'test/model', LLM_BASE_URL: `${apiUrl}/api/v1`, LLM_PARAMS: JSON.stringify({ provider: { only: ['inceptron/fp4'] } }),
      RUST_LOG: 'warn,wgd_agent=info',
    },
    stdio: ['ignore', 'inherit', 'inherit'],
  })
  for (let i = 0; i < 100; i++) { try { if ((await fetch(`${BASE}/health`)).ok) return } catch {} await sleep(100) }
  throw new Error('agent did not start')
}
const H = (login, key = KEY) => ({ 'X-Wgd-Gateway-Key': key, 'X-Wgd-User': login, 'Content-Type': 'application/json' })
const call = async (method, path, login = 'ana', body, key) => {
  const res = await fetch(BASE + path, { method, headers: H(login, key), body: body === undefined ? undefined : JSON.stringify(body) })
  const text = await res.text()
  let json = null
  try { json = JSON.parse(text) } catch {}
  return { status: res.status, json, text }
}

// An SSE listener: collects events until stopped.
const listen = (thread, login = 'ana') => {
  const events = []
  const ctl = new AbortController()
  const done = (async () => {
    try {
      const res = await fetch(`${BASE}/api/v1/threads/${thread}/events`, { headers: H(login), signal: ctl.signal })
      events.status = res.status
      const reader = res.body.getReader()
      const dec = new TextDecoder()
      let buf = ''
      for (;;) {
        const { value, done } = await reader.read()
        if (done) break
        buf += dec.decode(value, { stream: true })
        let i
        while ((i = buf.indexOf('\n\n')) >= 0) {
          const raw = buf.slice(0, i); buf = buf.slice(i + 2)
          const ev = { event: 'message', data: '' }
          for (const line of raw.split('\n')) {
            if (line.startsWith('event:')) ev.event = line.slice(6).trim()
            else if (line.startsWith('data:')) ev.data += line.slice(5).trim()
          }
          try { ev.data = JSON.parse(ev.data) } catch {}
          events.push(ev)
        }
      }
    } catch {}
  })()
  const until = async (pred, ms = 8000) => { const end = Date.now() + ms; while (Date.now() < end) { if (events.some(pred)) return true; await sleep(30) } return false }
  return { events, stop: () => { ctl.abort(); return done }, until }
}
const textOf = (m) => (m?.parts || []).filter((p) => p.type === 'text').map((p) => p.text).join('')

try {
  await startAgent()
  // Identity.
  let x = await call('GET', '/api/v1/me', 'ana', undefined, 'x'.repeat(48))
  check(x.status === 401, `wrong gateway key: 401 (${x.status})`)
  x = await fetch(`${BASE}/api/v1/me`)
  check(x.status === 401, `no gateway key: 401 (${x.status})`)
  x = await call('GET', '/api/v1/me', 'eve')
  check(x.status === 403, `not a member: 403 (${x.status})`)
  x = await call('GET', '/api/v1/me')
  check(x.status === 200 && x.json.login === 'ana' && x.json.name === 'Ana Lopes' && x.json.role === 'admin' && x.json.assistant === 'Wagu', 'me', x.json)
  x = await call('GET', '/api/v1/threads')
  check(x.status === 200 && x.json.threads.length === 0, 'no threads yet', x.json)

  // Threads.
  const T = randomUUID()
  x = await call('PUT', `/api/v1/threads/${T}`)
  check(x.status === 200 && x.json.thread.id === T && x.json.thread.title === null, 'thread created with the client\'s id', x.json)
  x = await call('PUT', `/api/v1/threads/${T}`)
  check(x.status === 200 && x.json.thread.id === T, 'same PUT again: same thread')
  x = await call('PUT', `/api/v1/threads/${T}`, 'max')
  check(x.status === 409, `someone else's id: 409 (${x.status})`)
  x = await call('GET', `/api/v1/threads/${T}`, 'max')
  check(x.status === 404, `someone else's thread: 404 (${x.status})`)
  x = await call('PUT', '/api/v1/threads/not-a-uuid')
  check(x.status === 400, `bad id: 400 (${x.status})`)

  // A message and its streamed answer.
  let sse = listen(T)
  await sleep(200)
  const M1 = randomUUID()
  x = await call('POST', `/api/v1/threads/${T}/messages`, 'ana', { id: M1, text: 'Salut Wagu' })
  check(x.status === 202 && x.json.run === true, `message accepted: 202 (${x.status})`, x.json)
  await sse.until((e) => e.event === 'run' && e.data.status !== 'running')
  const names = sse.events.map((e) => e.event)
  const deltas = sse.events.filter((e) => e.event === 'delta')
  const msgs = sse.events.filter((e) => e.event === 'message')
  const end = sse.events.find((e) => e.event === 'run' && e.data.status !== 'running')
  check(names[0] === 'message' || names[0] === 'run', 'stream starts', names)
  check(msgs.some((e) => e.data.role === 'user' && textOf(e.data) === 'Salut Wagu' && e.data.id === M1), 'user message on the stream (client id)', msgs)
  check(deltas.length >= 3 && deltas.map((e) => textOf(e.data)).join('') === 'Bonjour à toi !', `streamed word by word (${deltas.length} deltas)`, deltas)
  check(msgs.some((e) => e.data.role === 'assistant' && textOf(e.data) === 'Bonjour à toi !'), 'assistant message saved and sent whole', msgs)
  check(end?.data.status === 'done', 'run done', end)
  await sse.stop()
  const req1 = requests.at(-1) || {}
  const sys = (req1.messages || []).find((m) => m.role === 'system')
  check(req1.model === 'test/model' && req1.stream === true && /PERSONA-V1/.test(JSON.stringify(sys)) && (req1.messages || []).some((m) => m.role === 'user' && JSON.stringify(m.content).includes('Salut Wagu')), 'request: model, stream, persona, user text', req1)
  check(req1.provider?.only?.[0] === 'inceptron/fp4', 'LLM_PARAMS sent (provider routing, no preset needed)', req1.provider)

  x = await call('GET', `/api/v1/threads/${T}`)
  check(x.status === 200 && x.json.messages.length === 2 && x.json.messages[0].role === 'user' && textOf(x.json.messages[1]) === 'Bonjour à toi !' && x.json.running === false && x.json.thread.title === 'Salut Wagu', 'thread: both messages, title from the first', x.json)
  const before = requests.length
  x = await call('POST', `/api/v1/threads/${T}/messages`, 'ana', { id: M1, text: 'Salut Wagu' })
  await sleep(300)
  check(x.status === 200 && x.json.duplicate === true && requests.length === before, 'same message id again: nothing new', x.json)
  x = await call('POST', `/api/v1/threads/${T}/messages`, 'max', { id: randomUUID(), text: 'coucou' })
  check(x.status === 404, `posting in someone else's thread: 404 (${x.status})`)

  // A slow answer: busy, partial on reconnect, cancel.
  mode = 'slow'
  x = await call('POST', `/api/v1/threads/${T}/messages`, 'ana', { id: randomUUID(), text: 'Une question longue' })
  check(x.status === 202, 'slow run started')
  await sleep(1300)
  x = await call('POST', `/api/v1/threads/${T}/messages`, 'ana', { id: randomUUID(), text: 'Et encore' })
  check(x.status === 409, `second message while running: 409 (${x.status})`)
  x = await call('GET', '/api/v1/threads')
  check(x.json.threads[0]?.running === true, 'thread list: running')
  sse = listen(T)
  await sse.until((e) => e.event === 'partial')
  const partial = sse.events.find((e) => e.event === 'partial')
  check(sse.events[0]?.event === 'run' && sse.events[0].data.status === 'running' && /^Je réfléchis/.test(textOf(partial?.data)), 'late listener: running + the partial text so far', sse.events.slice(0, 3))
  x = await call('POST', `/api/v1/threads/${T}/cancel`)
  check(x.status === 200 && x.json.cancelled === true, 'cancel accepted')
  await sse.until((e) => e.event === 'run' && e.data.status !== 'running')
  check(sse.events.some((e) => e.event === 'run' && e.data.status === 'cancelled'), 'run cancelled', sse.events.map((e) => e.event + ':' + JSON.stringify(e.data).slice(0, 60)))
  await sse.stop()
  mode = 'normal'

  // The model fails.
  mode = 'error'
  sse = listen(T)
  await sleep(150)
  x = await call('POST', `/api/v1/threads/${T}/messages`, 'ana', { id: randomUUID(), text: 'Et maintenant ?' })
  await sse.until((e) => e.event === 'run' && e.data.status !== 'running', 15000)
  const failed = sse.events.find((e) => e.event === 'run' && e.data.status !== 'running')
  check(failed?.data.status === 'failed', 'provider error: run failed', failed)
  await sse.stop()
  mode = 'normal'

  // Persona re-read; history kept across a restart.
  writeFileSync(join(dir, 'SYSTEM.md'), 'Tu es Wagu (PERSONA-V2).')
  sse = listen(T)
  await sleep(150)
  await call('POST', `/api/v1/threads/${T}/messages`, 'ana', { id: randomUUID(), text: 'Encore un mot' })
  await sse.until((e) => e.event === 'run' && e.data.status !== 'running')
  await sse.stop()
  check(/PERSONA-V2/.test(JSON.stringify((requests.at(-1)?.messages || []).find((m) => m.role === 'system'))), 'persona changed on disk: used at once')
  const countBefore = (await call('GET', `/api/v1/threads/${T}`)).json.messages.length
  agent.kill(); await sleep(400); await startAgent()
  x = await call('GET', `/api/v1/threads/${T}`)
  check(x.status === 200 && x.json.messages.length === countBefore && countBefore >= 5, `after a restart: same ${countBefore} messages`, x.json.messages?.length)
  x = await call('GET', '/api/v1/threads')
  check(x.json.threads.length === 1 && x.json.threads[0].running === false, 'thread list after restart')

  // Delete.
  x = await call('DELETE', `/api/v1/threads/${T}`, 'max')
  check(x.status === 404, 'someone else cannot delete')
  x = await call('DELETE', `/api/v1/threads/${T}`)
  check(x.status === 200 && (await call('GET', `/api/v1/threads/${T}`)).status === 404, 'deleted')
} catch (e) {
  check(false, 'exception', e.stack)
} finally {
  agent?.kill(); api.close(); stopPg()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

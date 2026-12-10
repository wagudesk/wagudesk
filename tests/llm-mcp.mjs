// mcp-llm + wgd-llm end to end, against a fake OpenRouter (in this script):
// no real key is touched. Starts both binaries itself.
// env: MCP_LLM_BIN (default mcp/llm/target/release/mcp-llm),
//      WGD_LLM_BIN (default stack/llm/target/release/wgd-llm)
import http from 'node:http'
import { spawn } from 'node:child_process'
import { createHash, createHmac, randomBytes } from 'node:crypto'
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 900)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const sha = (s) => createHash('sha256').update(s).digest('hex')

// ---------- fake OpenRouter ----------
const MK = 'mk-' + randomBytes(8).toString('hex')
const TEAM_KEY = 'sk-or-' + randomBytes(8).toString('hex')
const HASH = 'h' + randomBytes(6).toString('hex')
const key = { limit: 5, limit_reset: 'monthly', usage: 100, usage_monthly: 2 }
const calls = []
const STRIPE_KEY = 'sk_test_' + randomBytes(8).toString('hex'), WHSEC = 'whsec_' + randomBytes(12).toString('hex')
const stripeCalls = [], stripeAccounts = [], sessions = {}
const api = http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', () => {
    const send = (code, v) => { res.writeHead(code, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
    const u = new URL(req.url, 'http://x')
    if (req.method === 'GET' && u.pathname === '/models') {
      return send(200, { data: [
        { id: 'deepseek/deepseek-v4.1-flash-1017', pricing: { prompt: '0.00000002', completion: '0.0000002' } },
        { id: 'anthropic/claude-sonnet-5.5', pricing: { prompt: '0.000002', completion: '0.00001' } },
      ] })
    }
    if (req.method === 'GET' && u.pathname === '/key') {
      if (req.headers.authorization !== `Bearer ${TEAM_KEY}`) return send(401, { error: { message: 'bad key' } })
      return send(200, { data: { limit: key.limit, limit_remaining: key.limit - key.usage_monthly, usage_monthly: key.usage_monthly, limit_reset: key.limit_reset, effective_budget: { resets_at: '2027-01-01T00:00:00Z' } } })
    }
    // Fake Stripe (same server): accounts v2, Checkout Sessions v1.
    if (u.pathname.startsWith('/v1/checkout') || u.pathname.startsWith('/v2/core/accounts')) {
      if (req.headers.authorization !== `Bearer ${STRIPE_KEY}` || !req.headers['stripe-version']) return send(401, { error: { code: 'auth', message: 'bad key or no version' } })
      stripeCalls.push(`${req.method} ${u.pathname}`)
      if (req.method === 'POST' && u.pathname === '/v2/core/accounts') {
        const b = JSON.parse(body)
        stripeAccounts.push({ b, idem: req.headers['idempotency-key'] })
        return send(200, { id: 'acct_test1', object: 'v2.core.account', display_name: b.display_name })
      }
      if (req.method === 'POST' && u.pathname === '/v1/checkout/sessions') {
        const f = Object.fromEntries(new URLSearchParams(body))
        const id = 'cs_test_' + randomBytes(6).toString('hex')
        const s = { id, object: 'checkout.session', url: `https://checkout.stripe.test/${id}`, status: 'open', payment_status: 'unpaid', currency: f['line_items[0][price_data][currency]'], amount_total: Number(f['line_items[0][price_data][unit_amount]']), metadata: { team: f['metadata[team]'], pack: f['metadata[pack]'], by: f['metadata[by]'] }, form: f }
        sessions[id] = s
        return send(200, s)
      }
      const m = u.pathname.match(/^\/v1\/checkout\/sessions\/(cs_[A-Za-z0-9_]+)$/)
      if (req.method === 'GET' && m && sessions[m[1]]) return send(200, sessions[m[1]])
      return send(404, { error: { code: 'resource_missing', message: 'no such object' } })
    }
    if (req.headers.authorization !== `Bearer ${MK}`) return send(401, { error: { message: 'not the management key' } })
    calls.push(`${req.method} ${u.pathname} ${body}`)
    if (u.pathname === `/keys/${HASH}` && req.method === 'GET') return send(200, { data: { name: 'wagudesk team', ...key, limit_remaining: key.limit - key.usage_monthly } })
    if (u.pathname === `/keys/${HASH}` && req.method === 'PATCH') { Object.assign(key, JSON.parse(body)); return send(200, { data: key }) }
    if (/^\/presets\/[^/]+\/chat\/completions$/.test(u.pathname) && req.method === 'POST') return send(200, { data: {} })
    send(404, { error: { message: 'not found' } })
  })
})
await new Promise((r) => api.listen(0, '127.0.0.1', r))
const apiUrl = `http://127.0.0.1:${api.address().port}`
const patches = () => calls.filter((c) => c.startsWith('PATCH'))
const presets = () => calls.filter((c) => c.startsWith('POST /presets'))

// ---------- wgd-llm ----------
const dir = mkdtempSync(join(tmpdir(), 'wgd-llm-'))
const SERVICE_KEY = randomBytes(32).toString('hex'), OTHER_KEY = randomBytes(32).toString('hex')
const models = [
  { name: 'deepseek', label: 'DeepSeek V4.1 Flash', model: 'deepseek/deepseek-v4.1-flash-1017', providers: ['inceptron/fp4'], reasoning: true, note: 'Par défaut.' },
  { name: 'sonnet', label: 'Claude Sonnet 5.5', model: 'anthropic/claude-sonnet-5.5', note: 'Plus cher.' },
]
writeFileSync(join(dir, 'config.json'), JSON.stringify({
  customers: {
    team: { key_sha256: sha(SERVICE_KEY), net: '127.0.0', hash: HASH, monthly_usd: 10, name: 'La Team', chat_url: 'https://chat-team.example/' },
    // Its key is valid, but requests from here are not from its network.
    elsewhere: { key_sha256: sha(OTHER_KEY), net: '10.9.9', hash: 'hother', monthly_usd: 10 },
  },
  models,
  max_credit_usd: 50,
  packs: [{ name: '10', credit_usd: 10, price_chf: 12 }],
  superadmins: ['boss@wagudesk.example'],
}))
const llmPort = 18000 + Math.floor(Math.random() * 500)
const startCentral = () => spawn(process.env.WGD_LLM_BIN ?? 'stack/llm/target/release/wgd-llm', [], {
  env: { ...process.env, LLM_LISTEN: `127.0.0.1:${llmPort}`, LLM_CONFIG: join(dir, 'config.json'), LLM_STATE_DIR: dir, OPENROUTER_URL: apiUrl, OPENROUTER_MANAGEMENT_KEY: MK, PRESET_PREFIX: 'wagudesk-team-', STRIPE_URL: apiUrl, STRIPE_SECRET_KEY: STRIPE_KEY, STRIPE_WEBHOOK_SECRET: WHSEC, RUST_LOG: 'warn' },
  stdio: ['ignore', 'inherit', 'inherit'],
})
let central = startCentral()
const waitHealth = async (port) => { for (let i = 0; i < 100; i++) { try { if ((await fetch(`http://127.0.0.1:${port}/health`)).ok) return } catch {} await sleep(100) } }
await waitHealth(llmPort)

// ---------- mcp-llm ----------
const INTERNAL = randomBytes(32).toString('hex')
const bAdmin = randomBytes(16).toString('hex'), bMember = randomBytes(16).toString('hex'), bBoss = randomBytes(16).toString('hex')
writeFileSync(join(dir, 'users.json'), JSON.stringify([
  { sha256: sha(bAdmin), login: 'ana', email: 'ana@example.com', role: 'admin' },
  { sha256: sha(bMember), login: 'max', email: 'max@example.com', role: 'member' },
  // A wagudesk superadmin, a plain member of this team.
  { sha256: sha(bBoss), login: 'boss', email: 'boss@wagudesk.example', role: 'member' },
]))
const port = llmPort + 500
const srv = spawn(process.env.MCP_LLM_BIN ?? 'mcp/llm/target/release/mcp-llm', [], {
  env: { ...process.env, LISTEN: `127.0.0.1:${port}`, MCP_USERS_FILE: join(dir, 'users.json'), LLM_BASE_URL: apiUrl, LLM_ALLOW_ANY_BASE: '1', LLM_API_KEY: TEAM_KEY, WGD_LLM_URL: `http://127.0.0.1:${llmPort}`, WGD_LLM_KEY: SERVICE_KEY, INTERNAL_KEY: INTERNAL, RUST_LOG: 'warn' },
  stdio: ['ignore', 'inherit', 'inherit'],
})
const URL_ = `http://127.0.0.1:${port}/mcp`
await waitHealth(port)

async function mcp(bearer) {
  let session = null, id = 0
  const post = async (body) => {
    const r = await fetch(URL_, { method: 'POST', headers: { Authorization: `Bearer ${bearer}`, 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'mcp-session-id': session } : {}) }, body: JSON.stringify(body) })
    session ??= r.headers.get('mcp-session-id')
    const text = await r.text()
    if (!r.ok) throw new Error(`HTTP ${r.status}: ${text}`)
    if (body.id == null) return null
    const json = text.split('\n').filter((l) => l.startsWith('data:') && l.slice(5).trim()).map((l) => JSON.parse(l.slice(5))).find((m) => m.id === body.id) ?? JSON.parse(text)
    if (json.error) throw new Error(JSON.stringify(json.error))
    return json.result
  }
  await post({ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '0' } } })
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    list: async () => (await post({ jsonrpc: '2.0', id: ++id, method: 'tools/list', params: {} })).tools.map((t) => t.name),
    call: async (name, args = {}) => { const r = await post({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } }); return { error: !!r.isError, text: r.content?.map((c) => c.text).join('\n') ?? '' } },
  }
}
const direct = (path, k, body) => fetch(`http://127.0.0.1:${llmPort}${path}`, { method: body ? 'POST' : 'GET', headers: { 'x-wgd-llm-key': k, 'Content-Type': 'application/json' }, body: body && JSON.stringify(body) })

try {
  // Start: the key's limit = monthly (10, it was 5), the preset = the default model.
  for (let i = 0; i < 30 && (!patches().length || !presets().length); i++) await sleep(100)
  check(key.limit === 10 && patches().length === 1, `start: limit set to the monthly amount (${key.limit})`, patches())
  check(presets().length === 1 && presets()[0].includes('/presets/wagudesk-team-team/') && presets()[0].includes('"only":["inceptron/fp4"]') && presets()[0].includes('"reasoning":{"enabled":true}'), "start: the team's preset = the default model", presets())

  // wgd-llm's own checks.
  let r0 = await direct('/v1/status', 'x'.repeat(64))
  check(r0.status === 401, `unknown service key: 401 (${r0.status})`)
  r0 = await direct('/v1/status', OTHER_KEY)
  check(r0.status === 403, `a team's key from another network: 403 (${r0.status})`)

  const r401 = await fetch(URL_, { method: 'POST', headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' }, body: '{}' })
  check(r401.status === 401, `mcp: no bearer: 401 (${r401.status})`)
  const admin = await mcp(bAdmin), member = await mcp(bMember)
  const tools = await admin.list()
  check(['llm_usage', 'llm_models', 'llm_use_model', 'llm_add_credit'].every((t) => tools.includes(t)), `tools listed (${tools.length})`, tools.join(' '))

  let r = await member.call('llm_usage')
  check(!r.error && /8\.00 USD left of 10\.00 USD \(used 2\.00 USD\)/.test(r.text) && /extra credit left: 0\.00 USD/.test(r.text) && /Model: DeepSeek V4\.1 Flash/.test(r.text), 'member: usage', r.text)
  r = await member.call('llm_models')
  check(!r.error && /- deepseek \[current\]: DeepSeek V4\.1 Flash [^\n]*0\.02 \/ 0\.20 USD/.test(r.text) && /- sonnet: Claude Sonnet 5\.5 [^\n]*2\.00 \/ 10\.00 USD/.test(r.text), 'models with prices, current marked', r.text)

  // Extra credit is paid: packs through Stripe Checkout.
  const sendEvent = async (sid, secret = WHSEC, type = 'v1.checkout.session.completed') => {
    const body = JSON.stringify({ id: 'evt_' + randomBytes(6).toString('hex'), object: 'v2.core.event', type, related_object: { id: sid, type: 'checkout_session', url: `/v1/checkout/sessions/${sid}` } })
    const t = Math.floor(Date.now() / 1000)
    const sig = createHmac('sha256', secret).update(`${t}.${body}`).digest('hex')
    return fetch(`http://127.0.0.1:${llmPort}/stripe/events`, { method: 'POST', headers: { 'Stripe-Signature': `t=${t},v1=${sig}`, 'Content-Type': 'application/json' }, body })
  }
  const buy = async () => {
    const p = await admin.call('llm_add_credit', { pack: '10' })
    const c = p.text.match(/code: "([0-9a-f]{8})"/)?.[1]
    const r = await admin.call('llm_add_credit', { pack: '10', code: c, confirmed: true })
    return { r, sid: r.text.match(/checkout\.stripe\.test\/(cs_test_[0-9a-f]+)/)?.[1] }
  }
  r = await member.call('llm_add_credit', { pack: '10' })
  check(r.error && /only an admin/.test(r.text), 'member cannot buy credit', r.text)
  r = await admin.call('llm_add_credit', { usd: 20 })
  check(r.error && /which pack\? pack: one of 10 \(10\.00 USD for 12\.00 CHF\)/.test(r.text), 'admin: free amount refused, packs listed', r.text)
  r = await admin.call('llm_add_credit', { pack: 'xl' })
  check(r.error && /pack "xl": one of 10/.test(r.text), 'unknown pack: refused', r.text)
  let d = await direct('/v1/credit', SERVICE_KEY, { usd: 20, by: 'ana', email: 'ana@example.com' })
  check(d.status === 402 && key.limit === 10, `wgd-llm: free credit for a non-superadmin: 402 (${d.status})`)
  r = await admin.call('llm_add_credit', { pack: '10' })
  const code = r.text.match(/code: "([0-9a-f]{8})"/)?.[1]
  check(!r.error && /^Nothing changed yet/.test(r.text) && /Buy the pack "10": 10\.00 USD of extra AI credit for 12\.00 CHF/.test(r.text) && /once paid: 18\.00 USD left this month, extra credit 10\.00 USD/.test(r.text) && code && stripeCalls.length === 0, 'admin: purchase shown with a code, Stripe not called', r.text)
  r = await member.call('llm_add_credit', { pack: '10', code, confirmed: true })
  check(r.error && stripeCalls.length === 0, 'member with the code: refused', r.text)
  r = await admin.call('llm_add_credit', { pack: '10', code, confirmed: true })
  const sid1 = r.text.match(/checkout\.stripe\.test\/(cs_test_[0-9a-f]+)/)?.[1]
  const s1 = sessions[sid1]
  check(!r.error && sid1 && /Payment page \(valid one hour\)/.test(r.text) && key.limit === 10, 'confirmed: a payment link, nothing credited yet', r.text)
  check(stripeAccounts.length === 1 && stripeAccounts[0].b.display_name === 'La Team' && stripeAccounts[0].b.configuration?.customer && stripeAccounts[0].idem, "the team's Stripe account (v2, customer) made once", JSON.stringify(stripeAccounts))
  check(s1 && s1.currency === 'chf' && s1.amount_total === 1200 && s1.form.customer_account === 'acct_test1' && s1.metadata.team === 'team' && s1.metadata.pack === '10' && s1.metadata.by === 'ana' && s1.form.success_url === 'https://chat-team.example/' && Math.abs(Number(s1.form.expires_at) - Date.now() / 1000 - 3600) < 60 && s1.form.mode === 'payment', 'Checkout Session: 12 CHF, account, team, one hour', JSON.stringify(s1?.form))
  r = await admin.call('llm_usage')
  check(/Payment pages opened and not paid yet: 1/.test(r.text) && /Extra credit packs[^\n]*10 \(10\.00 USD for 12\.00 CHF\)/.test(r.text), 'usage: packs and the open payment page', r.text)
  let e = await sendEvent(sid1, 'whsec_wrong')
  check(e.status === 400 && key.limit === 10, `event with a bad signature: 400 (${e.status})`)
  e = await sendEvent(sid1)
  check(e.ok && key.limit === 10, 'signed event, not paid yet: nothing credited')
  s1.status = 'complete'; s1.payment_status = 'paid'
  e = await sendEvent(sid1)
  check(e.ok && key.limit === 20, `paid: 10 USD credited (limit ${key.limit})`)
  e = await sendEvent(sid1)
  check(e.ok && key.limit === 20, 'the same event again: not credited twice')
  // Paid, but the amount is not the pack's: never credited.
  const b2 = await buy()
  Object.assign(sessions[b2.sid], { status: 'complete', payment_status: 'paid', amount_total: 100 })
  e = await sendEvent(b2.sid)
  check(e.ok && key.limit === 20, 'paid with another amount: not credited')
  // Expired: forgotten.
  const b3 = await buy()
  sessions[b3.sid].status = 'expired'
  r = await admin.call('llm_usage')
  check(!/Payment pages opened/.test(r.text), 'expired page forgotten', r.text)
  // Paid, event lost: credited at the next look.
  const b4 = await buy()
  Object.assign(sessions[b4.sid], { status: 'complete', payment_status: 'paid' })
  r = await member.call('llm_usage')
  check(key.limit === 30 && /extra credit left: 20\.00 USD/.test(r.text), `paid without an event: credited when looked at (limit ${key.limit})`, r.text)
  check(stripeAccounts.length === 1, 'Stripe account reused', stripeAccounts.length)

  // The gateway's credit.
  let g = await fetch(`http://127.0.0.1:${port}/internal/credit`)
  check(g.status === 403, `internal/credit without the key: 403 (${g.status})`)
  g = await fetch(`http://127.0.0.1:${port}/internal/credit`, { headers: { 'x-wgd-internal-key': INTERNAL } })
  const gj = await g.json()
  check(g.ok && gj.limit === 30 && gj.remaining === 28 && gj.extra_left === 20 && gj.reset === 'monthly', 'internal/credit: figures with the extra', JSON.stringify(gj))

  // wagudesk's superadmins: free (even as a plain member of the team).
  const boss = await mcp(bBoss)
  r = await boss.call('llm_add_credit', { usd: 500 })
  check(r.error && /from 1 to 50/.test(r.text), 'superadmin: more than max_credit_usd refused', r.text)
  r = await boss.call('llm_add_credit', { usd: 5 })
  const bcode = r.text.match(/code: "([0-9a-f]{8})"/)?.[1]
  check(!r.error && /free \(superadmin boss@wagudesk\.example\)/.test(r.text) && bcode, 'superadmin: free credit shown with a code', r.text)
  r = await boss.call('llm_add_credit', { usd: 5, code: bcode, confirmed: true })
  check(!r.error && /^Done: 5\.00 USD added/.test(r.text) && key.limit === 35, `superadmin: added without paying (limit ${key.limit})`, r.text)

  // Model.
  r = await member.call('llm_use_model', { model: 'sonnet' })
  check(r.error && /only an admin/.test(r.text), 'member cannot change the model', r.text)
  r = await admin.call('llm_use_model', { model: 'gpt-x' })
  check(r.error && /one of deepseek, sonnet/.test(r.text), 'unknown model: refused', r.text)
  const np = presets().length
  r = await admin.call('llm_use_model', { model: 'sonnet' })
  const mcode = r.text.match(/code: "([0-9a-f]{8})"/)?.[1]
  check(!r.error && /DeepSeek V4\.1 Flash -> Claude Sonnet 5\.5/.test(r.text) && /2\.00 USD in, 10\.00 USD out/.test(r.text) && mcode && presets().length === np, 'model: preview with price, nothing changed', r.text)
  r = await admin.call('llm_use_model', { model: 'sonnet', code: mcode, confirmed: true })
  check(!r.error && /now uses Claude Sonnet 5\.5/.test(r.text) && presets().length === np + 1 && presets().at(-1).includes('"model":"anthropic/claude-sonnet-5.5"') && !presets().at(-1).includes('inceptron'), 'confirmed: preset switched', r.text + '\n' + presets().at(-1))
  r = await admin.call('llm_use_model', { model: 'sonnet' })
  check(/Already in use/.test(r.text), 'same model: nothing to do', r.text)

  // A new month: last month the team spent 17 (10 monthly + 7 of the extra).
  central.kill(); await new Promise((r) => central.once('exit', r))
  const st = JSON.parse(readFileSync(join(dir, 'state.json'), 'utf8'))
  check(st.team.extra_left === 25 && st.team.model === "sonnet" && st.team.history.length === 4 && st.team.paid.length === 2, 'state kept: extra, model, history', JSON.stringify(st.team))
  st.team.month = '2000-01'
  writeFileSync(join(dir, 'state.json'), JSON.stringify(st))
  key.usage = st.team.base_total + 17 + 3
  key.usage_monthly = 3
  central = startCentral()
  await waitHealth(llmPort)
  for (let i = 0; i < 30 && key.limit === 35; i++) await sleep(100)
  check(key.limit === 28, `new month: 7 taken from the extra, limit 10 + 18 = ${key.limit}`)
  r = await admin.call('llm_usage')
  check(/extra credit left: 18\.00 USD/.test(r.text) && /25\.00 USD left of 28\.00 USD \(used 3\.00 USD\)/.test(r.text), 'usage after the new month', r.text)
  const st2 = JSON.parse(readFileSync(join(dir, 'state.json'), 'utf8'))
  check(st2.team.month !== '2000-01' && st2.team.preset_applied.includes('claude-sonnet'), 'month recorded, preset unchanged', JSON.stringify(st2.team))

  // Spending into the extra this month shows it shrinking.
  key.usage_monthly = 15; key.usage = st2.team.base_total + 15
  r = await member.call('llm_usage')
  check(/extra credit left: 13\.00 USD/.test(r.text), 'this month beyond the monthly credit: extra shown shrinking', r.text)
} catch (e) {
  check(false, 'exception', e.stack)
} finally {
  srv.kill(); central.kill(); api.close()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

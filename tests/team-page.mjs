// The team page (wgd-auth /team/<id>, its API /api/team/<id>) for a team's admins, with wgd-llm's
// admin API, end to end against a fake OpenRouter and a fake Stripe (in
// this script). Starts both binaries itself; session cookies are signed
// here like wgd-auth does (token.rs).
// env: WGD_AUTH_BIN, WGD_LLM_BIN (default: the debug builds; the pages:
//      ui/auth/build, `bun run build:auth` in ui/),
//      CHROMIUM + PUPPETEER + SHOTS=<dir> (optional): screenshots.
import http from 'node:http'
import { spawn } from 'node:child_process'
import { createHash, createHmac, randomBytes } from 'node:crypto'
import { mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { startFakeCp } from './fake-cp.mjs'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 900)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const sha = (s) => createHash('sha256').update(s).digest('hex')
const b64u = (b) => Buffer.from(b).toString('base64url')

// ---------- fake OpenRouter + Stripe ----------
const MK = 'mk-' + randomBytes(8).toString('hex')
const STRIPE_KEY = 'sk_test_' + randomBytes(8).toString('hex'), WHSEC = 'whsec_' + randomBytes(12).toString('hex')
const keys = {
  ha: { limit: 10, limit_reset: 'monthly', usage: 4, usage_monthly: 4 },
  hb: { limit: 10, limit_reset: 'monthly', usage: 1, usage_monthly: 1 },
}
const calls = [], sessions = {}
const api = http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', () => {
    const send = (code, v) => { res.writeHead(code, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
    const u = new URL(req.url, 'http://x')
    if (u.pathname.startsWith('/v1/checkout') || u.pathname.startsWith('/v2/core/accounts')) {
      if (req.headers.authorization !== `Bearer ${STRIPE_KEY}`) return send(401, { error: { message: 'bad key' } })
      if (req.method === 'POST' && u.pathname === '/v2/core/accounts') return send(200, { id: 'acct_test1', object: 'v2.core.account' })
      if (req.method === 'POST' && u.pathname === '/v1/checkout/sessions') {
        const f = Object.fromEntries(new URLSearchParams(body))
        const id = 'cs_test_' + randomBytes(6).toString('hex')
        sessions[id] = { id, object: 'checkout.session', url: `https://checkout.stripe.com/c/pay/${id}`, status: 'open', payment_status: 'unpaid', currency: f['line_items[0][price_data][currency]'], amount_total: Number(f['line_items[0][price_data][unit_amount]']), metadata: { team: f['metadata[team]'], pack: f['metadata[pack]'], by: f['metadata[by]'] }, form: f }
        return send(200, sessions[id])
      }
      const m = u.pathname.match(/^\/v1\/checkout\/sessions\/(cs_[A-Za-z0-9_]+)$/)
      if (req.method === 'GET' && m && sessions[m[1]]) return send(200, sessions[m[1]])
      return send(404, { error: { message: 'no such object' } })
    }
    if (req.headers.authorization !== `Bearer ${MK}`) return send(401, { error: { message: 'no' } })
    calls.push(`${req.method} ${u.pathname} ${body}`)
    const m = u.pathname.match(/^\/keys\/(\w+)$/)
    if (m && keys[m[1]] && req.method === 'GET') return send(200, { data: { ...keys[m[1]], limit_remaining: keys[m[1]].limit - keys[m[1]].usage_monthly } })
    if (m && keys[m[1]] && req.method === 'PATCH') { Object.assign(keys[m[1]], JSON.parse(body)); return send(200, { data: keys[m[1]] }) }
    if (/^\/presets\/[^/]+\/chat\/completions$/.test(u.pathname)) return send(200, { data: {} })
    send(404, { error: { message: 'not found' } })
  })
})
await new Promise((r) => api.listen(0, '127.0.0.1', r))
const apiUrl = `http://127.0.0.1:${api.address().port}`

// ---------- wgd-llm ----------
const dir = mkdtempSync(join(tmpdir(), 'wgd-team-'))
const ADMIN_KEY = randomBytes(32).toString('hex')
writeFileSync(join(dir, 'llm.json'), JSON.stringify({
  customers: {
    atelier: { key_sha256: sha('a'.repeat(64)), net: '172.30.1', hash: 'ha', monthly_usd: 10, name: "L'Atelier", chat_url: 'https://chat-atelier.example/' },
    bistrot: { key_sha256: sha('b'.repeat(64)), net: '172.30.2', hash: 'hb', monthly_usd: 10, name: 'Bistrot', chat_url: 'https://chat-bistrot.example/' },
  },
  models: [
    { name: 'deepseek', label: 'DeepSeek V4.1 Flash', model: 'deepseek/deepseek-v4.1-flash-1017', note: 'Par défaut : rapide et très économique.', providers: ['inceptron/fp4'], reasoning: true },
    { name: 'sonnet', label: 'Claude Sonnet 5.5', model: 'anthropic/claude-sonnet-5.5' },
  ],
  max_credit_usd: 50,
  packs: [{ name: '10', credit_usd: 10, price_chf: 12 }, { name: '25', credit_usd: 25, price_chf: 28 }],
  superadmins: ['boss@wagudesk.example'],
}))
const llmPort = 19000 + Math.floor(Math.random() * 400)
const llm = spawn(process.env.WGD_LLM_BIN ?? 'target/debug/wgd-llm', [], {
  env: { ...process.env, LLM_LISTEN: `127.0.0.1:${llmPort}`, LLM_CONFIG: join(dir, 'llm.json'), LLM_STATE_DIR: dir, OPENROUTER_URL: apiUrl, OPENROUTER_MANAGEMENT_KEY: MK, STRIPE_URL: apiUrl, STRIPE_SECRET_KEY: STRIPE_KEY, STRIPE_WEBHOOK_SECRET: WHSEC, LLM_ADMIN_KEY: ADMIN_KEY, LLM_ADMIN_FROM: '127.0.0.1', RUST_LOG: 'warn' },
  stdio: ['ignore', 'inherit', 'inherit'],
})

// ---------- a fake wgd-cp: the team's own AI providers (tests/fake-cp.mjs) ----------
const cp = await startFakeCp({ teams: { atelier: { admins: ['ana@atelier.example'], allowed: true }, bistrot: { admins: ['zoe@bistrot.example'], allowed: false } }, superadmins: ['boss@wagudesk.example'] })

// ---------- wgd-auth ----------
const AUTH_KEY = randomBytes(32)
writeFileSync(join(dir, 'users.json'), JSON.stringify({
  customers: {
    atelier: { name: "L'Atelier", origin: 'https://chat-atelier.example', users: [
      { email: 'ana@atelier.example', login: 'ana', role: 'admin', name: 'Ana Lopes', password_hash: '' },
      { email: 'max@atelier.example', login: 'max', role: 'member', name: 'Max', password_hash: '' },
    ] },
    bistrot: { name: 'Bistrot', origin: 'https://chat-bistrot.example', users: [{ email: 'zoe@bistrot.example', login: 'zoe', role: 'admin', name: 'Zoé', password_hash: '' }] },
  },
  superadmins: ['boss@wagudesk.example'],
}))
const authPort = llmPort + 400
const AUTH = `http://127.0.0.1:${authPort}`
const auth = spawn(process.env.WGD_AUTH_BIN ?? 'target/debug/wgd-auth', [], {
  env: {
    ...process.env, AUTH_LISTEN: `127.0.0.1:${authPort}`, AUTH_PUBLIC_URL: AUTH, AUTH_KEY: AUTH_KEY.toString('hex'),
    AUTH_PROVIDERS: Buffer.from(JSON.stringify([{ id: 'test', name: 'Test', issuer: 'http://127.0.0.1:9', client_id: 'x', client_secret: 'y' }])).toString('base64'),
    AUTH_UI_DIR: 'ui/auth/build', AUTH_USERS_FILE: join(dir, 'users.json'), LLM_URL: `http://127.0.0.1:${llmPort}`, LLM_ADMIN_KEY: ADMIN_KEY, CP_URL: cp.url, CP_KEY: cp.key, RUST_LOG: 'info',
  },
  stdio: ['ignore', 'pipe', 'pipe'],
})
// Its log (info): what the pages did, never a key.
let authLog = ''
auth.stdout.on('data', (d) => { authLog += d }); auth.stderr.on('data', (d) => { authLog += d })
const waitHealth = async (port) => { for (let i = 0; i < 100; i++) { try { if ((await fetch(`http://127.0.0.1:${port}/health`)).ok) return } catch {} await sleep(100) } }
await waitHealth(llmPort); await waitHealth(authPort)

const sso = (e, n) => {
  const payload = b64u(JSON.stringify({ e, n, exp: Math.floor(Date.now() / 1000) + 3600 }))
  const tag = createHmac('sha256', AUTH_KEY).update(`sso.${payload}`).digest('base64url')
  return `wgd_sso=${payload}.${tag}`
}
const ANA = sso('ana@atelier.example', 'Ana Lopes'), MAX = sso('max@atelier.example', 'Max'), ZOE = sso('zoe@bistrot.example', 'Zoé'), BOSS = sso('boss@wagudesk.example', 'Boss')
const get = (path, cookie) => fetch(AUTH + path, { redirect: 'manual', headers: cookie ? { Cookie: cookie } : {} })
const getJ = async (path, cookie) => { const r = await get(path, cookie); return { status: r.status, v: await r.json().catch(() => null) } }
const act = async (path, cookie, token, body) => {
  const r = await fetch(AUTH + path, { method: 'POST', headers: { Cookie: cookie, 'Content-Type': 'application/json', 'X-Wgd-Token': token ?? '' }, body: JSON.stringify(body) })
  return { status: r.status, v: await r.json().catch(() => null) }
}
const sendEvent = async (sid) => {
  const body = JSON.stringify({ id: 'evt_' + randomBytes(6).toString('hex'), object: 'v2.core.event', type: 'v1.checkout.session.completed', related_object: { id: sid, type: 'checkout_session', url: `/v1/checkout/sessions/${sid}` } })
  const t = Math.floor(Date.now() / 1000)
  const sig = createHmac('sha256', WHSEC).update(`${t}.${body}`).digest('hex')
  return fetch(`http://127.0.0.1:${llmPort}/stripe/events`, { method: 'POST', headers: { 'Stripe-Signature': `t=${t},v1=${sig}`, 'Content-Type': 'application/json' }, body })
}

try {
  // The page itself: signed in first, then the app's shell.
  let r = await get('/team/atelier')
  check(r.status === 302 && r.headers.get('location') === '/login', `no session: to the sign-in (${r.status})`)
  r = await get('/team/atelier', ANA)
  const shell = await r.text()
  check(r.status === 200 && /<meta http-equiv="content-security-policy" content="[^"]*script-src 'self' 'sha256-/.test(shell) && /frame-ancestors 'none'/.test(r.headers.get('content-security-policy') || ''), 'shell: 200, CSP with the script hash, no framing')

  // Who may see its data.
  let j = await getJ('/api/team/atelier')
  check(j.status === 401 && j.v?.error === 'signin', `API, no session: 401 (${j.status})`)
  j = await getJ('/api/team/atelier', MAX)
  check(j.status === 403 && j.v?.error === 'member', `member, not admin: 403 member (${j.status} ${j.v?.error})`)
  j = await getJ('/api/team/atelier', ZOE)
  check(j.status === 403 && j.v?.error === 'outsider', `admin of another team: 403 outsider (${j.status})`)
  j = await getJ('/api/team/nope', ANA)
  check(j.status === 404, `unknown team: 404 (${j.status})`)
  j = await getJ('/api/team/atelier', BOSS)
  check(j.status === 200, `superadmin: allowed (${j.status})`)

  // Home: the teams this account manages.
  j = await getJ('/api/me', ANA)
  check(j.v?.managed?.length === 1 && j.v.managed[0].id === 'atelier' && j.v.teams[0].url === 'https://chat-atelier.example/', 'home (admin): its team, and the team page')
  check((await getJ('/api/me', MAX)).v?.managed?.length === 0, 'home (member): no team page')

  // The data.
  j = await getJ('/api/team/atelier', ANA)
  let d = j.v
  const lt = () => d.llm?.team ?? {}
  check(d.name === "L'Atelier" && lt().remaining === 6 && !JSON.stringify(d).includes('Bistrot'), 'one team, its figures, no other team', JSON.stringify(d).slice(0, 400))
  check(lt().packs?.length === 2 && lt().packs[0].credit_usd === 10 && lt().packs[0].price_chf === 12, 'packs: credit and price')
  check(lt().model?.name === 'deepseek' && d.llm.models.find((m) => m.name === 'deepseek')?.providers?.[0] === 'inceptron/fp4', 'model: current, details')
  check(d.members.some((m) => m.email === 'max@atelier.example') && d.members.every((m) => !('password_hash' in m)), 'members listed, no hash')
  const t = d.token

  // Buying.
  j = await act('/api/team/atelier/buy', ANA, 'forged.token', { pack: '10' })
  check(j.status === 403 && j.v?.error === 'expired' && !Object.keys(sessions).length, 'forged token: nothing')
  j = await act('/api/team/atelier/buy', ANA, '', { pack: '10' })
  check(j.status === 403 && !Object.keys(sessions).length, 'no token: nothing')
  j = await act('/api/team/bistrot/buy', ZOE, t, { pack: '10' })
  check(j.v?.error === 'expired' && !Object.keys(sessions).length, "another admin with ana's token: nothing")
  const tb = (await getJ('/api/team/bistrot', BOSS)).v.token
  j = await act('/api/team/atelier/buy', BOSS, tb, { pack: '10' })
  check(j.v?.error === 'expired', 'token of another team: nothing')
  j = await act('/api/team/atelier/buy', MAX, t, { pack: '10' })
  check(j.status === 403 && !Object.keys(sessions).length, 'member cannot buy')
  r = await fetch(AUTH + '/api/team/atelier/buy', { method: 'POST', headers: { Cookie: ANA, 'Content-Type': 'application/x-www-form-urlencoded', 'X-Wgd-Token': t }, body: 'pack=10' })
  check(r.status >= 400 && !Object.keys(sessions).length, `a form post (not JSON): refused (${r.status})`)
  j = await act('/api/team/atelier/buy', ANA, t, { pack: '99' })
  check(j.v?.error === 'pay', 'unknown pack: refused', JSON.stringify(j))
  j = await act('/api/team/atelier/buy', ANA, t, { pack: '10' })
  const loc = j.v?.url || ''
  const sid = loc.match(/(cs_test_[0-9a-f]+)$/)?.[1]
  const s = sessions[sid] || { form: {} }
  check(j.status === 200 && loc.startsWith('https://checkout.stripe.com/c/pay/') && s.amount_total === 1200 && s.currency === 'chf' && s.metadata.team === 'atelier' && s.metadata.by === 'ana@atelier.example', 'pack 10: Stripe URL, 12 CHF, team and buyer', loc)
  check(s.form.success_url === `${AUTH}/team/atelier?ok=back` && s.form.cancel_url === `${AUTH}/team/atelier?ok=back`, 'Stripe sends the payer back to the team page', s.form.success_url)
  d = (await getJ('/api/team/atelier', ANA)).v
  check(lt().pending?.[0]?.pack === '10' && lt().pending[0].by === 'ana@atelier.example', 'payment pending')
  sessions[sid].status = 'complete'; sessions[sid].payment_status = 'paid'
  r = await sendEvent(sid)
  check(r.ok, `Stripe event accepted (${r.status})`)
  d = (await getJ('/api/team/atelier', ANA)).v
  const bought = lt().history?.find((h) => h.paid_chf != null)
  check(keys.ha.limit === 20 && lt().paid_chf_total === 12 && bought?.credit_usd === 10 && bought.pack === '10' && lt().remaining === 16, `paid: limit 20 (${keys.ha.limit}), purchases, history, credit left`)

  // Model.
  j = await act('/api/team/atelier/model', MAX, t, { name: 'sonnet' })
  check(j.status === 403, 'member cannot change the model')
  j = await act('/api/team/atelier/model', ANA, t, { name: 'sonnet' })
  const preset = calls.filter((c) => c.startsWith('POST /presets/wagudesk-team-atelier/')).at(-1) || ''
  check(j.status === 200 && preset.includes('anthropic/claude-sonnet-5.5'), 'model changed: preset', preset)
  d = (await getJ('/api/team/atelier', ANA)).v
  check(lt().model?.label === 'Claude Sonnet 5.5' && lt().history?.some((h) => h.model === 'sonnet' && h.by === 'ana@atelier.example'), 'model: panel, history by ana')
  j = await act('/api/team/atelier/model', ANA, t, { name: 'gpt-x' })
  check(j.v?.error === 'llm', 'unknown model: refused')
  j = await act('/api/team/atelier/nope', ANA, t, {})
  check(j.status === 404, `unknown action: 404 (${j.status})`)

  // wgd-llm's admin checkout itself.
  d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/checkout`, { method: 'POST', headers: { 'x-wgd-admin-key': 'x'.repeat(64), 'Content-Type': 'application/json' }, body: JSON.stringify({ team: 'atelier', pack: '10', by: 'x', back: 'https://a/' }) })
  check(d.status === 403, `admin checkout, wrong key: 403 (${d.status})`)
  d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/checkout`, { method: 'POST', headers: { 'x-wgd-admin-key': ADMIN_KEY, 'Content-Type': 'application/json' }, body: JSON.stringify({ team: 'atelier', pack: '10', by: 'x', back: 'javascript:alert(1)' }) })
  check(d.status === 422, `admin checkout, back not https: 422 (${d.status})`)

  // « Modèles IA »: the team's own AI providers, through wgd-cp (tests/fake-cp.mjs).
  const SECRET = 'sk-test-' + randomBytes(10).toString('hex')
  const cpLast = (path) => cp.calls.filter((c) => c.path === path).at(-1)
  d = (await getJ('/api/team/atelier', ANA)).v
  check(d.cp?.ai?.allowed === true && d.cp.ai.presets?.length === 5 && d.cp.ai.providers?.[0]?.id === 'mistral', 'ai: the section\'s data from wgd-cp (allowed, presets, providers)', JSON.stringify(d.cp?.ai).slice(0, 200))
  check((await getJ('/api/team/bistrot', ZOE)).v?.cp?.ai?.allowed === false, 'ai: another team, not allowed')
  j = await getJ('/api/team/atelier/ai/models?provider=mistral', ANA)
  check(j.status === 200 && j.v.models?.length === 3 && cpLast('/v1/teams/atelier/ai/models')?.query?.by === 'ana@atelier.example', 'ai: the models, asked by wgd-auth for the signed-in admin', JSON.stringify(j))
  const before = cp.calls.length
  j = await getJ('/api/team/atelier/ai/models?provider=mistral', MAX)
  check(j.status === 403 && j.v?.error === 'member', `ai: a member may not list the models (${j.status})`)
  j = await getJ('/api/team/atelier/ai/models?provider=mistral', ZOE)
  check(j.status === 403 && j.v?.error === 'outsider' && cp.calls.length === before, `ai: another team's admin neither; wgd-cp not even asked (${j.status})`)
  j = await getJ('/api/team/atelier/ai/models?provider=nope', ANA)
  check(j.status === 422 && j.v?.error === 'ai-noprovider', 'ai: an unknown provider, its code', JSON.stringify(j))
  const ta = d.token
  j = await act('/api/team/atelier/ai/providers', MAX, ta, { id: 'local', kind: 'openai-compatible', url: 'http://10.0.0.5:11434/v1', key: SECRET })
  check(j.status === 403, `ai: a member may not add a provider (${j.status})`)
  const tz = (await getJ('/api/team/bistrot', ZOE)).v.token
  j = await act('/api/team/atelier/ai/providers', ZOE, tz, { id: 'local', kind: 'openai-compatible', url: 'http://10.0.0.5:11434/v1', key: SECRET })
  check(j.status === 403, `ai: another team's admin may not either (${j.status})`)
  j = await act('/api/team/atelier/ai/providers', ANA, tz, { id: 'local', kind: 'openai-compatible', url: 'http://10.0.0.5:11434/v1', key: SECRET })
  check(j.status === 403 && j.v?.error === 'expired', 'ai: with another team\'s token: refused')
  j = await act('/api/team/atelier/ai/providers', ANA, ta, { id: 'pub', kind: 'openai-compatible', url: 'http://api.example.ai/v1', key: 'x' })
  check(j.status === 422 && j.v?.error === 'ai-url', 'ai: wgd-cp\'s refusal as a fixed code', JSON.stringify(j))
  j = await act('/api/team/atelier/ai/providers', ANA, ta, { id: 'local', kind: 'openai-compatible', url: 'http://10.0.0.5:11434/v1', key: SECRET })
  const sent = cpLast('/v1/teams/atelier/ai/providers')?.body ?? {}
  check(j.status === 202 && j.v?.task > 0 && sent.by === 'ana@atelier.example' && sent.key === SECRET && sent.kind === 'openai-compatible' && sent.url === 'http://10.0.0.5:11434/v1', 'ai: a provider added: the key goes to wgd-cp, a task', JSON.stringify({ j, sent: { ...sent, key: sent.key === SECRET } }))
  d = (await getJ('/api/team/atelier', ANA)).v
  check(!JSON.stringify(d).includes(SECRET) && !authLog.includes(SECRET), 'ai: the key never back on the page, nor in wgd-auth\'s log')
  j = await act('/api/team/atelier/ai/usage', ANA, ta, { chat: 'mistral:mistral-large-latest', images: 'mistral:pixtral-large-latest', dictation: '', tasks: ['local:qwen3:14b', 'mistral:mistral-large-latest'], fallback: 'local:qwen3:14b' })
  const u = cpLast('/v1/teams/atelier/ai/usage')?.body ?? {}
  check(j.status === 202 && u.chat === 'mistral:mistral-large-latest' && u.tasks?.join('|') === 'local:qwen3:14b|mistral:mistral-large-latest' && u.fallback === 'local:qwen3:14b' && u.by === 'ana@atelier.example', 'ai: the usages passed on as they are', JSON.stringify(u))
  j = await act('/api/team/atelier/ai/test', ANA, ta, { provider: 'local', model: 'qwen3:14b' })
  check(j.status === 202 && cpLast('/v1/teams/atelier/ai/test')?.body?.model === 'qwen3:14b', 'ai: a test')
  j = await act('/api/team/atelier/ai/providers/remove', ANA, ta, { id: 'nope' })
  check(j.status === 422 && j.v?.error === 'ai-noprovider', 'ai: removing an unknown provider, its code')
  j = await act('/api/team/atelier/ai/wagudesk', BOSS, (await getJ('/api/team/atelier', BOSS)).v.token, {})
  check(j.status === 202 && cpLast('/v1/teams/atelier/ai/wagudesk')?.body?.by === 'boss@wagudesk.example', 'ai: a superadmin may act on the team page too')
  j = await act('/api/team/bistrot/ai/usage', ZOE, tz, { chat: 'x:y' })
  check(j.status === 422 && j.v?.error === 'ai-notallowed', 'ai: a team not allowed: its code', JSON.stringify(j))
  // « Modèles IA » in a browser (when one is given): the section, the add
  // flow, the usages with the provider's models, at 1280 and 390 px.
  if (process.env.CHROMIUM && process.env.PUPPETEER) {
    const { default: puppeteer } = await import(process.env.PUPPETEER)
    const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
    const clickText = (page, sel, text) => page.$$eval(sel, (els, t) => { const e = els.find((x) => x.textContent.includes(t)); if (e) e.click(); return !!e }, text)
    try {
      for (const width of [1280, 390]) {
        const page = await (await browser.createBrowserContext()).newPage()
        page.on('dialog', (dl) => dl.accept())
        page.on('pageerror', (e) => check(false, 'browser: no error in the page', e.message))
        page.on('console', (m) => { if (m.type() === 'error' && !/Failed to load resource/.test(m.text())) check(false, 'browser: no error in the console', m.text()) })
        await page.setViewport({ width, height: 900, deviceScaleFactor: 1 })
        await page.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: 'dark' }])
        await page.setCookie({ name: 'wgd_sso', value: ANA.slice('wgd_sso='.length), url: AUTH })
        await page.goto(AUTH + '/team/atelier', { waitUntil: 'networkidle0' })
        const txt = await page.$eval('#modeles-ia', (e) => e.textContent).catch(() => '')
        check(/Modèles IA/.test(txt) && /mistral/.test(txt) && /Usages/.test(txt), `browser ${width}: « Modèles IA », its providers and usages`, txt.slice(0, 300))
        check(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1), `browser ${width}: no horizontal scroll`)
        await clickText(page, '#modeles-ia button', 'Ajouter un fournisseur')
        await page.waitForSelector('#modeles-ia .tile')
        const tiles = await page.$$eval('#modeles-ia .tile', (t) => t.map((x) => x.textContent))
        check(tiles.length === 5 && tiles.some((x) => x.includes('Compatible OpenAI')) && tiles.some((x) => x.includes('Anthropic')), `browser ${width}: the preset tiles and OpenAI-compatible`, tiles.join(' | '))
        await clickText(page, '#modeles-ia .tile', 'AWS Bedrock')
        await page.waitForSelector('#modeles-ia form.add input[name=key]')
        const f = await page.$eval('#modeles-ia form.add', (x) => ({ key: x.querySelector('input[name=key]')?.type, url: !!x.querySelector('input[name=url]'), region: !!x.querySelector('input[name=region]'), pid: x.querySelector('input[name=pid]')?.value }))
        check(f.key === 'password' && !f.url && f.region && f.pid === 'bedrock', `browser ${width}: Bedrock asks its key (a password field) and region`, JSON.stringify(f))
        await clickText(page, '#modeles-ia form.add button', 'Retour')
        await clickText(page, '#modeles-ia .tile', 'Compatible OpenAI')
        await page.waitForSelector('#modeles-ia form.add input[name=url]')
        if (width === 1280) {
          const n0 = cp.calls.length
          await page.type('#modeles-ia form.add input[name=url]', 'http://10.0.0.6:8000/v1')
          await page.type('#modeles-ia form.add input[name=key]', 'sk-page-' + 'z'.repeat(12))
          await clickText(page, '#modeles-ia form.add button', 'Vérifier et ajouter')
          for (let i = 0; i < 50 && !cp.calls.slice(n0).some((c) => c.path === '/v1/teams/atelier/ai/providers'); i++) await sleep(100)
          const c = cp.calls.slice(n0).find((x) => x.path === '/v1/teams/atelier/ai/providers')?.body ?? {}
          check(c.id === 'local-2' && c.kind === 'openai-compatible' && c.url === 'http://10.0.0.6:8000/v1' && c.key === 'sk-page-' + 'z'.repeat(12), 'browser: a provider added from the form (a free name, the key sent once)', JSON.stringify({ ...c, key: !!c.key }))
          await sleep(500)
          const keyLeft = await page.evaluate(() => [...document.querySelectorAll('input[type=password]')].some((x) => x.value))
          check(!keyLeft, 'browser: the key typed is not kept in the page')
          // A usage: the provider's models offered, the capabilities shown.
          await page.select('#modeles-ia select[aria-label="Fournisseur pour Conversation"]', 'mistral')
          await page.waitForFunction(() => document.querySelectorAll('#models-mistral option').length === 3, { timeout: 5000 }).catch(() => {})
          check(await page.$$eval('#models-mistral option', (o) => o.map((x) => x.value).join(',')) === 'mistral-large-latest,pixtral-large-latest,voxtral-small-latest', 'browser: the models of the provider offered for the usage')
          await page.type('#modeles-ia input[aria-label="Modèle pour Conversation"]', 'pixtral-large-latest')
          const caps = await page.$$eval('#modeles-ia td.caps .cap.yes', (c) => c.map((x) => x.textContent).join(','))
          check(caps.includes('outils') && caps.includes('images'), 'browser: the model\'s capabilities as badges', caps)
          const n1 = cp.calls.length
          await clickText(page, '#modeles-ia form.usages button', "Utiliser les fournisseurs de l'équipe")
          for (let i = 0; i < 50 && !cp.calls.slice(n1).some((x) => x.path === '/v1/teams/atelier/ai/usage'); i++) await sleep(100)
          const us = cp.calls.slice(n1).find((x) => x.path === '/v1/teams/atelier/ai/usage')?.body ?? {}
          check(us.chat === 'mistral:pixtral-large-latest' && us.images === '' && Array.isArray(us.tasks), 'browser: the usages saved (after a confirmation)', JSON.stringify(us))
          await sleep(500)
          check(/Revenir au crédit wagudesk/.test(await page.$eval('#modeles-ia', (e) => e.textContent)), 'browser: in use, « Revenir au crédit wagudesk » offered')
        }
        if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, `team-ai${width < 500 ? '-phone' : ''}.png`), fullPage: true })
      }
    } finally {
      await browser.close()
    }
  }
  if (process.env.CHROMIUM && process.env.PUPPETEER && process.env.SHOTS) {
    const { default: puppeteer } = await import(process.env.PUPPETEER)
    const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
    for (const [name, scheme, width, path, who] of [['team-back', 'dark', 1280, '/team/atelier?ok=back', ANA], ['team', 'dark', 1280, '/team/atelier', ANA], ['team-phone', 'dark', 390, '/team/atelier', ANA], ['team-home', 'dark', 1280, '/', ANA], ['team-member', 'dark', 1280, '/team/atelier', MAX], ['login', 'dark', 1280, '/login?rd=' + encodeURIComponent('https://chat-atelier.example/'), null], ['denied', 'dark', 1280, '/go?rd=' + encodeURIComponent('https://chat-bistrot.example/'), ANA], ['logout', 'dark', 1280, '/logout?rd=' + encodeURIComponent('https://chat-atelier.example/'), null]]) {
      const page = await (await browser.createBrowserContext()).newPage()
      await page.setViewport({ width, height: 900, deviceScaleFactor: 1 })
      await page.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: scheme }])
      if (who) await page.setCookie({ name: 'wgd_sso', value: who.slice('wgd_sso='.length), url: AUTH })
      await page.goto(AUTH + path, { waitUntil: 'networkidle0' })
      await page.screenshot({ path: join(process.env.SHOTS, `${name}.png`), fullPage: true })
    }
    await browser.close()
    log('screenshots in', process.env.SHOTS)
  }
} catch (e) {
  check(false, 'exception', e.stack)
} finally {
  auth.kill(); llm.kill(); api.close(); cp.close()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

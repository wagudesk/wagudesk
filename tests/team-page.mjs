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
const llm = spawn(process.env.WGD_LLM_BIN ?? 'stack/llm/target/debug/wgd-llm', [], {
  env: { ...process.env, LLM_LISTEN: `127.0.0.1:${llmPort}`, LLM_CONFIG: join(dir, 'llm.json'), LLM_STATE_DIR: dir, OPENROUTER_URL: apiUrl, OPENROUTER_MANAGEMENT_KEY: MK, STRIPE_URL: apiUrl, STRIPE_SECRET_KEY: STRIPE_KEY, STRIPE_WEBHOOK_SECRET: WHSEC, LLM_ADMIN_KEY: ADMIN_KEY, LLM_ADMIN_FROM: '127.0.0.1', RUST_LOG: 'warn' },
  stdio: ['ignore', 'inherit', 'inherit'],
})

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
const auth = spawn(process.env.WGD_AUTH_BIN ?? 'stack/auth/target/debug/wgd-auth', [], {
  env: {
    ...process.env, AUTH_LISTEN: `127.0.0.1:${authPort}`, AUTH_PUBLIC_URL: AUTH, AUTH_KEY: AUTH_KEY.toString('hex'),
    AUTH_PROVIDERS: Buffer.from(JSON.stringify([{ id: 'test', name: 'Test', issuer: 'http://127.0.0.1:9', client_id: 'x', client_secret: 'y' }])).toString('base64'),
    AUTH_UI_DIR: 'ui/auth/build', AUTH_USERS_FILE: join(dir, 'users.json'), LLM_URL: `http://127.0.0.1:${llmPort}`, LLM_ADMIN_KEY: ADMIN_KEY, RUST_LOG: 'warn',
  },
  stdio: ['ignore', 'inherit', 'inherit'],
})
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
  auth.kill(); llm.kill(); api.close()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

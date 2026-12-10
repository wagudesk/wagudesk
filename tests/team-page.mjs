// The team page (wgd-auth /team/<id>) for a team's admins, with wgd-llm's
// admin API, end to end against a fake OpenRouter and a fake Stripe (in
// this script). Starts both binaries itself; session cookies are signed
// here like wgd-auth does (token.rs).
// env: WGD_AUTH_BIN, WGD_LLM_BIN (default: the release builds),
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
const llm = spawn(process.env.WGD_LLM_BIN ?? 'stack/llm/target/release/wgd-llm', [], {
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
const auth = spawn(process.env.WGD_AUTH_BIN ?? 'stack/auth/target/release/wgd-auth', [], {
  env: {
    ...process.env, AUTH_LISTEN: `127.0.0.1:${authPort}`, AUTH_PUBLIC_URL: AUTH, AUTH_KEY: AUTH_KEY.toString('hex'),
    AUTH_PROVIDERS: Buffer.from(JSON.stringify([{ id: 'test', name: 'Test', issuer: 'http://127.0.0.1:9', client_id: 'x', client_secret: 'y' }])).toString('base64'),
    AUTH_USERS_FILE: join(dir, 'users.json'), LLM_URL: `http://127.0.0.1:${llmPort}`, LLM_ADMIN_KEY: ADMIN_KEY, RUST_LOG: 'warn',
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
const post = (path, cookie, fields) => fetch(AUTH + path, { method: 'POST', redirect: 'manual', headers: { Cookie: cookie, 'Content-Type': 'application/x-www-form-urlencoded' }, body: new URLSearchParams(fields).toString() })
const tokenOf = (html) => html.match(/name="t" value="([^"]+)"/)?.[1]?.replace(/&amp;/g, '&')
const sendEvent = async (sid) => {
  const body = JSON.stringify({ id: 'evt_' + randomBytes(6).toString('hex'), object: 'v2.core.event', type: 'v1.checkout.session.completed', related_object: { id: sid, type: 'checkout_session', url: `/v1/checkout/sessions/${sid}` } })
  const t = Math.floor(Date.now() / 1000)
  const sig = createHmac('sha256', WHSEC).update(`${t}.${body}`).digest('hex')
  return fetch(`http://127.0.0.1:${llmPort}/stripe/events`, { method: 'POST', headers: { 'Stripe-Signature': `t=${t},v1=${sig}`, 'Content-Type': 'application/json' }, body })
}

try {
  // Who may see it.
  let r = await get('/team/atelier')
  check(r.status === 302 && r.headers.get('location') === '/login', `no session: to the sign-in (${r.status})`)
  r = await get('/team/atelier', MAX)
  check(r.status === 403 && /Réservé aux administrateurs/.test(await r.text()), `member, not admin: 403, says who to ask (${r.status})`)
  r = await get('/team/atelier', ZOE)
  check(r.status === 403 && /ne fait pas partie de cette équipe/.test(await r.text()), `admin of another team: 403 (${r.status})`)
  r = await get('/team/nope', ANA)
  check(r.status === 404, `unknown team: 404 (${r.status})`)
  r = await get('/team/atelier', BOSS)
  check(r.status === 200, `superadmin: allowed (${r.status})`)

  // Home: a "Gérer" row for admins only.
  check(/<a class="tl sa" href="\/team\/atelier">/.test(await (await get('/', ANA)).text()), 'home (admin): row to the team page')
  check(!/href="\/team\//.test(await (await get('/', MAX)).text()), 'home (member): no such row')
  check(/href="\/team\/atelier">Page d'équipe/.test(await (await get('/admin?team=atelier', BOSS)).text()), 'superadmin page: link to the team page')

  // The page.
  r = await get('/team/atelier', ANA)
  let html = await r.text()
  const csp = r.headers.get('content-security-policy') || ''
  check(r.status === 200 && /form-action 'self' https:\/\/checkout\.stripe\.com;/.test(csp) && !/script-src/.test(csp), 'team page: 200, form-action self + Stripe only', csp)
  check(/<h1>L&#39;Atelier<\/h1>/.test(html) && /6\.00 \$/.test(html) && !/Bistrot/.test(html) && !/class="side"/.test(html), 'one team, its figures, no other team')
  check(/action="\/team\/atelier\/buy"/.test(html) && /<b>10\.00 \$<\/b><span>12\.00 CHF<\/span>/.test(html) && /<b>25\.00 \$<\/b><span>28\.00 CHF<\/span>/.test(html), 'packs: credit and price')
  check(!/Offrir du crédit/.test(html) && !/action="\/admin\//.test(html) && !/Page d'équipe/.test(html) && !/client Stripe/.test(html), 'nothing of the superadmin page')
  check(/action="\/team\/atelier\/model"/.test(html) && /<option value="deepseek" selected>/.test(html) && /via inceptron\/fp4/.test(html) && /Par défaut : rapide/.test(html), 'model: current, details, select')
  check(/ana@atelier\.example/.test(html) && /max@atelier\.example/.test(html), 'members listed')
  const t = tokenOf(html)

  // Buying.
  r = await post('/team/atelier/buy', ANA, { t: 'forged.token', pack: '10' })
  check(r.status === 302 && r.headers.get('location') === '/team/atelier?err=expired' && !Object.keys(sessions).length, 'forged token: nothing')
  r = await post('/team/bistrot/buy', ZOE, { t, pack: '10' })
  check(r.headers.get('location') === '/team/bistrot?err=expired' && !Object.keys(sessions).length, "another admin with ana's token: nothing")
  const tb = tokenOf(await (await get('/team/bistrot', BOSS)).text())
  r = await post('/team/atelier/buy', BOSS, { t: tb, pack: '10' })
  check(r.headers.get('location') === '/team/atelier?err=expired', "token of another team: nothing")
  r = await post('/team/atelier/buy', MAX, { t, pack: '10' })
  check(r.status === 403 && !Object.keys(sessions).length, 'member cannot buy')
  r = await post('/team/atelier/buy', ANA, { t, pack: '99' })
  check(r.headers.get('location') === '/team/atelier?err=pay', 'unknown pack: refused', r.headers.get('location'))
  r = await post('/team/atelier/buy', ANA, { t, pack: '10' })
  const loc = r.headers.get('location') || ''
  const sid = loc.match(/(cs_test_[0-9a-f]+)$/)?.[1]
  const s = sessions[sid] || { form: {} }
  check(r.status === 302 && loc.startsWith('https://checkout.stripe.com/c/pay/') && s.amount_total === 1200 && s.currency === 'chf' && s.metadata.team === 'atelier' && s.metadata.by === 'ana@atelier.example', 'pack 10: to Stripe, 12 CHF, team and buyer', loc)
  check(s.form.success_url === `${AUTH}/team/atelier?ok=back` && s.form.cancel_url === `${AUTH}/team/atelier?ok=back`, 'Stripe sends the payer back to the team page', s.form.success_url)
  html = await (await get('/team/atelier?ok=back', ANA)).text()
  check(/Retour de Stripe/.test(html) && /<td>10<\/td><td>ana@atelier\.example<\/td>/.test(html), 'back from Stripe: message, payment pending')
  sessions[sid].status = 'complete'; sessions[sid].payment_status = 'paid'
  r = await sendEvent(sid)
  check(r.ok, `Stripe event accepted (${r.status})`)
  html = await (await get('/team/atelier', ANA)).text()
  check(keys.ha.limit === 20 && /Payé<\/span><b>12\.00 CHF/.test(html) && /<span class="pill pos">achat<\/span> <b>\+10\.00 \$<\/b> · pack 10, 12\.00 CHF/.test(html) && /16\.00 \$/.test(html), `paid: limit 20 (${keys.ha.limit}), purchases, history, credit left`)

  // Model.
  r = await post('/team/atelier/model', MAX, { t, name: 'sonnet' })
  check(r.status === 403, 'member cannot change the model')
  r = await post('/team/atelier/model', ANA, { t, name: 'sonnet' })
  const preset = calls.filter((c) => c.startsWith('POST /presets/wagudesk-team-atelier/')).at(-1) || ''
  check(r.headers.get('location') === '/team/atelier?ok=model' && preset.includes('anthropic/claude-sonnet-5.5'), 'model changed: preset', preset)
  html = await (await get('/team/atelier?ok=model', ANA)).text()
  check(/Modèle changé/.test(html) && /<p class="mname">Claude Sonnet 5\.5<\/p>/.test(html) && /<b>sonnet<\/b><\/td><td class="hide-sm">ana@atelier\.example/.test(html), 'model: flash, panel, history by ana')
  r = await post('/team/atelier/model', ANA, { t, name: 'gpt-x' })
  check(r.headers.get('location') === '/team/atelier?err=llm', 'unknown model: refused')
  html = await (await get('/team/atelier?ok=%3Cscript%3E&err=%3Cb%3E', ANA)).text()
  check(!/<script>/.test(html) && !/<b><\/b>/.test(html), 'query text never shown')

  // wgd-llm's admin checkout itself.
  let d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/checkout`, { method: 'POST', headers: { 'x-wgd-admin-key': 'x'.repeat(64), 'Content-Type': 'application/json' }, body: JSON.stringify({ team: 'atelier', pack: '10', by: 'x', back: 'https://a/' }) })
  check(d.status === 403, `admin checkout, wrong key: 403 (${d.status})`)
  d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/checkout`, { method: 'POST', headers: { 'x-wgd-admin-key': ADMIN_KEY, 'Content-Type': 'application/json' }, body: JSON.stringify({ team: 'atelier', pack: '10', by: 'x', back: 'javascript:alert(1)' }) })
  check(d.status === 422, `admin checkout, back not https: 422 (${d.status})`)

  if (process.env.CHROMIUM && process.env.PUPPETEER && process.env.SHOTS) {
    const { default: puppeteer } = await import(process.env.PUPPETEER)
    const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
    for (const [name, scheme, width, path, who] of [['team-light', 'light', 1280, '/team/atelier?ok=back', ANA], ['team-dark', 'dark', 1280, '/team/atelier', ANA], ['team-phone', 'light', 390, '/team/atelier', ANA], ['team-home', 'light', 1280, '/', ANA], ['team-member', 'light', 1280, '/team/atelier', MAX]]) {
      const page = await browser.newPage()
      await page.setViewport({ width, height: 900, deviceScaleFactor: 1 })
      await page.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: scheme }])
      await page.setCookie({ name: 'wgd_sso', value: who.slice('wgd_sso='.length), url: AUTH })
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

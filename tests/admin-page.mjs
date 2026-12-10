// The superadmin page (wgd-auth /admin) with wgd-llm's admin API, end to end
// against a fake OpenRouter (in this script). Starts both binaries itself;
// the session cookie is signed here like wgd-auth does (token.rs).
// env: WGD_AUTH_BIN (default stack/auth/target/release/wgd-auth),
//      WGD_LLM_BIN (default stack/llm/target/release/wgd-llm),
//      CHROMIUM + PUPPETEER + SHOTS=<dir> (optional): screenshots, light and dark.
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

// ---------- fake OpenRouter: two keys ----------
const MK = 'mk-' + randomBytes(8).toString('hex')
const keys = {
  ha: { limit: 10, limit_reset: 'monthly', usage: 50, usage_monthly: 3.5 },
  hb: { limit: 10, limit_reset: 'monthly', usage: 9.8, usage_monthly: 9.8 },
}
const calls = []
const api = http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', () => {
    const send = (code, v) => { res.writeHead(code, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
    if (req.headers.authorization !== `Bearer ${MK}`) return send(401, { error: { message: 'no' } })
    const u = new URL(req.url, 'http://x')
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
const dir = mkdtempSync(join(tmpdir(), 'wgd-admin-'))
const ADMIN_KEY = randomBytes(32).toString('hex')
writeFileSync(join(dir, 'llm.json'), JSON.stringify({
  customers: {
    atelier: { key_sha256: sha('a'.repeat(64)), net: '172.30.1', hash: 'ha', monthly_usd: 10, name: "L'Atelier", chat_url: 'https://chat-atelier.example/' },
    bistrot: { key_sha256: sha('b'.repeat(64)), net: '172.30.2', hash: 'hb', monthly_usd: 10, name: 'Bistrot', chat_url: 'https://chat-bistrot.example/' },
  },
  models: [
    { name: 'deepseek', label: 'DeepSeek V4.1 Flash', model: 'deepseek/deepseek-v4.1-flash-1017' },
    { name: 'sonnet', label: 'Claude Sonnet 5.5', model: 'anthropic/claude-sonnet-5.5' },
  ],
  max_credit_usd: 50,
  packs: [{ name: '10', credit_usd: 10, price_chf: 12 }],
  superadmins: ['boss@wagudesk.example'],
}))
const llmPort = 19000 + Math.floor(Math.random() * 400)
const llm = spawn(process.env.WGD_LLM_BIN ?? 'stack/llm/target/release/wgd-llm', [], {
  env: { ...process.env, LLM_LISTEN: `127.0.0.1:${llmPort}`, LLM_CONFIG: join(dir, 'llm.json'), LLM_STATE_DIR: dir, OPENROUTER_URL: apiUrl, OPENROUTER_MANAGEMENT_KEY: MK, LLM_ADMIN_KEY: ADMIN_KEY, LLM_ADMIN_FROM: '127.0.0.1', RUST_LOG: 'warn' },
  stdio: ['ignore', 'inherit', 'inherit'],
})

// ---------- wgd-auth ----------
const AUTH_KEY = randomBytes(32)
writeFileSync(join(dir, 'users.json'), JSON.stringify({
  customers: {
    atelier: { name: "L'Atelier", origin: 'https://chat-atelier.example', users: [
      { email: 'ana@atelier.example', login: 'ana', role: 'admin', name: 'Ana Lopes', password_hash: '$2b$11$abcdefghijklmnopqrstuuJ2ZbYbJ0b8n7m6l5k4j3h2g1f0e9d8c' },
      { email: 'max@atelier.example', login: 'max', role: 'member', name: '', password_hash: '' },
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

// A wgd_sso cookie as wgd-auth signs it.
const sso = (e, n) => {
  const payload = b64u(JSON.stringify({ e, n, exp: Math.floor(Date.now() / 1000) + 3600 }))
  const tag = createHmac('sha256', AUTH_KEY).update(`sso.${payload}`).digest('base64url')
  return `wgd_sso=${payload}.${tag}`
}
const BOSS = sso('boss@wagudesk.example', 'Boss'), ANA = sso('ana@atelier.example', 'Ana Lopes')
const get = (path, cookie) => fetch(AUTH + path, { redirect: 'manual', headers: cookie ? { Cookie: cookie } : {} })
const post = (path, cookie, fields) => fetch(AUTH + path, { method: 'POST', redirect: 'manual', headers: { Cookie: cookie, 'Content-Type': 'application/x-www-form-urlencoded' }, body: new URLSearchParams(fields).toString() })
const tokenOf = (html) => html.match(/name="t" value="([^"]+)"/)?.[1]?.replace(/&amp;/g, '&')

try {
  let r = await get('/admin')
  check(r.status === 302 && r.headers.get('location') === '/login', `no session: to the sign-in (${r.status})`)
  r = await get('/admin', ANA)
  check(r.status === 403 && /réservée aux superadmins/.test(await r.text()), `team admin, not superadmin: 403 (${r.status})`)
  r = await post('/admin/credit', ANA, { t: 'x', team: 'atelier', usd: '10' })
  check(r.status === 403 && keys.ha.limit === 10, 'team admin cannot post either')

  r = await get('/', BOSS)
  check(/<a class="tl sa" href="\/admin">/.test(await r.text()), 'home: an "Administration" row for a superadmin')
  r = await get('/admin', BOSS)
  let html = await r.text()
  const csp = r.headers.get('content-security-policy') || ''
  check(r.status === 200 && /form-action 'self'/.test(csp) && !/script-src/.test(csp), 'admin page: 200, strict CSP', csp)
  check(/class="si on" href="\/admin\?team=atelier" aria-current="page"/.test(html) && /href="\/admin\?team=bistrot"/.test(html) && /<i class="dot low"[^>]*><\/i>0\.20 \$ restants/.test(html), 'left panel: both teams, first selected, credit at a glance')
  check(/<h1>L&#39;Atelier<\/h1>/.test(html) && /ana@atelier\.example/.test(html) && !/zoe@bistrot\.example/.test(html) && /href="https:\/\/chat-atelier\.example\/"/.test(html) && /href="https:\/\/atelier\.example\/"/.test(html), 'one team only: its members, chat and site links')
  check(/6\.50 \$/.test(html) && /50\.00 \$/.test(html) && /<option value="sonnet">Claude Sonnet 5\.5/.test(html) && /<option value="deepseek" selected>/.test(html) && /Ventes Stripe<b>0\.00 CHF/.test(html), 'figures (left 6.50, total spent 50), model select, totals', html.match(/<div class="stats">.*?<\/div><\/div>/s)?.[0])
  check(/<td><code>ana<\/code><\/td><td><span class="pill">admin<\/span><\/td><td class="hide-sm">oui<\/td>/.test(html) && /<td><code>max<\/code><\/td><td>membre<\/td><td class="hide-sm">—<\/td>/.test(html) && /2 · 1 admin · 1 avec mot de passe/.test(html), 'members: login, role, password set or not, counts')
  html = await (await get('/admin?team=bistrot', BOSS)).text()
  check(/<h1>Bistrot<\/h1>/.test(html) && /zoe@bistrot\.example/.test(html) && !/ana@atelier/.test(html) && /lv-low/.test(html), 'team picked in the panel')
  html = await (await get('/admin?team=%3Cnope%3E', BOSS)).text()
  check(/<h1>L&#39;Atelier<\/h1>/.test(html) && !/<nope>/.test(html), 'unknown team: the first one, nothing echoed')
  const t = tokenOf(html)

  r = await post('/admin/credit', BOSS, { t: 'forged.token', team: 'atelier', usd: '15' })
  check(r.status === 302 && /err=expired/.test(r.headers.get('location')) && keys.ha.limit === 10, 'forged form token: nothing, "expired"', r.headers.get('location'))
  r = await post('/admin/credit', BOSS, { t, team: 'atelier', usd: '500' })
  check(r.status === 302 && /err=amount/.test(r.headers.get('location')) && keys.ha.limit === 10, 'more than max: "amount"', r.headers.get('location'))
  r = await post('/admin/credit', BOSS, { t, team: 'atelier', usd: 'abc' })
  check(/err=amount/.test(r.headers.get('location')), 'not a number: "amount"')
  r = await post('/admin/credit', BOSS, { t, team: 'atelier', usd: '10' })
  check(r.status === 302 && r.headers.get('location') === '/admin?team=atelier&ok=credit' && keys.ha.limit === 20, `quick button (+10): limit 20 (${keys.ha.limit})`, r.headers.get('location'))
  r = await post('/admin/credit', BOSS, { t, team: 'atelier', usd: '5' })
  check(keys.ha.limit === 25, `second gift (+5): limit 25 (${keys.ha.limit})`)
  html = await (await get('/admin?team=atelier&ok=credit', BOSS)).text()
  check(/Crédit offert\./.test(html) && /<span class="pill">offert<\/span> <b>\+5\.00 \$<\/b><\/td><td class="hide-sm">boss@wagudesk\.example/.test(html) && /21\.50 \$/.test(html) && /Crédit offert<\/span><b>15\.00 \$/.test(html), 'flash, history rows, new figures, total given')
  html = await (await get('/admin?ok=%3Cscript%3E&err=%3Cb%3Ex', BOSS)).text()
  check(!/<script>/.test(html) && !/<b>x/.test(html), 'query text never shown')

  r = await post('/admin/model', BOSS, { t, team: 'bistrot', name: 'sonnet' })
  const preset = calls.filter((c) => c.startsWith('POST /presets/wagudesk-team-bistrot/')).at(-1) || ''
  check(r.headers.get('location') === '/admin?team=bistrot&ok=model' && preset.includes('anthropic/claude-sonnet-5.5'), "model changed: bistrot's preset", preset)
  html = await (await get('/admin?team=bistrot', BOSS)).text()
  check(/<p class="mname">Claude Sonnet 5\.5<\/p>/.test(html) && /<span class="pill grey">modèle<\/span> → <b>sonnet<\/b>/.test(html), 'model panel and history follow')
  r = await post('/admin/model', BOSS, { t, team: 'bistrot', name: 'gpt-x' })
  check(/err=llm/.test(r.headers.get('location')), 'unknown model: refused')

  // wgd-llm's admin API itself.
  let d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/teams`, { headers: { 'x-wgd-admin-key': 'x'.repeat(64) } })
  check(d.status === 403, `wgd-llm admin API, wrong key: 403 (${d.status})`)
  d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/teams`)
  check(d.status === 403, `wgd-llm admin API, no key: 403 (${d.status})`)
  d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/credit`, { method: 'POST', headers: { 'x-wgd-admin-key': ADMIN_KEY, 'Content-Type': 'application/json' }, body: JSON.stringify({ team: 'nope', usd: 5, by: 'x' }) })
  check(d.status === 404, `unknown team: 404 (${d.status})`)

  // Screenshots (light, dark, phone) to look at.
  if (process.env.CHROMIUM && process.env.PUPPETEER && process.env.SHOTS) {
    const { default: puppeteer } = await import(process.env.PUPPETEER)
    const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
    for (const [name, scheme, width, path] of [['admin-light', 'light', 1280, '/admin?team=atelier&ok=credit'], ['admin-dark', 'dark', 1280, '/admin?team=bistrot'], ['admin-phone', 'light', 390, '/admin?team=atelier'], ['home', 'light', 1280, '/']]) {
      const page = await browser.newPage()
      await page.setViewport({ width, height: 900, deviceScaleFactor: 1 })
      await page.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: scheme }])
      await page.setCookie({ name: 'wgd_sso', value: BOSS.slice('wgd_sso='.length), url: AUTH })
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

// The superadmin page (wgd-auth /admin, its API /api/admin) with wgd-llm's admin API, end to end
// against a fake OpenRouter (in this script). Starts both binaries itself;
// the session cookie is signed here like wgd-auth does (token.rs).
// env: WGD_AUTH_BIN (default target/debug/wgd-auth; the pages:
//      ui/auth/build, `bun run build:auth` in ui/),
//      WGD_LLM_BIN (default target/debug/wgd-llm),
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
const llm = spawn(process.env.WGD_LLM_BIN ?? 'target/debug/wgd-llm', [], {
  env: { ...process.env, LLM_LISTEN: `127.0.0.1:${llmPort}`, LLM_CONFIG: join(dir, 'llm.json'), LLM_STATE_DIR: dir, OPENROUTER_URL: apiUrl, OPENROUTER_MANAGEMENT_KEY: MK, LLM_ADMIN_KEY: ADMIN_KEY, LLM_ADMIN_FROM: '127.0.0.1', RUST_LOG: 'warn' },
  stdio: ['ignore', 'inherit', 'inherit'],
})

// ---------- a fake wgd-cp: the teams' settings (tests/fake-cp.mjs) ----------
const cp = await startFakeCp({ teams: { atelier: { admins: ['ana@atelier.example'], allowed: false }, bistrot: { admins: ['zoe@bistrot.example'], allowed: false } }, superadmins: ['boss@wagudesk.example'] })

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
const auth = spawn(process.env.WGD_AUTH_BIN ?? 'target/debug/wgd-auth', [], {
  env: {
    ...process.env, AUTH_LISTEN: `127.0.0.1:${authPort}`, AUTH_PUBLIC_URL: AUTH, AUTH_KEY: AUTH_KEY.toString('hex'),
    AUTH_PROVIDERS: Buffer.from(JSON.stringify([{ id: 'test', name: 'Test', issuer: 'http://127.0.0.1:9', client_id: 'x', client_secret: 'y' }])).toString('base64'),
    AUTH_UI_DIR: 'ui/auth/build', AUTH_USERS_FILE: join(dir, 'users.json'), LLM_URL: `http://127.0.0.1:${llmPort}`, LLM_ADMIN_KEY: ADMIN_KEY, CP_URL: cp.url, CP_KEY: cp.key, RUST_LOG: 'warn',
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
const getJ = async (path, cookie) => { const r = await get(path, cookie); return { status: r.status, v: await r.json().catch(() => null) } }
const act = async (path, cookie, token, body) => {
  const r = await fetch(AUTH + path, { method: 'POST', headers: { Cookie: cookie, 'Content-Type': 'application/json', 'X-Wgd-Token': token ?? '' }, body: JSON.stringify(body) })
  return { status: r.status, v: await r.json().catch(() => null) }
}

try {
  let r = await get('/admin')
  check(r.status === 302 && r.headers.get('location') === '/login', `no session: to the sign-in (${r.status})`)
  let j = await getJ('/api/admin', ANA)
  check(j.status === 403 && j.v?.error === 'superadmin', `team admin, not superadmin: 403 (${j.status})`)
  j = await act('/api/admin/credit', ANA, 'x', { team: 'atelier', usd: 10 })
  check(j.status === 403 && keys.ha.limit === 10, 'team admin cannot post either')

  j = await getJ('/api/me', BOSS)
  check(j.v?.superadmin === true && j.v.count === 2, 'home: superadmin, every team')
  j = await getJ('/api/me', ANA)
  check(j.v?.superadmin === false, 'home: a team admin is not')
  // #35: how many teams wagudesk has: superadmins only.
  check(j.status === 200 && !('count' in j.v), 'i35: home of a team admin: no total of teams', JSON.stringify(j.v))
  r = await get('/admin', BOSS)
  check(r.status === 200 && /frame-ancestors 'none'/.test(r.headers.get('content-security-policy') || '') && /<meta http-equiv="content-security-policy"/.test(await r.text()), 'admin page: the shell, CSP')

  j = await getJ('/api/admin', BOSS)
  let d = j.v
  const at = d.teams.find((t) => t.id === 'atelier'), bi = d.teams.find((t) => t.id === 'bistrot')
  check(j.status === 200 && d.teams.length === 2 && d.team?.id === 'atelier' && bi?.remaining === 0.2 && at.members === 2, 'left panel: both teams, first selected, credit at a glance', JSON.stringify(d.teams))
  check(d.team.name === "L'Atelier" && d.team.members.some((m) => m.email === 'ana@atelier.example') && !JSON.stringify(d.team).includes('zoe@bistrot') && d.team.chat === 'https://chat-atelier.example/' && d.team.site === 'https://atelier.example/', 'one team only: its members, chat and site links')
  const lt = () => d.team.llm?.team ?? {}
  check(lt().remaining === 6.5 && lt().used_total === 50 && d.team.llm.models.some((m) => m.name === 'sonnet') && lt().model?.name === 'deepseek', 'figures (left 6.50, total spent 50), models', JSON.stringify(lt()).slice(0, 300))
  const ana = d.team.members.find((m) => m.login === 'ana'), max = d.team.members.find((m) => m.login === 'max')
  check(ana?.role === 'admin' && ana.password === true && max?.role === 'member' && max.password === false && !JSON.stringify(d).includes('$2'), 'members: login, role, password set or not, no hash')
  d = (await getJ('/api/admin?team=bistrot', BOSS)).v
  check(d.team?.name === 'Bistrot' && d.team.members.some((m) => m.email === 'zoe@bistrot.example') && !JSON.stringify(d.team).includes('ana@atelier'), 'team picked in the panel')
  d = (await getJ('/api/admin?team=%3Cnope%3E', BOSS)).v
  check(d.team?.id === 'atelier', 'unknown team: the first one')
  const t = d.token

  j = await act('/api/admin/credit', BOSS, 'forged.token', { team: 'atelier', usd: 15 })
  check(j.status === 403 && j.v?.error === 'expired' && keys.ha.limit === 10, 'forged token: nothing, "expired"')
  j = await act('/api/admin/credit', BOSS, d.team.token, { team: 'atelier', usd: 15 })
  check(j.v?.error === 'expired' && keys.ha.limit === 10, "a team page's token: not the superadmin's")
  j = await act('/api/admin/credit', BOSS, t, { team: 'atelier', usd: 500 })
  check(j.v?.error === 'amount' && keys.ha.limit === 10, 'more than max: "amount"', JSON.stringify(j))
  j = await act('/api/admin/credit', BOSS, t, { team: 'atelier', usd: 'abc' })
  check(j.v?.error === 'amount', 'not a number: "amount"')
  j = await act('/api/admin/credit', BOSS, t, { team: 'nope', usd: 5 })
  check(j.status === 404, 'unknown team: 404')
  j = await act('/api/admin/credit', BOSS, t, { team: 'atelier', usd: 10 })
  check(j.status === 200 && keys.ha.limit === 20, `quick button (+10): limit 20 (${keys.ha.limit})`)
  j = await act('/api/admin/credit', BOSS, t, { team: 'atelier', usd: '5' })
  check(keys.ha.limit === 25, `second gift (+5, typed): limit 25 (${keys.ha.limit})`)
  d = (await getJ('/api/admin?team=atelier', BOSS)).v
  check(lt().history?.some((h) => h.credit_usd === 5 && h.paid_chf == null && h.by === 'boss@wagudesk.example') && lt().remaining === 21.5 && lt().given_usd_total === 15, 'history rows, new figures, total given', JSON.stringify(lt()).slice(0, 400))

  j = await act('/api/admin/model', BOSS, t, { team: 'bistrot', name: 'sonnet' })
  const preset = calls.filter((c) => c.startsWith('POST /presets/wagudesk-team-bistrot/')).at(-1) || ''
  check(j.status === 200 && preset.includes('anthropic/claude-sonnet-5.5'), "model changed: bistrot's preset", preset)
  d = (await getJ('/api/admin?team=bistrot', BOSS)).v
  check(lt().model?.label === 'Claude Sonnet 5.5' && lt().history?.some((h) => h.model === 'sonnet'), 'model panel and history follow')
  j = await act('/api/admin/model', BOSS, t, { team: 'bistrot', name: 'gpt-x' })
  check(j.v?.error === 'llm', 'unknown model: refused')

  // wgd-llm's admin API itself.
  d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/teams`, { headers: { 'x-wgd-admin-key': 'x'.repeat(64) } })
  check(d.status === 403, `wgd-llm admin API, wrong key: 403 (${d.status})`)
  d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/teams`)
  check(d.status === 403, `wgd-llm admin API, no key: 403 (${d.status})`)
  d = await fetch(`http://127.0.0.1:${llmPort}/v1/admin/credit`, { method: 'POST', headers: { 'x-wgd-admin-key': ADMIN_KEY, 'Content-Type': 'application/json' }, body: JSON.stringify({ team: 'nope', usd: 5, by: 'x' }) })
  check(d.status === 404, `unknown team: 404 (${d.status})`)

  // « BYOK autorisé » (customer.toml [llm] byok) in « Réglages de l'équipe », through wgd-cp (tests/fake-cp.mjs).
  d = (await getJ('/api/admin?team=atelier', BOSS)).v
  check(d.team?.cp?.ai?.allowed === false && d.team.cp.superadmin === true, 'byok: the team\'s setting from wgd-cp (not allowed)', JSON.stringify(d.team?.cp?.ai).slice(0, 200))
  j = await act('/api/admin/settings', ANA, d.token, { team: 'atelier', byok: true })
  check(j.status === 403 && !cp.calls.some((c) => c.path === '/v1/teams/atelier/settings'), 'byok: a team admin may not turn it on')
  j = await act('/api/admin/settings', BOSS, d.token, { team: 'atelier', byok: true })
  const sb = cp.calls.filter((c) => c.path === '/v1/teams/atelier/settings').at(-1)?.body ?? {}
  check(j.status === 202 && sb.byok === true && sb.by === 'boss@wagudesk.example' && cp.ai('atelier').allowed === true, 'byok: turned on by the superadmin, passed to wgd-cp', JSON.stringify(sb))
  j = await act('/api/admin/settings', BOSS, d.token, { team: 'atelier', byok: false })
  check(j.status === 202 && cp.calls.filter((c) => c.path === '/v1/teams/atelier/settings').at(-1)?.body?.byok === false && cp.ai('atelier').allowed === false, 'byok: turned off again')
  if (process.env.CHROMIUM && process.env.PUPPETEER) {
    const { default: puppeteer } = await import(process.env.PUPPETEER)
    const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
    try {
      const page = await (await browser.createBrowserContext()).newPage()
      page.on('dialog', (dl) => dl.accept())
      page.on('pageerror', (e) => check(false, 'browser: no error in the page', e.message))
      await page.setViewport({ width: 390, height: 900, deviceScaleFactor: 1 })
      await page.setCookie({ name: 'wgd_sso', value: BOSS.slice('wgd_sso='.length), url: AUTH })
      await page.goto(AUTH + '/admin?team=atelier', { waitUntil: 'networkidle0' })
      const label = await page.$eval('#reglages input[name=byok]', (x) => x.closest('label').textContent).catch(() => '')
      check(/BYOK autorisé/.test(label) && !(await page.$eval('#reglages input[name=byok]', (x) => x.checked)), 'browser: « BYOK autorisé » in the team\'s settings, unchecked', label)
      check(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1), 'browser 390: no horizontal scroll')
      const n0 = cp.calls.length
      await page.click('#reglages input[name=byok]')
      await page.click('#reglages form.settings > button[type=submit]')
      for (let i = 0; i < 50 && !cp.calls.slice(n0).some((c) => c.path === '/v1/teams/atelier/settings'); i++) await sleep(100)
      const s = cp.calls.slice(n0).find((c) => c.path === '/v1/teams/atelier/settings')?.body ?? {}
      check(s.byok === true && !('name' in s) && !('modules' in s), 'browser: the box checked and saved: only byok sent', JSON.stringify(s))
      if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, 'admin-byok-phone.png'), fullPage: true })
    } finally {
      await browser.close()
    }
  }

  // Screenshots (light, dark, phone) to look at.
  if (process.env.CHROMIUM && process.env.PUPPETEER && process.env.SHOTS) {
    const { default: puppeteer } = await import(process.env.PUPPETEER)
    const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
    for (const [name, scheme, width, path] of [['admin', 'dark', 1280, '/admin?team=atelier'], ['admin-bistrot', 'dark', 1280, '/admin?team=bistrot'], ['admin-phone', 'dark', 390, '/admin?team=atelier'], ['home', 'dark', 1280, '/']]) {
      const page = await (await browser.createBrowserContext()).newPage()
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
  auth.kill(); llm.kill(); api.close(); cp.close()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

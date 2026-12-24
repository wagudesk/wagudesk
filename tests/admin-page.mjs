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

// ---------- fake wgd-cp: a team's operations, state, backups, delete (cp/src/serve_ops.rs) ----------
const CP_KEY = randomBytes(32).toString('hex')
const cpCalls = []
let cpTask = 0
const cpSrv = http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', () => {
    const send = (code, v) => { res.writeHead(code, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
    if (req.headers['x-wgd-cp-key'] !== CP_KEY) return send(401, { error: 'bad key' })
    const u = new URL(req.url, 'http://x')
    const m = u.pathname.match(/^\/v1\/teams\/([^/]+)(\/.*)?$/)
    if (!m) return send(404, { error: 'not found' })
    const [, id, rest = ''] = m
    cpCalls.push(`${req.method} ${u.pathname}${u.search} ${body}`)
    if (req.method === 'GET' && rest === '') return send(200, { team: id, name: id, members: [], history: [], task: null, secrets: [], modules: {}, sites: [], github: { repo: `wagudesk/ws-${id}` }, github_app: { on: false }, superadmin: true })
    if (req.method === 'GET' && rest === '/state') return send(200, { team: id, deployed: true, deployed_at: 1766800000, health: 'ready', images: { agent: 'wagudesk/agent:abc' },
      containers: [{ service: 'agent', state: 'running', status: 'Up 2 hours', image: 'wagudesk/agent:abc' }, { service: 'postgres', state: 'exited', status: 'Exited (0)', image: 'pgvector/pgvector:pg17' }],
      ai: { kind: 'managed', key: { name: `wagudesk ${id}`, limit: 10, remaining: 7.5, used_month: 2.5, used_total: 12, disabled: false } } })
    if (req.method === 'GET' && rest === '/backups') return send(200, { backups: [{ name: '20261223T033000Z.tar.zst.age', when: '2026-12-23 03:30:00 UTC', bytes: 2097152, size: '2.0 MiB' }] })
    const b = JSON.parse(body || '{}')
    if (req.method === 'POST' && /^\/(ops\/[a-z-]+|backups\/run|backups\/restore|delete)$/.test(rest)) {
      if ((rest === '/delete' || rest === '/backups/restore') && b.confirm !== id) return send(422, { error: `confirmation: type the team's id (${id}) to go on` })
      return send(202, { task: ++cpTask })
    }
    send(404, { error: 'not found' })
  })
})
await new Promise((r) => cpSrv.listen(0, '127.0.0.1', r))
const cpUrl = `http://127.0.0.1:${cpSrv.address().port}`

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
    AUTH_UI_DIR: 'ui/auth/build', AUTH_USERS_FILE: join(dir, 'users.json'), LLM_URL: `http://127.0.0.1:${llmPort}`, LLM_ADMIN_KEY: ADMIN_KEY, CP_URL: cpUrl, CP_KEY: CP_KEY, RUST_LOG: 'warn',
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

  // A team's operations, state, backups, delete (api_ops.rs → wgd-cp), superadmins only.
  const BOSS_E = 'boss@wagudesk.example'
  let n0 = cpCalls.length
  j = await getJ('/api/ops/atelier/state', BOSS)
  check(j.status === 200 && j.v.containers?.length === 2 && j.v.ai?.key?.remaining === 7.5 && cpCalls.at(-1).startsWith(`GET /v1/teams/atelier/state?by=${encodeURIComponent(BOSS_E)}`), 'ops: the state from wgd-cp (by the superadmin)', JSON.stringify([j, cpCalls.at(-1)]))
  j = await getJ('/api/ops/atelier/backups', BOSS)
  check(j.status === 200 && j.v.backups?.[0]?.size === '2.0 MiB', 'ops: the backups from wgd-cp')
  n0 = cpCalls.length
  j = await getJ('/api/ops/atelier/state', ANA)
  const anaTeam = (await getJ('/api/team/atelier', ANA)).v
  const anaCalls = cpCalls.length
  let o = await act('/api/team/atelier/ops/run/deploy', ANA, anaTeam.token, {})
  const o2 = await act('/api/team/atelier/ops/delete', ANA, anaTeam.token, { confirm: 'atelier' })
  check(j.status === 403 && j.v?.error === 'superadmin' && o.status === 403 && o.v?.error === 'superadmin' && o2.status === 403 && cpCalls.length === anaCalls && !cpCalls.slice(n0).some((c) => /state|ops|delete/.test(c)),
    "ops: a team's own admin (not superadmin): refused, wgd-cp never asked", JSON.stringify([j, o, o2, cpCalls.slice(n0)]))
  j = await getJ('/api/ops/nope/state', BOSS)
  check(j.status === 404, 'ops: an unknown team, 404')
  d = (await getJ('/api/admin?team=atelier', BOSS)).v
  const tt = d.team.token
  o = await act('/api/team/atelier/ops/run/deploy', BOSS, tt, {})
  check(o.status === 202 && o.v.task > 0 && cpCalls.at(-1) === `POST /v1/teams/atelier/ops/deploy {"by":"${BOSS_E}"}`, 'ops: « Redéployer », a task of wgd-cp', JSON.stringify([o, cpCalls.at(-1)]))
  o = await act('/api/team/atelier/ops/backup', BOSS, tt, {})
  check(o.status === 202 && cpCalls.at(-1).startsWith('POST /v1/teams/atelier/backups/run'), 'ops: « Sauvegarder maintenant »')
  o = await act('/api/team/atelier/ops/restore', BOSS, tt, { backup: '20261223T033000Z.tar.zst.age', confirm: 'atelier' })
  check(o.status === 202 && JSON.parse(cpCalls.at(-1).split(' ').slice(2).join(' ')).backup === '20261223T033000Z.tar.zst.age', 'ops: a restore, the backup and the typed id passed', cpCalls.at(-1))
  o = await act('/api/team/atelier/ops/delete', BOSS, tt, { confirm: 'atelie' })
  check(o.status === 422 && o.v?.error === 'confirm', 'ops: delete, the id mistyped: "confirm"', JSON.stringify(o))
  o = await act('/api/team/atelier/ops/delete', BOSS, d.token, { confirm: 'atelier' })
  check(o.status === 403 && o.v?.error === 'expired', "ops: the admin token is not the team's: refused")
  o = await act('/api/team/atelier/ops/zap', BOSS, tt, {})
  check(o.status === 404, 'ops: an unknown action, 404')

  // The sections on the page (a browser): « Opérations », « Sauvegardes », « Zone dangereuse ».
  if (process.env.CHROMIUM && process.env.PUPPETEER) {
    const { default: puppeteer } = await import(process.env.PUPPETEER)
    const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
    for (const width of [1280, 390]) {
      const page = await (await browser.createBrowserContext()).newPage()
      page.on('dialog', (dl) => dl.accept())
      await page.setViewport({ width, height: 900, deviceScaleFactor: 1 })
      await page.setCookie({ name: 'wgd_sso', value: BOSS.slice('wgd_sso='.length), url: AUTH })
      await page.goto(AUTH + '/admin?team=atelier', { waitUntil: 'networkidle0' })
      const seen = await page.evaluate(() => ({
        ops: document.querySelector('#operations')?.textContent ?? '', bk: document.querySelector('#sauvegardes')?.textContent ?? '', danger: document.querySelector('#danger')?.textContent ?? '',
        wide: document.documentElement.scrollWidth,
      }))
      check(/Redéployer/.test(seen.ops) && /Reconstruire les sites/.test(seen.ops) && /1 \/ 2/.test(seen.ops) && /7\.50 \$ restants/.test(seen.ops) && /répond/.test(seen.ops) && /2026-12-23 03:30:00 UTC/.test(seen.bk) && /Zone dangereuse/.test(seen.danger) && seen.wide <= width,
        `page (${width} px): the sections (state, AI key, buttons, backups, danger zone), nothing wider than the screen`, JSON.stringify(seen).slice(0, 900))
      if (width === 390) {
        const click = (sel, t) => page.evaluate((s, x) => { const b = [...document.querySelectorAll(`${s} button`)].find((e) => e.textContent.trim() === x); b?.click(); return !!b }, sel, t)
        await click('#danger', "Supprimer l'équipe…")
        await sleep(200)
        const off = await page.$eval('#danger form button[type=submit]', (b) => b.disabled)
        await page.type('#danger input[name=confirm]', 'atelier')
        const on = await page.$eval('#danger form button[type=submit]', (b) => !b.disabled)
        const n1 = cpCalls.length
        await page.click('#danger form button[type=submit]')
        await sleep(600)
        check(off && on && cpCalls.slice(n1).some((c) => c.startsWith('POST /v1/teams/atelier/delete') && c.includes('"confirm":"atelier"')), 'page: delete waits for the id typed, then asks wgd-cp (after a last confirmation)', JSON.stringify([off, on, cpCalls.slice(n1)]))
        await click('#sauvegardes', 'Restaurer')
        await sleep(200)
        const roff = await page.$eval('#sauvegardes form button[type=submit]', (b) => b.disabled)
        const n2 = cpCalls.length
        await click('#operations', 'Redéployer')
        await sleep(600)
        check(roff && cpCalls.slice(n2).some((c) => c.startsWith('POST /v1/teams/atelier/ops/deploy')), 'page: restore waits for the id typed; « Redéployer » (confirmed) starts the task', JSON.stringify([roff, cpCalls.slice(n2)]))
        if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, 'admin-ops-phone.png'), fullPage: true })
      }
    }
    await browser.close()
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
  auth.kill(); llm.kill(); api.close(); cpSrv.close()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

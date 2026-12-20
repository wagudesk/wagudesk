// Sign-out is final (issue #34, stack/auth/src/revoked.rs), end to end on
// wgd-auth alone: a real sign-in through the fake OpenID provider
// (tests/fake-oidc.mjs), the chat's hand-off and `/verify` as the gateway
// calls them (X-Wgd-Customer), then the sign-out, and a restart. Starts
// both itself; no browser, no Docker.
// env: WGD_AUTH_BIN (default target/debug/wgd-auth; the pages:
//      ui/auth/build, `npm run build:auth` in ui/).
import { spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 900)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const dir = mkdtempSync(join(tmpdir(), 'wgd-logout-'))
const state = join(dir, 'state')
const port = 21000 + Math.floor(Math.random() * 400), idpPort = port + 400
const AUTH = `http://127.0.0.1:${port}`, IDP = `http://127.0.0.1:${idpPort}`
const CHAT = 'https://chat-atelier.example'
const SECRET = randomBytes(12).toString('hex'), randomKey = randomBytes(32).toString('hex')
writeFileSync(join(dir, 'users.json'), JSON.stringify({
  customers: { atelier: { name: "L'Atelier", origin: CHAT, users: [{ email: 'ana@atelier.example', login: 'ana', role: 'admin', name: 'Ana', password_hash: '' }] } },
  superadmins: [],
}))
mkdirSync(state)

const idp = spawn(process.execPath, ['tests/fake-oidc.mjs'], { env: { ...process.env, ISSUER: IDP, CLIENT_ID: 'wgd-test', CLIENT_SECRET: SECRET, PORT: String(idpPort) }, stdio: ['ignore', 'ignore', 'inherit'] })
let auth
const startAuth = async () => {
  auth = spawn(process.env.WGD_AUTH_BIN ?? 'target/debug/wgd-auth', [], {
    env: {
      ...process.env, AUTH_LISTEN: `127.0.0.1:${port}`, AUTH_PUBLIC_URL: AUTH, AUTH_KEY: randomKey,
      AUTH_PROVIDERS: Buffer.from(JSON.stringify([{ id: 'test', name: 'Test', issuer: IDP, client_id: 'wgd-test', client_secret: SECRET }])).toString('base64'),
      AUTH_UI_DIR: 'ui/auth/build', AUTH_USERS_FILE: join(dir, 'users.json'), AUTH_STATE_DIR: state, RUST_LOG: 'warn',
    },
    stdio: ['ignore', 'inherit', 'inherit'],
  })
  for (let i = 0; i < 100; i++) { try { if ((await fetch(`${AUTH}/health`)).ok) return } catch {} await sleep(100) }
  throw new Error('wgd-auth did not start')
}

const get = (url, headers = {}) => fetch(url, { redirect: 'manual', headers })
const setCookie = (r, name) => (r.headers.getSetCookie?.() ?? []).map((c) => c.split(';')[0]).find((c) => c.startsWith(`${name}=`) && c.length > name.length + 1)
const GW = { 'X-Wgd-Customer': 'atelier' }
// As the gateway asks for a script's request (Accept: JSON: 401 when refused).
const verify = (session) => get(`${AUTH}/verify`, { ...GW, Cookie: session, Accept: 'application/json' })

/** A sign-in by the fake provider, then the chat's hand-off: both cookies. */
async function signIn(email) {
  let r = await get(`${AUTH}/start/test?rd=${encodeURIComponent(`${CHAT}/`)}`)
  const oidc = setCookie(r, 'wgd_oidc')
  const az = new URL(r.headers.get('location'))
  r = await fetch(`${IDP}/approve`, {
    method: 'POST', redirect: 'manual', headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
    body: new URLSearchParams({ redirect_uri: az.searchParams.get('redirect_uri'), state: az.searchParams.get('state'), code_challenge: az.searchParams.get('code_challenge'), email, verified: 'on' }),
  })
  r = await get(r.headers.get('location'), { Cookie: oidc })
  const sso = setCookie(r, 'wgd_sso')
  r = await get(`${AUTH}${r.headers.get('location')}`, { Cookie: sso })
  const cb = new URL(r.headers.get('location'))
  r = await get(`${AUTH}${cb.pathname}${cb.search}`, GW)
  return { sso, session: setCookie(r, 'wgd_session') }
}

try {
  await startAuth()
  const a = await signIn('ana@atelier.example')
  const b = await signIn('ana@atelier.example') // another browser, same second
  check(!!a.sso && !!a.session && !!b.session && a.session !== b.session && a.sso !== b.sso, 'two sign-ins: two different pairs of cookies', JSON.stringify([a, b]).slice(0, 300))
  let r = await verify(a.session)
  check(r.status === 200 && r.headers.get('x-wgd-user') === 'ana', `signed in: /verify 200 as ana (${r.status})`)
  check((await get(`${AUTH}/api/me`, { Cookie: a.sso })).status === 200, 'signed in: the sign-in knows her')

  // --- « Se déconnecter » in the chat: /__wgd/auth/logout, then /logout
  r = await get(`${AUTH}/__wgd/auth/logout`, { ...GW, Cookie: a.session })
  const to = r.headers.get('location') || ''
  check(r.status === 302 && to.startsWith(`${AUTH}/logout?rd=`) && (r.headers.getSetCookie?.() ?? []).some((c) => /^wgd_session=;.*Max-Age=0/.test(c)), 'chat sign-out: cookie cleared, on to the sign-in\'s', `${r.status} ${to}`)
  r = await get(to, { Cookie: a.sso })
  check(r.status === 200 && (r.headers.getSetCookie?.() ?? []).some((c) => /^wgd_sso=;.*Max-Age=0/.test(c)), "the sign-in's sign-out: its cookie cleared", r.status)

  // --- a copy of the old cookies no longer works
  r = await verify(a.session)
  check(r.status === 401 && !r.headers.get('x-wgd-user'), `old chat cookie after sign-out: /verify 401 (${r.status})`)
  r = await get(`${AUTH}/verify`, { ...GW, Cookie: a.session, Accept: 'text/html' })
  check(r.status === 302 && (r.headers.get('location') || '').startsWith(`${AUTH}/login?rd=`), 'old chat cookie, a page load: to the sign-in', `${r.status} ${r.headers.get('location')}`)
  check((await get(`${AUTH}/api/me`, { Cookie: a.sso })).status === 401, 'old sign-in cookie: /api/me 401')
  r = await get(`${AUTH}/go?rd=${encodeURIComponent(`${CHAT}/`)}`, { Cookie: a.sso })
  check(r.status === 302 && (r.headers.get('location') || '').startsWith('/login'), 'old sign-in cookie: /go asks to sign in, no ticket', r.headers.get('location'))
  r = await get(`${AUTH}/`, { Cookie: a.sso })
  check(r.status === 302 && r.headers.get('location') === '/login', 'old sign-in cookie: home to the sign-in', r.headers.get('location'))
  // The other browser stays signed in.
  check((await verify(b.session)).status === 200 && (await get(`${AUTH}/api/me`, { Cookie: b.sso })).status === 200, 'the other sign-in (another browser) still works')

  // --- kept across a restart; only fingerprints on disk
  const file = join(state, 'revoked.json')
  const kept = existsSync(file) ? readFileSync(file, 'utf8') : ''
  const entries = kept ? Object.entries(JSON.parse(kept)) : []
  check(entries.length === 2 && entries.every(([k, exp]) => /^[0-9a-f]{64}$/.test(k) && exp > Date.now() / 1000) && !kept.includes('ana') && !kept.includes(a.session.split('=')[1].split('.')[0]),
    'revoked.json: two fingerprints with their expiry, no email, no cookie', kept)
  auth.kill(); await sleep(300)
  await startAuth()
  check((await verify(a.session)).status === 401 && (await get(`${AUTH}/api/me`, { Cookie: a.sso })).status === 401, 'after a restart of wgd-auth: the old cookies still refused')
  check((await verify(b.session)).status === 200, 'after a restart: the other session still works')

  // --- signing in again after a sign-out works
  const c = await signIn('ana@atelier.example')
  check((await verify(c.session)).status === 200, 'signed in again: a new session works')
  // A sign-out without a cookie: nothing to revoke, still a sign-out.
  r = await get(`${AUTH}/__wgd/auth/logout`, GW)
  check(r.status === 302, `sign-out without a cookie: ${r.status}`)
} catch (e) {
  check(false, 'exception', e.stack)
} finally {
  auth?.kill(); idp.kill()
  rmSync(dir, { recursive: true, force: true })
}
console.log(`\n${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

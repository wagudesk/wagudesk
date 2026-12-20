// The team password's failure count (issue #53), end to end on wgd-auth
// alone: one count per account, whether its login or its email is typed;
// a name no account has is refused after as many failures. No browser, no
// Docker, no provider reached (the password form only).
// env: WGD_AUTH_BIN (default target/debug/wgd-auth).
import { spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 900)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

const dir = mkdtempSync(join(tmpdir(), 'wgd-password-'))
const port = 21500 + Math.floor(Math.random() * 400)
const AUTH = `http://127.0.0.1:${port}`
const CHAT = 'https://chat-atelier.example'
// bcrypt (cost 4) of "le-bon-mot-de-passe".
const HASH = '$2b$04$kQP0vit4q/MPSp4Rm75LyOt4F2WBUSgLpboPAtp7d4C2aHoJYXyZK'
writeFileSync(join(dir, 'users.json'), JSON.stringify({
  customers: { atelier: { name: "L'Atelier", origin: CHAT, users: [
    { email: 'ana@atelier.example', login: 'ana', role: 'admin', name: 'Ana', password_hash: HASH },
    { email: 'max@atelier.example', login: 'max', role: 'member', name: 'Max', password_hash: HASH },
  ] } },
  superadmins: [],
}))
mkdirSync(join(dir, 'state'))

const auth = spawn(process.env.WGD_AUTH_BIN ?? 'target/debug/wgd-auth', [], {
  env: {
    ...process.env, AUTH_LISTEN: `127.0.0.1:${port}`, AUTH_PUBLIC_URL: AUTH, AUTH_KEY: randomBytes(32).toString('hex'),
    AUTH_PROVIDERS: Buffer.from(JSON.stringify([{ id: 'test', name: 'Test', issuer: 'http://127.0.0.1:9/', client_id: 'x', client_secret: 'y' }])).toString('base64'),
    AUTH_UI_DIR: 'ui/auth/build', AUTH_USERS_FILE: join(dir, 'users.json'), AUTH_STATE_DIR: join(dir, 'state'), RUST_LOG: 'warn',
  },
  stdio: ['ignore', 'inherit', 'inherit'],
})

try {
  let up = false
  for (let i = 0; i < 100 && !up; i++) { try { up = (await fetch(`${AUTH}/health`)).ok } catch {} if (!up) await sleep(100) }
  if (!up) throw new Error('wgd-auth did not start')
  const rd = `${CHAT}/`
  const form = (await (await fetch(`${AUTH}/api/login?rd=${encodeURIComponent(rd)}`)).json()).password
  check(typeof form === 'string' && form.length > 10, 'the sign-in page: a password form token', form)
  const tryPw = async (login, password = 'faux') => (await fetch(`${AUTH}/api/password`, {
    method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ rd, t: form, login, password }),
  })).status

  // 3 failures by the login, 2 by the email: the account's 5.
  const first = []
  for (const l of ['ana', 'ANA', 'ana@atelier.example', 'ana', 'Ana@Atelier.example']) first.push(await tryPw(l))
  check(first.every((s) => s === 401), 'five wrong passwords, login and email mixed: 401 each', first)
  const after = [await tryPw('ana'), await tryPw('ana@atelier.example'), await tryPw('ana', 'le-bon-mot-de-passe')]
  check(after.every((s) => s === 429), 'the account is held: by its login, by its email, even with the right password (429)', after)
  check(await tryPw('max', 'le-bon-mot-de-passe') === 200, 'another account of the team: not held')

  // A name no account has: held after as many failures.
  const unknown = []
  for (let i = 0; i < 6; i++) unknown.push(await tryPw('personne'))
  check(unknown.slice(0, 5).every((s) => s === 401) && unknown[5] === 429, 'an unknown name: 5 failures, then 429 as for an account', unknown)
  check(await tryPw('quelquun') === 401, 'another unknown name: its own count', null)
} catch (e) {
  check(false, 'no exception', e.stack)
} finally {
  auth.kill()
  rmSync(dir, { recursive: true, force: true })
  log(`${pass}/${pass + fail} passed`)
  process.exit(fail ? 1 : 0)
}

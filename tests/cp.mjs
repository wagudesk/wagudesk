// wgd-cp (docs/CONTROL-PLANE.md, phases 1 and 2) end to end, on this
// machine only: an "operator's machine" root and a "server" root side by
// side; ssh, gopass and docker are stand-ins (shell scripts in a temporary
// PATH): ssh runs the command here (the server's `wgd` = the server root),
// gopass keeps files in a directory, docker only logs. A fake OpenRouter
// (in this script) checks team keys and makes managed ones. wgd-auth runs
// against `wgd serve` for the pages.
//   secrets: init (server key, operator key), migrate (gopass -> vault over
//   ssh stdin, teams' state rsynced), every value readable with the
//   operator's own key, export back;
//   API: key, rights (admins, superadmins), checks, one task per team,
//   members (commit by the actor, pushed, applied: wgd-auth's users file,
//   the MCP users, the agent's members, the bearer removed), BYOK (checked,
//   secrets.env and the model rewritten, back to the managed key), the
//   history; the operator's commands through the server ([deploy] cp);
//   the team page and the superadmin page (forms, task banner, refresh).
// env: WGD_BIN (default target/debug/wgd), WGD_AUTH_BIN (default
//      target/debug/wgd-auth). Needs git, rsync, age (PATH).
import http from 'node:http'
import { spawn, execFileSync } from 'node:child_process'
import { isDeepStrictEqual } from 'node:util'
import { createHmac, randomBytes, generateKeyPairSync, verify as rsaVerify } from 'node:crypto'
import { mkdtempSync, writeFileSync, readFileSync, mkdirSync, chmodSync, existsSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 1200)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const b64u = (b) => Buffer.from(b).toString('base64url')

const WGD = resolve(process.env.WGD_BIN ?? 'target/debug/wgd')
const AUTH_BIN = resolve(process.env.WGD_AUTH_BIN ?? 'target/debug/wgd-auth')
const T = mkdtempSync(join(tmpdir(), 'wgd-cp-'))
const p = (...a) => join(T, ...a)
const sh = (cmd, opts = {}) => execFileSync('sh', ['-c', cmd], { encoding: 'utf8', ...opts })
// The fake GitHub's repositories (git URLs: WGD_GITHUB_GIT).
const GITBASE = p('gh')

// ---------- fake OpenRouter ----------
const GOOD = 'sk-or-v1-' + 'a'.repeat(40), BAD = 'sk-or-v1-' + 'b'.repeat(40), MK = 'mk-' + randomBytes(6).toString('hex')
const orCalls = [], ghCalls = [], appCalls = []
const APP_KEYS = generateKeyPairSync('rsa', { modulusLength: 2048, publicKeyEncoding: { type: 'spki', format: 'pem' }, privateKeyEncoding: { type: 'pkcs1', format: 'pem' } })
const app = { n: 0, tokens: new Map(), perms: { contents: 'write', metadata: 'read' } } // perms: what installation 77 was granted
const gh = { collabs: new Set(["org-bot"]), invites: new Map(), next: 0 }
const accept = (login) => { for (const [id, l] of gh.invites) if (l === login) { gh.invites.delete(id); gh.collabs.add(l) } }
const or = http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', () => {
    const send = (c, v) => { res.writeHead(c, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
    orCalls.push(`${req.method} ${req.url}`)
    // A fake GitHub (WGD_GITHUB_API): users, a repo's collaborators and
    // invitations. "org-bot" was added by hand: wgd must leave it alone.
    let m = req.url.match(/^\/users\/([^/?]+)$/)
    if (m) return m[1] === 'ghost-nobody' ? send(404, { message: 'Not Found' }) : send(200, { login: m[1] })
    m = req.url.match(/^\/repos\/wagudesk\/ws-acme\/(collaborators|invitations)(?:\/([^/?]+))?/)
    if (m) {
      ghCalls.push(`${req.method} ${m[1]}${m[2] ? '/' + m[2] : ''}`)
      const [, kind, who] = m
      if (kind === 'collaborators' && req.method === 'GET') return send(200, [...gh.collabs].map((login) => ({ login })))
      if (kind === 'invitations' && req.method === 'GET') return send(200, [...gh.invites].map(([id, login]) => ({ id, invitee: { login } })))
      if (kind === 'collaborators' && req.method === 'PUT') {
        if (JSON.parse(body || '{}').permission !== 'push') return send(422, { message: 'permission' })
        if (gh.collabs.has(who.toLowerCase()) || who.toLowerCase() === 'org-owner') return send(204, {})   // org-owner: an owner, not a direct collaborator
        gh.invites.set(++gh.next, who.toLowerCase()); return send(201, {})
      }
      if (kind === 'collaborators' && req.method === 'DELETE') { gh.collabs.delete(who); return send(204, {}) }
      if (kind === 'invitations' && req.method === 'DELETE') { gh.invites.delete(Number(who)); return send(204, {}) }
    }
    // A fake GitHub App (cp/src/gh_app.rs): its JWT checked with the App's
    // public key, installation 77 on "acme-gh", OAuth codes of two users.
    const jwtOk = () => {
      const [h, p, s] = (req.headers.authorization ?? '').replace(/^Bearer /, '').split('.')
      if (!s) return false
      const claims = JSON.parse(Buffer.from(p, 'base64url').toString())
      return rsaVerify('RSA-SHA256', Buffer.from(`${h}.${p}`), APP_KEYS.publicKey, Buffer.from(s, 'base64url')) && claims.iss === 'Iv1.test' && claims.exp > Date.now() / 1000
    }
    m = req.url.match(/^\/app\/installations\/(\d+)(\/access_tokens)?$/)
    if (m) {
      if (!jwtOk()) return send(401, { message: 'A JSON web token could not be decoded' })
      appCalls.push(`${req.method} ${req.url}`)
      if (m[1] !== '77' || app.gone) return send(404, { message: 'Not Found' })
      if (req.method === 'GET') return send(200, { id: 77, account: { login: 'acme-gh', type: 'Organization' }, permissions: app.perms })
      if (req.method === 'POST' && Object.entries(JSON.parse(body || '{}').permissions ?? {}).some(([k, v]) => !app.perms[k] || (v === 'write' && app.perms[k] === 'read'))) return send(422, { message: 'The permissions requested are not granted to this application.' })
      if (req.method === 'DELETE') return send(204, {})
      const t = `ghs_${++app.n}`
      app.tokens.set(t, JSON.parse(body || '{}'))
      return send(201, { token: t, expires_at: '2099-01-01T00:00:00Z' })
    }
    if (req.url.startsWith('/installation/repositories')) {
      if (!app.tokens.has((req.headers.authorization ?? '').replace(/^Bearer /, ''))) return send(401, { message: 'Bad credentials' })
      return send(200, { repositories: [
        { name: 'App', full_name: 'acme-gh/App', default_branch: 'trunk', private: true, description: 'The app' },
        { name: 'site', full_name: 'acme-gh/site', default_branch: 'main', private: false, description: null }] })
    }
    if (req.method === 'POST' && req.url === '/login/oauth/access_token') {
      const b = JSON.parse(body || '{}')
      if (b.client_id !== 'Iv1.test' || b.client_secret !== 'app-secret') return send(200, { error: 'incorrect_client_credentials' })
      return send(200, b.code === 'good' ? { access_token: 'ghu_ana' } : b.code === 'other' ? { access_token: 'ghu_eve' } : { error: 'bad_verification_code' })
    }
    if (req.url.startsWith('/user/installations')) {
      const u = (req.headers.authorization ?? '').replace(/^Bearer /, '')
      return u === 'ghu_ana' ? send(200, { installations: [{ id: 77 }] }) : u === 'ghu_eve' ? send(200, { installations: [{ id: 12 }] }) : send(401, {})
    }
    // New teams: the template generated into a bare repo under GITBASE
    // (WGD_GITHUB_GIT), its commits, deploy keys.
    m = req.url.match(/^\/repos\/wagudesk\/([^/?]+)(\/[^?]*)?/)
    if (m) {
      const [, repo, rest = ''] = m
      const bare = join(GITBASE, 'wagudesk', `${repo}.git`)
      if (req.method === 'GET' && rest === '') return existsSync(bare) || repo === 'ws-acme' ? send(200, { name: repo }) : send(404, { message: 'Not Found' })
      if (req.method === 'POST' && repo === 'workspace-template' && rest === '/generate') {
        const name = JSON.parse(body || '{}').name
        const nb = join(GITBASE, 'wagudesk', `${name}.git`), seed = p(`seed-${name}`)
        sh(`git init -q --bare -b main "${nb}" && git init -q -b main "${seed}" && cp -a "${resolve('template/workspace')}/." "${seed}/" && cd "${seed}" && git add -A && git commit -qm template && git push -q "${nb}" main`, { env })
        ghCalls.push(`generate ${name}`)
        return send(201, { name })
      }
      if (req.method === 'GET' && rest === '/commits') return existsSync(bare) ? send(200, [{ sha: 'x' }]) : send(409, { message: 'empty' })
      if (req.method === 'POST' && rest === '/keys') { ghCalls.push(`key ${repo}`); return send(201, { id: 1 }) }
    }
    if (req.method === 'GET' && req.url === '/key') {
      return req.headers.authorization === `Bearer ${GOOD}` ? send(200, { data: { label: 'sk-or-v1-aaa...aaa', limit: null, usage: 0 } }) : send(401, { error: { message: 'No auth credentials found' } })
    }
    if (req.method === 'POST' && req.url === '/keys' && req.headers.authorization === `Bearer ${MK}`) return send(200, { key: 'sk-or-v1-managed', data: { hash: 'h-managed' } })
    send(404, { error: { message: 'not here' } })
  })
}).listen(0, '127.0.0.1')
await new Promise((r) => or.on('listening', r))
const OR = `http://127.0.0.1:${or.address().port}`

// ---------- the two machines ----------
const LAPTOP = p('laptop'), SERVER = p('server'), DIR = p('srv'), VAULT = p('vault'), SKEY = p('server.key'), SHIMS = p('shims'), STORE = p('gopass')
for (const d of [LAPTOP, SERVER, DIR, SHIMS, STORE, p('srvbin'), join(DIR, 'auth'), join(DIR, 'app'), join(DIR, 'customers/acme/gateway'), join(DIR, 'customers/acme/mcp'), join(DIR, 'customers/acme/agent')]) mkdirSync(d, { recursive: true })
// The server's stack/ (wgd server install config puts it there): deploys read it.
sh(`rsync -a --exclude target/ --exclude node_modules/ "${resolve('stack')}" "${SERVER}/"`)
const cpPort = 19500 + Math.floor(Math.random() * 300), authPort = cpPort + 300
const conf = (extra) => `[github]
org = "wagudesk"
template_repo = "workspace-template"
repo_prefix = "ws-"
token_gopass = "ops/github"

[github.app]
id = 1
slug = "wagudesk-test"
client_id = "Iv1.test"
key_gopass = "ops/github-app-key"
client_secret_gopass = "ops/github-app-secret"

[llm]
base_url = "https://openrouter.ai/api/v1"
model = "@preset/wagudesk-deepseek"

[llm.openrouter]
management_key_gopass = "ops/openrouter-mk"
monthly_usd = 10

[llm.openrouter.preset]
slug = "wagudesk-deepseek"
model = "deepseek/deepseek-v4.1-flash-1017"

[stack]
base_port = 18100

[gopass]
prefix = "wagudesk"

[public]
domain = "desk.example"

[auth]
mode = "sso"
password = false
superadmins = ["boss@wagudesk.example"]

${extra}`
writeFileSync(join(LAPTOP, 'wagudesk.toml'), conf(`[deploy]
ssh = "srv"
dir = "${DIR}"
cp = true
cp_root = "${SERVER}"
`))
writeFileSync(join(SERVER, 'wagudesk.toml'), conf(`[deploy]
ssh = "srv"
dir = "${DIR}"

[server]
local = true
vault = "${VAULT}"
listen = "127.0.0.1:${cpPort}"
allow_from = "127.0.0.1"
`))

// Stand-ins.
const shim = (name, body) => { writeFileSync(join(SHIMS, name), `#!/bin/sh\n${body}\n`); chmodSync(join(SHIMS, name), 0o755) }
shim('ssh', `# ssh [-o X]... host cmd...: cmd here, the server's wgd first in PATH.
while [ $# -gt 0 ]; do case "$1" in -o) shift 2;; -*) shift;; *) break;; esac; done
shift
PATH="${p('srvbin')}:$PATH" WGD_VAULT_IDENTITY="${SKEY}" exec sh -c "$*"`)
shim('gopass', `# gopass cat|show -o|insert -f|ls --flat|rm -f, files in ${STORE}
S="${STORE}"
case "$1" in
  cat) [ -f "$S/$2" ] && cat "$S/$2" || { echo "not found" >&2; exit 1; };;
  show) [ -f "$S/$3" ] && head -n1 "$S/$3" || { echo "not found" >&2; exit 1; };;
  insert) mkdir -p "$(dirname "$S/$3")"; cat > "$S/$3";;
  ls) cd "$S" && find "$3" -type f 2>/dev/null | sort;;
  rm) rm -f "$S/$3";;
  *) echo "gopass shim: $*" >&2; exit 2;;
esac`)
shim('docker', `echo "$*" >> "${p('docker.log')}"; [ "$1" = version ] && echo linux/amd64;
# docker build --output type=local,dest=<dir> (wgd for the server): a stand-in binary there.
if [ "$1" = build ]; then for a in "$@"; do case "$a" in type=local,dest=*) d=$(echo "$a" | sed 's/^type=local,dest=//'); mkdir -p "$d"; echo fake-wgd > "$d/wgd";; esac; done; fi; [ -f "${p('slow')}" ] && sleep 1.5; [ -f "${p('fail')}" ] && exit 1; exit 0`)
writeFileSync(join(p('srvbin'), 'wgd'), `#!/bin/sh\nexec "${WGD}" --root "${SERVER}" "$@"\n`); chmodSync(join(p('srvbin'), 'wgd'), 0o755)
const PATHV = `${SHIMS}:${process.env.PATH}`
const env = { ...process.env, PATH: PATHV, WGD_OPENROUTER_API: OR, WGD_GITHUB_API: OR, WGD_GITHUB_WEB: OR, WGD_GITHUB_GIT: GITBASE, GIT_AUTHOR_NAME: 't', GIT_AUTHOR_EMAIL: 't@t', GIT_COMMITTER_NAME: 't', GIT_COMMITTER_EMAIL: 't@t' }
const laptop = (args, input) => execFileSync(WGD, ['--root', LAPTOP, ...args], { env, input, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'] })
const server = (args, input) => execFileSync(WGD, ['--root', SERVER, ...args], { env: { ...env, WGD_VAULT_IDENTITY: SKEY }, input, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'] })
// Async: the fake OpenRouter lives in this process.
const laptopAsync = (args, input) => new Promise((res) => {
  const c = spawn(WGD, ['--root', LAPTOP, ...args], { env })
  let out = ''
  c.stdout.on('data', (d) => { out += d }); c.stderr.on('data', (d) => { out += d })
  c.on('close', (code) => res({ ok: code === 0, out }))
  c.stdin.end(input ?? '')
})
const tryRun = (f) => { try { return { ok: true, out: f() } } catch (e) { return { ok: false, out: `${e.stdout ?? ''}${e.stderr ?? ''}${e.message}` } } }

// The operator's gopass.
const put = (k, v) => { mkdirSync(join(STORE, k, '..'), { recursive: true }); writeFileSync(join(STORE, k), v) }
put('ops/github', 'ghp_test\n')
put('ops/github-app-key', APP_KEYS.privateKey)
put('ops/github-app-secret', 'app-secret\n')
put('ops/openrouter-mk', MK + '\n')
put('wagudesk/acme/mcp/ana', 'wmcp_' + 'a'.repeat(64) + '\n')
put('wagudesk/acme/openrouter/key', 'sk-or-v1-managed\n')
put('wagudesk/acme/openrouter/hash', 'h-managed\n')
put('wagudesk/acme/age', '# created\n# public key: age1xyz\nAGE-SECRET-KEY-1TEST\n')

// The team: its workspace repo (a bare "GitHub"), cloned on the laptop.
const ORIGIN = p('ws-acme.git')
sh(`git init -q --bare -b main "${ORIGIN}" && git clone -q "${ORIGIN}" "${p('seed')}"`, { env })
writeFileSync(p('seed/customer.toml'), `# Acme's settings
[customer]
id = "acme"
name = "Acme"
sso_domain = "acme.test"

[[users]]
email = "ana@acme.test"
name = "Ana"
role = "admin"

[[users]]
email = "max@acme.test"
name = "Max" # sales
role = "member"

[modules]
mail = true
dns = true

[[mail.accounts]]
id = "contact"
email = "contact@acme.test"
provider = "infomaniak"

[dns]
zones = ["acme.test"]
`)
sh(`cd "${p('seed')}" && git add -A && git commit -qm init && git push -q origin main`, { env })
const LC = join(LAPTOP, '.data/customers/acme')
mkdirSync(LC, { recursive: true })
sh(`git clone -q "${ORIGIN}" "${join(LC, 'ws')}"`, { env })
writeFileSync(join(LC, 'customer.env'), 'CUSTOMER=acme\nPORT=18101\nSUBNET=172.30.1.0/24\nGATEWAY_IP=172.30.5.1\n')
writeFileSync(join(LC, 'deployed'), '')
writeFileSync(join(DIR, 'customers/acme/customer.env'), 'CUSTOMER=acme\nLLM_BASE_URL=https://openrouter.ai/api/v1\nLLM_MODEL=@preset/wagudesk-team-acme\nVISION_MODEL=@preset/wagudesk-deepseek\nWGD_IMAGE_AGENT=wagudesk/agent:abc\nWGD_IMAGE_MCP=wagudesk/mcp:def\nWGD_IMAGE_VM_RUNNER=wagudesk/vm-runner:ghi\n')

let serve, auth
try {
  // ---------- secrets ----------
  const opKey = sh('age-keygen 2>/dev/null')
  writeFileSync(p('operator.key'), opKey)
  const opPub = opKey.match(/public key: (age1\S+)/)[1]
  let r = tryRun(() => server(['secrets', 'init', '--operator', opPub, '--identity', SKEY]))
  check(r.ok && existsSync(SKEY) && (statSync(SKEY).mode & 0o777) === 0o400 && readFileSync(join(VAULT, '.recipients'), 'utf8').includes(opPub), 'secrets init: server key (0400), recipients: server + operator', r.out)
  r = tryRun(() => laptop(['secrets', 'migrate']))
  check(r.ok && /8 secret\(s\) to the server's vault/.test(r.out), 'migrate: gopass (prefix + config secrets) to the vault, over ssh', r.out)
  const age = (path) => sh(`age -d -i "${p('operator.key')}" "${join(VAULT, path + '.age')}"`)
  check(age('wagudesk/acme/mcp/ana').startsWith('wmcp_aaaa') && age('ops/openrouter-mk').trim() === MK && age('wagudesk/acme/age').includes('AGE-SECRET-KEY-1TEST'),
    "vault: every value readable with the operator's own key (multi-line too)")
  check((statSync(join(VAULT, 'ops/github.age')).mode & 0o777) === 0o600 && !readFileSync(join(VAULT, 'ops/github.age'), 'latin1').includes('ghp_test'), 'vault files: 0600, encrypted')
  check(existsSync(join(SERVER, '.data/customers/acme/ws/customer.toml')) && existsSync(join(SERVER, '.data/customers/acme/deployed')), "migrate: the teams' state on the server")
  r = tryRun(() => server(['secrets', 'migrate']))
  check(!r.ok && /operator's machine/.test(r.out), 'migrate on the server: refused', r.out)
  r = tryRun(() => laptop(['secrets', 'import'], '{}'))
  check(!r.ok && /no vault here/.test(r.out), 'import on the laptop: refused', r.out)
  const outside = tryRun(() => server(['secrets', 'import'], JSON.stringify({ 'wagudesk/../evil': 'x' })))
  check(!outside.ok && /invalid secret path/.test(outside.out), 'import: a path out of the vault refused', outside.out)

  // ---------- wgd serve ----------
  serve = spawn(WGD, ['--root', SERVER, 'serve'], { env: { ...env, WGD_VAULT_IDENTITY: SKEY }, stdio: ['ignore', 'inherit', 'pipe'] })
  let serveErr = ''
  serve.stderr.on('data', (d) => { serveErr += d })
  const CP = `http://127.0.0.1:${cpPort}`
  for (let i = 0; i < 100; i++) { try { if ((await fetch(CP + '/health')).ok) break } catch {} await sleep(100) }
  const KEY = age('wagudesk/auth/cp-key').trim()
  check(KEY.length === 64, 'serve: its key made once, in the vault')
  const api = async (method, path, body, key = KEY) => {
    const res = await fetch(CP + path, { method, headers: { 'X-Wgd-Cp-Key': key, 'Content-Type': 'application/json' }, body: body ? JSON.stringify(body) : undefined })
    return { status: res.status, v: await res.json().catch(() => null) }
  }
  const waitTask = async (n, by = 'ana@acme.test') => {
    for (let i = 0; i < 200; i++) {
      const t = await api('GET', `/v1/tasks/${n}?by=${encodeURIComponent(by)}`)
      if (t.v?.state && t.v.state !== 'running') return t.v
      await sleep(100)
    }
    return { state: 'timeout' }
  }
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test', null, 'x'.repeat(64))
  check(r.status === 401, `wrong key: 401 (${r.status})`)
  r = await api('GET', '/v1/teams/acme?by=max@acme.test')
  check(r.status === 403, `a member (not admin): 403 (${r.status})`)
  r = await api('GET', '/v1/teams/acme?by=eve@evil.test')
  check(r.status === 403, `someone else: 403 (${r.status})`)
  r = await api('GET', '/v1/teams/nope?by=boss@wagudesk.example')
  check(r.status === 404, `unknown team: 404 (${r.status})`)
  r = await api('GET', '/v1/teams/acme?by=boss%40wagudesk.example')
  check(r.status === 200 && r.v.members.length === 2 && r.v.byok === false && r.v.domains === '@acme.test', 'superadmin: the team, members, no BYOK', JSON.stringify(r.v))
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(r.status === 200 && r.v.members.find((m) => m.email === 'ana@acme.test')?.role === 'admin', "the team's admin: allowed")

  // Checks before any task.
  r = await api('POST', '/v1/teams/acme/members', { by: 'ana@acme.test', email: 'max@acme.test', name: 'Max', role: 'member' })
  check(r.status === 422 && /already a member/.test(r.v.error), 'add an existing member: 422')
  r = await api('POST', '/v1/teams/acme/members/remove', { by: 'ana@acme.test', email: 'ana@acme.test' })
  check(r.status === 422 && /last admin/.test(r.v.error), 'remove the last admin: 422')
  r = await api('POST', '/v1/teams/acme/members', { by: 'max@acme.test', email: 'cy@acme.test', name: 'Cy', role: 'admin' })
  check(r.status === 403, 'a member may not add')
  r = await api('POST', '/v1/teams/acme/byok', { by: 'ana@acme.test', key: 'hello' })
  check(r.status === 422 && /OpenRouter key/.test(r.v.error), 'BYOK: not a key: 422')

  // Add a member: commit by ana, pushed, applied.
  writeFileSync(p('slow'), '')
  r = await api('POST', '/v1/teams/acme/members', { by: 'ana@acme.test', email: 'Cy@Acme.test', name: 'Cy Doe', role: 'member' })
  const t1 = r.v?.task
  check(r.status === 202 && t1 > 0, `add: a task (${r.status})`)
  r = await api('POST', '/v1/teams/acme/members/role', { by: 'ana@acme.test', email: 'max@acme.test', role: 'admin' })
  check(r.status === 409, `another change meanwhile: 409 (${r.status})`)
  let tk = await api('GET', `/v1/tasks/${t1}?by=max@acme.test`)
  check(tk.status === 404, 'a member does not see the task')
  rmSync(p('slow'))
  let task = await waitTask(t1)
  check(task.state === 'done' && task.log.some((l) => /customer\.toml: members: add cy@acme\.test/.test(l)), `add: done, logged (${task.state})`, JSON.stringify(task))
  const head = sh(`git --git-dir="${ORIGIN}" log -1 --format='%an <%ae>|%s'`)
  check(head.trim() === 'ana@acme.test <ana@acme.test>|members: add cy@acme.test (member)', 'commit pushed, author: who acted', head)
  const toml = sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)
  check(/email = "cy@acme\.test"\nname = "Cy Doe"\nrole = "member"/.test(toml) && toml.includes('name = "Max" # sales') && toml.startsWith("# Acme's settings"), 'customer.toml: the member, comments kept', toml)
  const users = JSON.parse(readFileSync(join(DIR, 'auth/users.json'), 'utf8'))
  check(users.customers.acme.users.some((u) => u.email === 'cy@acme.test' && u.login === 'cy'), "wgd-auth's users file: the new member")
  const mcpUsers = JSON.parse(readFileSync(join(DIR, 'customers/acme/mcp/users.json'), 'utf8'))
  const members = JSON.parse(readFileSync(join(DIR, 'customers/acme/agent/members.json'), 'utf8'))
  check(mcpUsers.some((u) => u.login === 'cy') && members.find((m) => m.login === 'cy')?.bearer?.startsWith('wmcp_') && existsSync(join(VAULT, 'wagudesk/acme/mcp/cy.age')), 'MCP users, agent members, bearer in the vault')
  check(readFileSync(p('docker.log'), 'utf8').includes('exec wagudesk-acme-gateway-1 caddy reload'), "the team's gateway reloaded (here, no ssh)")
  check(/audit \{"entry":\{[^\n]*"action":"member.add"[^\n]*"by":"ana@acme.test"/.test(serveErr) || /"action":"member.add"/.test(serveErr), 'audit line on stderr (journald)', serveErr.slice(-500))

  // Role, then remove: the bearer goes.
  r = await api('POST', '/v1/teams/acme/members/role', { by: 'ana@acme.test', email: 'cy@acme.test', role: 'admin' })
  task = await waitTask(r.v?.task)
  check(task.state === 'done' && /role = "admin"/.test(sh(`git --git-dir="${ORIGIN}" show main:customer.toml`).split('cy@acme.test')[1] ?? ''), 'role: cy admin')
  // Max's personal memory (mcp-git's volume: customers/acme/repos/users/max.git).
  const USERS = join(DIR, 'customers/acme/repos/users')
  sh(`git init -q --bare -b main "${join(USERS, 'max.git')}"`, { env })
  mkdirSync(join(USERS, 'ana.git'), { recursive: true })
  r = await api('POST', '/v1/teams/acme/members/remove', { by: 'cy@acme.test', email: 'max@acme.test' })
  task = await waitTask(r.v?.task, 'cy@acme.test')
  const after = JSON.parse(readFileSync(join(DIR, 'customers/acme/agent/members.json'), 'utf8'))
  check(task.state === 'done' && !after.some((m) => m.login === 'max') && !existsSync(join(VAULT, 'wagudesk/acme/mcp/max.age')), 'remove (by the new admin): gone from the agent, bearer removed', JSON.stringify(task))
  const today = new Date().toISOString().slice(0, 10)
  const departed = join(USERS, `.departed/max-${today}.git`)
  check(!existsSync(join(USERS, 'max.git')) && existsSync(join(departed, 'HEAD')) && existsSync(join(USERS, 'ana.git')) && task.log.some((l) => l.includes(`archived to repos/users/.departed/max-${today}.git`) && /erased by mcp-git after 30 days/.test(l)),
    "remove: max's personal memory archived (dated), ana's kept, the purge said pending", JSON.stringify(task.log))

  // BYOK.
  r = await api('POST', '/v1/teams/acme/byok', { by: 'ana@acme.test', key: BAD })
  task = await waitTask(r.v?.task)
  check(task.state === 'failed' && /OpenRouter refused the key/.test(task.error) && !existsSync(join(VAULT, 'wagudesk/acme/openrouter/byok.age')), 'BYOK, a key OpenRouter refuses: failed, nothing kept', JSON.stringify(task))
  r = await api('POST', '/v1/teams/acme/byok', { by: 'ana@acme.test', key: GOOD })
  task = await waitTask(r.v?.task)
  let senv = readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8'), cenv = readFileSync(join(DIR, 'customers/acme/customer.env'), 'utf8')
  check(task.state === 'done' && senv.includes(`LLM_API_KEY=${GOOD}`) && (statSync(join(DIR, 'customers/acme/secrets.env')).mode & 0o777) === 0o600, 'BYOK: checked, secrets.env with the team key (0600)', JSON.stringify(task))
  check(/LLM_MODEL=deepseek\/deepseek-v4\.1-flash-1017\n/.test(cenv) && /VISION_MODEL=deepseek\/deepseek-v4\.1-flash-1017\n/.test(cenv) && cenv.includes('WGD_IMAGE_AGENT=wagudesk/agent:abc') && !cenv.includes('@preset'), 'BYOK: the plain model (no preset of ours), the rest of customer.env kept', cenv)
  check(readFileSync(p('docker.log'), 'utf8').includes('up -d --no-build --no-deps agent mcp-site mcp-llm'), 'BYOK: agent, mcp-site, mcp-llm recreated')
  check(!JSON.stringify(task).includes(GOOD) && !serveErr.includes(GOOD), 'the key in no log')
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(r.v.byok === true && r.v.history[0]?.action === 'byok.set' && r.v.history.some((h) => h.action === 'byok.set' && !h.ok), 'team: BYOK on, history (newest first, the failure too)', JSON.stringify(r.v.history))
  r = await api('POST', '/v1/teams/acme/byok/remove', { by: 'ana@acme.test' })
  task = await waitTask(r.v?.task)
  senv = readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8'); cenv = readFileSync(join(DIR, 'customers/acme/customer.env'), 'utf8')
  check(task.state === 'done' && senv.includes('LLM_API_KEY=sk-or-v1-managed') && cenv.includes('LLM_MODEL=@preset/wagudesk-deepseek'), 'BYOK off: back on the managed key and model', senv + cenv)
  r = await api('POST', '/v1/teams/acme/byok/remove', { by: 'ana@acme.test' })
  check(r.status === 422, 'BYOK off twice: 422')
  writeFileSync(p('fail'), '')
  r = await api('POST', '/v1/teams/acme/byok', { by: 'ana@acme.test', key: GOOD })
  task = await waitTask(r.v?.task)
  rmSync(p('fail'))
  check(task.state === 'failed' && /back as it was/.test(task.error) && !existsSync(join(VAULT, 'wagudesk/acme/openrouter/byok.age')), 'BYOK not applied (the stack refuses): the key removed again', JSON.stringify(task))

  // The team's own secrets (write only): mail, DNS.
  const PW = 'Mail pass with space ', TOK = 'dns-token-' + randomBytes(8).toString('hex')
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  const slotOf = (v, k, a = '') => v.secrets?.find((x) => x.kind === k && (x.account ?? '') === a)
  check(slotOf(r.v, 'mail', 'contact')?.set === false && slotOf(r.v, 'mail', 'contact').label === 'contact@acme.test' && slotOf(r.v, 'dns')?.set === false && !slotOf(r.v, 'compta'), 'secrets: the slots of customer.toml (mailbox, DNS), none set, no accounting', JSON.stringify(r.v.secrets))
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'mail', account: 'nope', value: 'x' })
  check(r.status === 422 && /no such secret/.test(r.v.error), 'secret: an unknown mailbox, 422', JSON.stringify(r.v))
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'compta', value: 'x' })
  check(r.status === 422 && /no such secret/.test(r.v.error), 'secret: accounting not set up, 422')
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'dns', value: '  ' })
  check(r.status === 422 && /empty/.test(r.v.error), 'secret: empty, 422')
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'dns', value: 'a\nb' })
  check(r.status === 422 && /one line/.test(r.v.error), 'secret: two lines, 422')
  r = await api('POST', '/v1/teams/acme/secrets/remove', { by: 'ana@acme.test', kind: 'dns' })
  check(r.status === 422 && /not set/.test(r.v.error), 'secret: remove one not set, 422')
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'eve@evil.test', kind: 'dns', value: 'x' })
  check(r.status === 403, 'secret: someone else, 403')
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'mail', account: 'contact', value: PW })
  task = await waitTask(r.v?.task)
  senv = readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8')
  const accounts = JSON.parse(Buffer.from(senv.match(/MAIL_ACCOUNTS=(.*)/)[1], 'base64').toString())
  check(task.state === 'done' && age('wagudesk/acme/mail/contact').replace(/\n$/, '') === PW && accounts[0]?.password === PW && accounts[0].email === 'contact@acme.test', 'secret mail: in the vault as given (trailing space kept), in mcp-mail\'s accounts', JSON.stringify(task))
  check(readFileSync(p('docker.log'), 'utf8').includes('up -d --no-build --no-deps mcp-mail'), 'secret mail: mcp-mail recreated (only it)')
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(slotOf(r.v, 'mail', 'contact')?.set === true && !JSON.stringify(r.v).includes(PW.trim()) && !JSON.stringify(task).includes(PW.trim()) && !serveErr.includes(PW.trim()), 'secret mail: shown as set, its value nowhere (team, task, logs)')
  check(r.v.history[0]?.action === 'secret.set' && r.v.history[0].detail === 'mail contact' && r.v.history[0].by === 'ana@acme.test', 'secret: in the history (which one, by whom)', JSON.stringify(r.v.history[0]))
  writeFileSync(p('fail'), '')
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'dns', value: TOK })
  task = await waitTask(r.v?.task)
  rmSync(p('fail'))
  check(task.state === 'failed' && /back as it was/.test(task.error) && !existsSync(join(VAULT, 'wagudesk/acme/dns/infomaniak.age')), 'secret DNS not applied (the stack refuses): not kept', JSON.stringify(task))
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'cy@acme.test', kind: 'dns', value: TOK })
  task = await waitTask(r.v?.task, 'cy@acme.test')
  senv = readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8')
  check(task.state === 'done' && senv.includes(`DNS_TOKEN=${TOK}\n`) && readFileSync(p('docker.log'), 'utf8').includes('up -d --no-build --no-deps mcp-dns'), 'secret DNS: secrets.env, mcp-dns recreated', JSON.stringify(task))
  r = await api('POST', '/v1/teams/acme/secrets/remove', { by: 'ana@acme.test', kind: 'mail', account: 'contact' })
  task = await waitTask(r.v?.task)
  senv = readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8')
  check(task.state === 'done' && !existsSync(join(VAULT, 'wagudesk/acme/mail/contact.age')) && /MAIL_ACCOUNTS=\n/.test(senv) && senv.includes(`DNS_TOKEN=${TOK}`), 'secret mail removed: out of the vault and of mcp-mail, DNS kept', senv)
  r = await laptopAsync(['team-secret', 'acme', 'set', 'mail', 'contact', '--remote'], 'from-the-laptop\n')
  check(r.ok && age('wagudesk/acme/mail/contact').trim() === 'from-the-laptop' && !existsSync(join(STORE, 'wagudesk/acme/mail/contact')), '[deploy] cp: `wgd team-secret … set` (stdin) into the vault, not gopass', r.out)

  // ---------- teams, for the superadmins: create, settings ----------
  const BOSS_E = 'boss@wagudesk.example'
  r = await api('POST', '/v1/teams', { by: 'ana@acme.test', id: 'beta', name: 'Beta', domain: 'beta.test' })
  check(r.status === 403, `create: a team admin may not (${r.status})`)
  r = await api('POST', '/v1/teams', { by: BOSS_E, id: 'Bad_Id', name: 'Beta', domain: 'beta.test' })
  check(r.status === 422 && /customer id must be/.test(r.v.error), 'create: an invalid id, 422')
  r = await api('POST', '/v1/teams', { by: BOSS_E, id: 'acme', name: 'Acme', domain: 'acme.test' })
  check(r.status === 422 && /already exists/.test(r.v.error), 'create: an existing team, 422')
  r = await api('POST', '/v1/teams', { by: BOSS_E, id: 'beta', name: 'Beta', domain: 'nodot' })
  check(r.status === 422 && /domain/.test(r.v.error), 'create: an invalid domain, 422')
  r = await api('POST', '/v1/teams', { by: BOSS_E, id: 'beta', name: 'Beta', domain: 'beta.test', admin_email: 'not-an-email', admin_name: 'Bob' })
  check(r.status === 422 && /^admin:/.test(r.v.error), 'create: an invalid first admin, 422')
  r = await api('POST', '/v1/teams', { by: BOSS_E, id: 'beta', name: 'Beta SA', domain: '@beta.test', admin_email: 'Bob@Beta.test', admin_name: '-Bob' })
  const tc = r.v?.task
  task = await waitTask(tc, BOSS_E)
  const BORIGIN = join(GITBASE, 'wagudesk/ws-beta.git')
  const btoml = existsSync(BORIGIN) ? sh(`git --git-dir="${BORIGIN}" show main:customer.toml`) : ''
  check(r.status === 202 && task.state === 'done', 'create: a task, done', JSON.stringify(task).slice(-1500))
  check(/id = "beta"/.test(btoml) && /name = "Beta SA"/.test(btoml) && /email = "bob@beta\.test"\nname = "-Bob"\nrole = "admin"/.test(btoml) && sh(`git --git-dir="${BORIGIN}" log -1 --format=%an`).trim() === BOSS_E, "create: ws-beta from the template, its first admin, author the superadmin", btoml.slice(0, 600))
  check(existsSync(join(VAULT, 'wagudesk/beta/age.age')) && existsSync(join(VAULT, 'wagudesk/beta/stack-env.age')) && !existsSync(join(STORE, 'wagudesk/beta/age')), 'create: its keys in the vault (not gopass)')
  const benv = existsSync(join(DIR, 'customers/beta/customer.env')) ? readFileSync(join(DIR, 'customers/beta/customer.env'), 'utf8') : ''
  check(benv.includes('WGD_IMAGE_AGENT=wagudesk/agent:abc') && benv.includes('WGD_IMAGE_MCP=wagudesk/mcp:def') && /SUBNET=172\.30\.2\.0\/24/.test(benv), "create: deployed with the images already on the server, its own network", benv)
  const dlog = readFileSync(p('docker.log'), 'utf8')
  check(dlog.includes('-p wagudesk-beta') && ghCalls.includes('key ws-beta'), 'create: the stack up, its deploy key registered')
  const authUsers = JSON.parse(readFileSync(join(DIR, 'auth/users.json'), 'utf8'))
  const bmembers = JSON.parse(readFileSync(join(DIR, 'customers/beta/agent/members.json'), 'utf8'))
  check(authUsers.customers.beta?.users?.some((u) => u.email === 'bob@beta.test') && bmembers.some((m) => m.login === 'bob' && m.bearer?.startsWith('wmcp_')), "create: the admin signs in (wgd-auth's users), the agent knows them (bearer)")
  r = await api('GET', '/v1/teams/beta?by=bob@beta.test')
  check(r.status === 200 && r.v.history[0]?.action === 'team.create' && r.v.history[0].by === BOSS_E && r.v.superadmin === false, 'create: the new admin sees the team, its history', JSON.stringify(r.v?.history))

  r = await api('POST', '/v1/teams/acme/settings', { by: 'ana@acme.test', name: 'X' })
  check(r.status === 403, `settings: a team admin may not (${r.status})`)
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, modules: { site: true } })
  check(r.status === 422 && /module/.test(r.v.error), 'settings: an unknown module, 422')
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, monthly_usd: 5000 })
  check(r.status === 422 && /monthly/.test(r.v.error), 'settings: an allowance too high, 422')
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, modules: { mail: true } })
  check(r.status === 422 && /nothing changes/.test(r.v.error), 'settings: nothing changes, 422')
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, name: 'Acme SA', modules: { compta: true }, monthly_usd: 15 })
  task = await waitTask(r.v?.task, BOSS_E)
  let atoml = sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)
  check(task.state === 'done' && /name = "Acme SA"/.test(atoml) && /compta = true/.test(atoml) && /monthly_usd = 15/.test(atoml) && atoml.startsWith("# Acme's settings") && /\[\[mail\.accounts\]\]\nid = "contact"/.test(atoml),'settings: name, module, allowance by a commit (comments kept)', JSON.stringify(task).slice(-800) + atoml)
  const aenv = readFileSync(join(DIR, 'customers/acme/customer.env'), 'utf8')
  check(aenv.includes('WGD_IMAGE_AGENT=wagudesk/agent:abc') && readFileSync(p('docker.log'), 'utf8').split('-p wagudesk-acme').length > 2, 'settings: deployed again, with the images it had', aenv)
  r = await api('GET', '/v1/teams/acme?by=boss@wagudesk.example')
  check(r.v.name === 'Acme SA' && r.v.modules?.compta === true && r.v.monthly_usd === 15 && r.v.superadmin === true && slotOf(r.v, 'compta')?.set === false && r.v.history[0]?.action === 'team.settings', 'settings: shown, the accounting key now expected, history', JSON.stringify({ m: r.v.modules, h: r.v.history[0] }))
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, monthly_usd: null })
  task = await waitTask(r.v?.task, BOSS_E)
  check(task.state === 'done' && !/monthly_usd/.test(sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)), 'settings: back to the default allowance')
  // The memory as cards (docs/MEMORY.md §12, lot 6): [agent] memory, AGENT_MEMORY_CARDS for the agent.
  const l6Tree = sh(`git --git-dir="${BORIGIN}" ls-tree -r --name-only main`)
  check(/^assistant\/context\.md$/m.test(l6Tree) && !/^assistant\/fiches\//m.test(l6Tree) && !/^memory = /m.test(btoml), 'memory: a new team in files by default (the template\'s fiches/ removed, no [agent] memory)', l6Tree)
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, memory: 'fiches' })
  check(r.status === 422 && /memory/.test(r.v.error), 'memory: neither files nor cards, 422', JSON.stringify(r.v))
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, memory: 'cards' })
  task = await waitTask(r.v?.task, BOSS_E)
  let l6Env = readFileSync(join(DIR, 'customers/acme/customer.env'), 'utf8')
  check(task.state === 'done' && /\[agent\]\nmemory = "cards"/.test(sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)) && /^AGENT_MEMORY_CARDS=cards$/m.test(l6Env), 'memory: cards by a commit, deployed with AGENT_MEMORY_CARDS=cards', JSON.stringify(task).slice(-500) + l6Env)
  r = await api('GET', '/v1/teams/acme?by=boss@wagudesk.example')
  check(r.v.memory === 'cards', 'memory: shown', r.v.memory)
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, memory: 'files' })
  task = await waitTask(r.v?.task, BOSS_E)
  l6Env = readFileSync(join(DIR, 'customers/acme/customer.env'), 'utf8')
  check(task.state === 'done' && !/memory = /.test(sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)) && /^AGENT_MEMORY_CARDS=$/m.test(l6Env), 'memory: back to files (the line removed, the flag empty)', l6Env)
  // Telegram (docs/BACKLOG.md 07): a module off by default; its bot token a team secret, given to the agent only with the module on.
  const i9Tok = `123456:I9${randomBytes(8).toString('hex')}`
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'telegram', value: i9Tok })
  check(r.status === 422 && /no such secret/.test(r.v.error) && /^TELEGRAM_BOT_TOKEN=$/m.test(readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8')), 'telegram: module off, no secret slot, no token for the agent', JSON.stringify(r.v))
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, modules: { telegram: true } })
  task = await waitTask(r.v?.task, BOSS_E)
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(task.state === 'done' && /telegram = true/.test(sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)) && r.v.modules?.telegram === true && slotOf(r.v, 'telegram')?.set === false, 'telegram: the module on by a commit, its token expected', JSON.stringify({ m: r.v.modules, s: r.v.secrets }))
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'telegram', value: i9Tok })
  task = await waitTask(r.v?.task)
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(task.state === 'done' && readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8').includes(`TELEGRAM_BOT_TOKEN=${i9Tok}\n`) && readFileSync(p('docker.log'), 'utf8').includes('up -d --no-build --no-deps agent') && slotOf(r.v, 'telegram')?.set === true && !JSON.stringify(r.v).includes(i9Tok) && !serveErr.includes(i9Tok),
    'telegram: the token set by an admin: secrets.env, the agent recreated, its value nowhere else', JSON.stringify(task))
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, modules: { telegram: false } })
  task = await waitTask(r.v?.task, BOSS_E)
  check(task.state === 'done' && /^TELEGRAM_BOT_TOKEN=$/m.test(readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8')), 'telegram: the module off: no token for the agent (kept in the vault)', JSON.stringify(task).slice(-300))
  // Devices, MQTT (docs/BACKLOG.md 23): a module off by default; the broker's password a team secret, given to the agent only with the module on.
  const i23Pw = `I23-${randomBytes(8).toString('hex')}`
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'mqtt', value: i23Pw })
  check(r.status === 422 && /no such secret/.test(r.v.error) && /^MQTT_PASSWORD=$/m.test(readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8')), 'mqtt: module off, no secret slot, no password for the agent', JSON.stringify(r.v))
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, modules: { mqtt: true } })
  task = await waitTask(r.v?.task, BOSS_E)
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(task.state === 'done' && /mqtt = true/.test(sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)) && r.v.modules?.mqtt === true && slotOf(r.v, 'mqtt')?.set === false
    && /^AGENT_MQTT_URL=$/m.test(readFileSync(join(DIR, 'customers/acme/customer.env'), 'utf8')), 'mqtt: the module on by a commit, its password expected; no [mqtt] url yet: still off for the agent', JSON.stringify({ m: r.v.modules, s: r.v.secrets }))
  r = await api('POST', '/v1/teams/acme/secrets', { by: 'ana@acme.test', kind: 'mqtt', value: i23Pw })
  task = await waitTask(r.v?.task)
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(task.state === 'done' && readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8').includes(`MQTT_PASSWORD=${i23Pw}\n`) && slotOf(r.v, 'mqtt')?.set === true && !JSON.stringify(r.v).includes(i23Pw) && !serveErr.includes(i23Pw),
    'mqtt: the password set by an admin: secrets.env, its value nowhere else', JSON.stringify(task).slice(-300))
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, modules: { mqtt: false } })
  task = await waitTask(r.v?.task, BOSS_E)
  check(task.state === 'done' && /^MQTT_PASSWORD=$/m.test(readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8')), 'mqtt: the module off: no password for the agent (kept in the vault)', JSON.stringify(task).slice(-300))
  // Screenshots (issue #3, cp/src/shot.rs): off by default, no renderer
  // address nor key for mcp-site; on: wgd-shot's address on the team's
  // network and a key of its own; off again: both empty.
  const i3Env = () => [readFileSync(join(DIR, 'customers/acme/customer.env'), 'utf8'), readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8')]
  let [i3C, i3S] = i3Env()
  check(/^SHOT_URL=$/m.test(i3C) && /^SHOT_KEY=$/m.test(i3S), 'shot: off by default (no renderer, no key)', i3C.match(/^SHOT.*$/m) + ' ' + i3S.match(/^SHOT.*$/m))
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, modules: { shot: true } })
  task = await waitTask(r.v?.task, BOSS_E);
  [i3C, i3S] = i3Env()
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(task.state === 'done' && /shot = true/.test(sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)) && r.v.modules?.shot === true && /^SHOT_URL=http:\/\/[0-9.]+\.252:8000$/m.test(i3C) && /^SHOT_KEY=[0-9a-f]{64}$/m.test(i3S) && !JSON.stringify(r.v).includes(i3S.match(/^SHOT_KEY=(.*)$/m)[1]),
    'shot: on by a commit: wgd-shot on the team\'s network (.252) and its key in secrets.env only', JSON.stringify({ task: task.state, m: r.v.modules, url: i3C.match(/^SHOT.*$/m)?.[0] }))
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, modules: { shot: false } })
  task = await waitTask(r.v?.task, BOSS_E);
  [i3C, i3S] = i3Env()
  check(task.state === 'done' && /^SHOT_URL=$/m.test(i3C) && /^SHOT_KEY=$/m.test(i3S), 'shot: off again: no address, no key', JSON.stringify(task).slice(-300))

  // The team's sites (cp/src/sites.rs): the limit set by a superadmin, a
  // site added by an admin (the basic template committed, built, served by
  // the edge), its host kept from a new team, the limit, removed.
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, sites_max: 0 })
  check(r.status === 422 && /sites/.test(r.v.error), 'sites: a limit of 0 refused, 422')
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, sites_max: 2 })
  task = await waitTask(r.v?.task, BOSS_E)
  check(task.state === 'done' && /\[sites\]\nmax = 2/.test(sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)), 'sites: the limit by a commit', JSON.stringify(task).slice(-500))
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(r.v.sites_max === 2 && r.v.sites_max_set === 2 && Array.isArray(r.v.sites), 'sites: the limit shown', JSON.stringify({ s: r.v.sites, m: r.v.sites_max }))
  const sitesBefore = r.v.sites.length
  for (const [name, why] of [['main', /exists already|reserved/], ['Bad_Name', /site name/], ['preview', /reserved/]]) {
    r = await api('POST', '/v1/teams/acme/sites', { by: 'ana@acme.test', name })
    check(r.status === 422 && why.test(r.v.error), `sites: ${name} refused, 422`, JSON.stringify(r.v))
  }
  r = await api('POST', '/v1/teams/acme/sites', { by: 'max@acme.test', name: 'boutique' })
  check(r.status === 403, `sites: a member may not add one (${r.status})`)
  r = await api('POST', '/v1/teams/acme/sites', { by: 'ana@acme.test', name: 'boutique', title: 'La boutique' })
  task = await waitTask(r.v?.task)
  const siteToml = sh(`git --git-dir="${ORIGIN}" show main:sites/boutique/hugo.toml`)
  const dlog2 = readFileSync(p('docker.log'), 'utf8')
  const edge = () => readFileSync(join(DIR, 'edge/Caddyfile'), 'utf8')
  check(task.state === 'done' && /title = "La boutique"/.test(siteToml) && sh(`git --git-dir="${ORIGIN}" log -1 --format='%an %s' main`).trim() === 'ana@acme.test site boutique added' && /mcp-site.*build-live/.test(dlog2),
    'sites: added by a commit of the admin, then built', JSON.stringify(task).slice(-600))
  check(/boutique-acme\.[^ ]+ \{[^}]*live-boutique\/current/.test(edge()), 'sites: the edge serves boutique-acme from live-boutique', edge().slice(0, 400))
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(r.v.sites.length === sitesBefore + 1 && r.v.sites.some((x) => x.name === 'boutique' && /^https:\/\/boutique-acme\./.test(x.url)) && r.v.history[0]?.action === 'site.add', 'sites: listed with its address, history', JSON.stringify(r.v.sites))
  r = await api('POST', '/v1/teams', { by: BOSS_E, id: 'boutique-acme', name: 'X', domain: 'x.test' })
  check(r.status === 422 && /already the site boutique of the team acme/.test(r.v.error), 'sites: a new team cannot take a site\'s host, 422', JSON.stringify(r.v))
  if (sitesBefore + 1 >= 2) {
    r = await api('POST', '/v1/teams/acme/sites', { by: 'ana@acme.test', name: 'shop' })
    check(r.status === 422 && /limit is 2/.test(r.v.error), 'sites: over the limit, 422', JSON.stringify(r.v))
  }
  r = await api('POST', '/v1/teams/acme/sites/remove', { by: 'ana@acme.test', name: 'main' })
  check(r.status === 422 && /cannot be removed/.test(r.v.error), 'sites: main cannot be removed, 422')
  r = await api('POST', '/v1/teams/acme/sites/remove', { by: 'ana@acme.test', name: 'boutique' })
  task = await waitTask(r.v?.task)
  check(task.state === 'done' && !sh(`git --git-dir="${ORIGIN}" ls-tree -r --name-only main`).includes('sites/boutique/') && !/boutique-acme/.test(edge()) && sh(`git --git-dir="${ORIGIN}" log -1 --format=%s main`).trim() === 'site boutique removed',
    'sites: removed by a commit, the edge without it', JSON.stringify(task).slice(-600))

  // The operator's commands through the server.
  r = tryRun(() => laptop(['member', 'acme', 'add', 'zoe@acme.test', '--name', 'Zoé', '--remote']))
  check(r.ok && /customer\.toml: members: add zoe@acme\.test/.test(r.out) && sh(`git --git-dir="${ORIGIN}" log -1 --format=%an`).trim() === 'operator', '[deploy] cp: `wgd member … --remote` runs on the server', r.out)
  r = await laptopAsync(['byok', 'acme', 'set', '--remote'], GOOD)
  check(r.ok && existsSync(join(VAULT, 'wagudesk/acme/openrouter/byok.age')) && !existsSync(join(STORE, 'wagudesk/acme/openrouter/byok')), '[deploy] cp: `wgd byok … set` (key on stdin) into the vault, not gopass', r.out)
  r = tryRun(() => laptop(['secrets', 'export']))
  check(r.ok && readFileSync(join(STORE, 'wagudesk/acme/openrouter/byok'), 'utf8').trim() === GOOD && existsSync(join(STORE, 'wagudesk/acme/mcp/cy')) && /unchanged/.test(r.out), 'export: the vault back into gopass (only what differs)', r.out)
  r = await laptopAsync(['byok', 'acme', 'remove', '--remote'])
  check(r.ok, 'byok remove through the server', r.out)

  // GitHub #24 (BACKLOG 22): the team's own OpenAI-compatible endpoint, a
  // fake local server (Ollama-like): the key, the model, tool calls, images
  // checked before anything is kept.
  const i24Calls = []
  const i24Srv = http.createServer((req, res) => {
    let body = ''
    req.on('data', (d) => { body += d })
    req.on('end', () => {
      const send = (c, v) => { res.writeHead(c, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
      i24Calls.push(`${req.method} ${req.url}`)
      if (req.headers.authorization !== 'Bearer local-key-123') return send(401, { error: { message: 'bad key' } })
      if (req.method === 'GET' && req.url === '/v1/models') return send(200, { object: 'list', data: ['tooly', 'blind', 'texty', 'chatty'].map((id) => ({ id, object: 'model' })) })
      if (req.method !== 'POST' || req.url !== '/v1/chat/completions') return send(404, { error: { message: 'not found' } })
      const b = JSON.parse(body)
      const msg = (m) => send(200, { id: 'c1', object: 'chat.completion', model: b.model, choices: [{ index: 0, message: { role: 'assistant', ...m }, finish_reason: m.tool_calls ? 'tool_calls' : 'stop' }] })
      if (b.tools) {
        if (b.model === 'texty') return send(400, { error: { message: `registry.ollama.ai/library/${b.model} does not support tools` } })
        if (b.model === 'chatty') return msg({ content: 'pong wagudesk' })
        return msg({ content: '', tool_calls: [{ id: 'call_1', type: 'function', function: { name: 'ping', arguments: '{"word":"wagudesk"}' } }] })
      }
      const image = JSON.stringify(b.messages).includes('data:image/png;base64,')
      if (image && b.model === 'blind') return send(400, { error: { message: 'image input is not supported' } })
      return msg({ content: image ? 'Red.' : 'ok' })
    })
  })
  await new Promise((ok) => i24Srv.listen(0, '127.0.0.1', ok))
  const i24Url = `http://127.0.0.1:${i24Srv.address().port}/v1`
  const i24Set = (key, url, model) => laptopAsync(['byok', 'acme', 'set-endpoint', '--remote'], `${key}\nurl: ${url}\nmodel: ${model}\n`)
  const i24Vault = join(VAULT, 'wagudesk/acme/llm/endpoint.age')
  const i24Env = () => readFileSync(join(DIR, 'customers/acme/customer.env'), 'utf8')
  r = await i24Set('wrong-key-999', i24Url, 'tooly')
  check(!r.ok && /refused the key \(HTTP 401/.test(r.out) && !existsSync(i24Vault), 'i24: a key the endpoint refuses: refused, nothing kept', r.out)
  r = await i24Set('local-key-123', i24Url, 'nope')
  check(!r.ok && /no model nope here \(it offers: tooly, blind, texty, chatty\)/.test(r.out) && !existsSync(i24Vault), 'i24: a model the endpoint does not offer: refused, with what it offers', r.out)
  r = await i24Set('local-key-123', i24Url, 'texty')
  check(!r.ok && /the model texty cannot call tools on this endpoint \(HTTP 400: registry\.ollama\.ai\/library\/texty does not support tools\)/.test(r.out) && /acts only through tools/.test(r.out) && !existsSync(i24Vault), 'i24: a model without tool calls: refused, the server\'s reason and what to do', r.out)
  r = await i24Set('local-key-123', i24Url, 'chatty')
  check(!r.ok && /answered in text instead of calling the test tool/.test(r.out) && !existsSync(i24Vault), 'i24: a model that answers in text instead of calling the tool: refused', r.out)
  const i24Before = i24Calls.length
  r = await i24Set('local-key-123', 'http://api.example.ai/v1', 'tooly')
  check(!r.ok && /plain http only to a private address/.test(r.out) && i24Calls.length === i24Before, 'i24: plain http to a public address: refused before any request', r.out)
  r = await i24Set('local-key-123', i24Url + '/', 'tooly')
  check(r.ok && /tool calls yes, images yes/.test(r.out) && age('wagudesk/acme/llm/endpoint').trim() === `local-key-123\nurl: ${i24Url}\nmodel: tooly\nvision: yes`, 'i24: a local model with tools and vision: checked and kept (vision: yes)', r.out)
  check(i24Env().includes(`LLM_BASE_URL=${i24Url}\n`) && i24Env().includes('LLM_MODEL=tooly\n') && i24Env().includes('VISION_MODEL=tooly\n') && i24Env().includes('LLM_OWN=1\n'), 'i24: applied on the server: its URL and model, images through it, LLM_OWN=1', i24Env())
  r = await i24Set('local-key-123', i24Url, 'blind')
  check(r.ok && /images no/.test(r.out) && /vision: no$/.test(age('wagudesk/acme/llm/endpoint').trim()) && i24Env().includes('VISION_MODEL=none\n') && i24Env().includes('LLM_MODEL=blind\n'), 'i24: a model that cannot read images: kept, images off (VISION_MODEL=none)', [r.out, i24Env()])
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(r.v.endpoint?.host === `127.0.0.1:${i24Srv.address().port}` && r.v.endpoint.model === 'blind' && r.v.endpoint.vision === false && !JSON.stringify(r.v).includes('local-key-123') && r.v.history[0]?.action === 'byok.set' && /images no/.test(r.v.history[0]?.detail ?? ''), 'i24: the team API says where the requests go (host, model), never the key; the history', JSON.stringify({ e: r.v.endpoint, h: r.v.history[0] }))
  r = await laptopAsync(['byok', 'acme', 'remove', '--remote'])
  check(r.ok && !existsSync(i24Vault) && i24Env().includes('LLM_OWN=\n') && !i24Env().includes('LLM_OWN=1') && !i24Env().includes(i24Url), 'i24: removed: back on wagudesk\'s provider, LLM_OWN off', i24Env())
  i24Srv.close()

  // ---------- the team's own AI providers (docs/developers/llm-providers.md) ----------
  // A fake OpenAI-compatible server (/oa/v1) and a fake Anthropic (/an/v1).
  const OA_KEY = 'oa-key-' + randomBytes(6).toString('hex'), AN_KEY = 'an-key-' + randomBytes(6).toString('hex')
  const aiCalls = []
  const aiSrv = http.createServer((req, res) => {
    let body = ''
    req.on('data', (d) => { body += d })
    req.on('end', () => {
      const send = (c, v) => { res.writeHead(c, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
      const b = body ? JSON.parse(body) : {}
      if (req.url.startsWith('/an/v1/')) {
        aiCalls.push(`an ${req.method} ${req.url.split('?')[0]}`)
        if (req.headers['x-api-key'] !== AN_KEY || !req.headers['anthropic-version']) return send(401, { type: 'error', error: { type: 'authentication_error', message: 'invalid x-api-key' } })
        if (req.method === 'GET' && req.url.startsWith('/an/v1/models')) return send(200, { data: [{ id: 'claude-test-5', type: 'model' }] })
        if (req.method === 'POST' && req.url === '/an/v1/messages') {
          if (b.tools) return send(200, { content: [{ type: 'tool_use', id: 't1', name: 'ping', input: { word: 'wagudesk' } }], stop_reason: 'tool_use' })
          const image = JSON.stringify(b.messages).includes('"type":"image"')
          return send(200, { content: [{ type: 'text', text: image ? 'Red' : 'ok' }] })
        }
        return send(404, { error: { message: 'not found' } })
      }
      aiCalls.push(`oa ${req.method} ${req.url} ${b.model ?? ''}${JSON.stringify(b.messages ?? '').includes('input_audio') ? ' audio' : ''}`)
      if (req.headers.authorization !== `Bearer ${OA_KEY}`) return send(401, { error: { message: 'bad key' } })
      if (req.method === 'GET' && req.url === '/oa/v1/models') return send(200, { data: ['tooly', 'blind', 'texty', 'eary', 'text-embedding-x'].map((id) => ({ id })) })
      if (req.method !== 'POST' || req.url !== '/oa/v1/chat/completions') return send(404, { error: { message: 'not found' } })
      const msg = (m) => send(200, { choices: [{ index: 0, message: { role: 'assistant', ...m } }] })
      const s = JSON.stringify(b.messages)
      if (b.tools) return b.model === 'texty' ? send(400, { error: { message: 'tools are not supported' } }) : msg({ content: '', tool_calls: [{ id: 'c1', type: 'function', function: { name: 'ping', arguments: '{"word":"wagudesk"}' } }] })
      if (s.includes('input_audio')) return b.model === 'eary' ? msg({ content: '' }) : send(400, { error: { message: 'audio input is not supported' } })
      if (s.includes('data:image/png')) return b.model === 'blind' || b.model === 'eary' ? send(400, { error: { message: 'image input is not supported' } }) : msg({ content: 'Red.' })
      return msg({ content: 'ok' })
    })
  })
  await new Promise((ok) => aiSrv.listen(0, '127.0.0.1', ok))
  const AI = `http://127.0.0.1:${aiSrv.address().port}`
  const aiVault = (pid) => join(VAULT, `wagudesk/acme/llm/${pid}.age`)
  const wsToml = () => sh(`git --git-dir="${ORIGIN}" show main:customer.toml`)
  const cEnv = () => readFileSync(join(DIR, 'customers/acme/customer.env'), 'utf8')
  const envOf = (k) => (cEnv().match(new RegExp(`^${k}=(.*)$`, 'm')) ?? [])[1]
  const keysEnv = join(DIR, 'customers/acme/llm-keys.env')
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(r.v.ai?.allowed === false && r.v.ai.active === false && r.v.ai.presets?.length === 11 && r.v.ai.presets.some((x) => x.kind === 'anthropic' && x.protocol === 'anthropic') && r.v.own_llm === false, 'ai: not allowed by default, the presets listed, wagudesk\'s credit', JSON.stringify(r.v.ai).slice(0, 300))
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'oa', kind: 'openai-compatible', url: `${AI}/oa/v1`, key: OA_KEY })
  check(r.status === 422 && /^ai notallowed/.test(r.v.error), 'ai: a provider while BYOK is not allowed: 422', JSON.stringify(r.v))
  r = await api('POST', '/v1/teams/acme/settings', { by: 'ana@acme.test', byok: true })
  check(r.status === 403, 'ai: « BYOK autorisé » is a superadmin\'s', r.status)
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, byok: 'yes' })
  check(r.status === 422, 'ai: byok must be true or false')
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, byok: true })
  task = await waitTask(r.v?.task, BOSS_E)
  check(task.state === 'done' && /\[llm\][^[]*byok = true/.test(wsToml()), 'ai: a superadmin allows it ([llm] byok = true, committed)', JSON.stringify(task).slice(-400))
  // Checked before any task.
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'Bad_Id', kind: 'openai', key: 'x' })
  check(r.status === 422 && /^ai id/.test(r.v.error), 'ai: an invalid provider id: 422', JSON.stringify(r.v))
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'x', kind: 'nope', key: 'x' })
  check(r.status === 422 && /^ai kind/.test(r.v.error), 'ai: an unknown kind: 422')
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'pub', kind: 'openai-compatible', url: 'http://api.example.ai/v1', key: 'x' })
  check(r.status === 422 && /^ai url/.test(r.v.error) && /plain http only to a private address/.test(r.v.error), 'ai: plain http to a public address: 422', JSON.stringify(r.v))
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'mi', kind: 'mistral' })
  check(r.status === 422 && /^ai key/.test(r.v.error), 'ai: a preset without its key: 422')
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'inf', kind: 'infomaniak', key: 'k' })
  check(r.status === 422 && /^ai url/.test(r.v.error), 'ai: Infomaniak needs its URL: 422')
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'zoe@acme.test', id: 'oa', kind: 'openai-compatible', url: `${AI}/oa/v1`, key: OA_KEY })
  check(r.status === 403, 'ai: a member may not add a provider')
  // A key the provider refuses: nothing kept.
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'oa', kind: 'openai-compatible', url: `${AI}/oa/v1`, key: 'wrong-key-1' })
  task = await waitTask(r.v?.task)
  check(task.state === 'failed' && /refused the key \(HTTP 401/.test(task.error) && !existsSync(aiVault('oa')) && !/llm\.providers/.test(wsToml()), 'ai: a refused key: failed, nothing kept nor committed', JSON.stringify(task))
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'oa', kind: 'openai-compatible', url: `${AI}/oa/v1/`, key: OA_KEY })
  task = await waitTask(r.v?.task)
  const head1 = sh(`git --git-dir="${ORIGIN}" log -1 --format='%an|%s'`).trim()
  check(task.state === 'done' && age('wagudesk/acme/llm/oa').trim() === OA_KEY && head1 === 'ana@acme.test|ai: provider oa (openai-compatible)' && wsToml().includes(`[[llm.providers]]\nid = "oa"\nkind = "openai-compatible"\nurl = "${AI}/oa/v1"`) && !wsToml().includes(OA_KEY), 'ai: provider checked, its key in the vault (never in customer.toml), committed by the admin', JSON.stringify({ task, head1 }))
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'claude', kind: 'anthropic', url: `${AI}/an/v1`, key: AN_KEY })
  task = await waitTask(r.v?.task)
  check(task.state === 'done' && age('wagudesk/acme/llm/claude').trim() === AN_KEY && aiCalls.includes('an GET /an/v1/models'), 'ai: an Anthropic provider (x-api-key, its model list)', JSON.stringify(task))
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  const oa = r.v.ai.providers.find((x) => x.id === 'oa')
  check(oa?.key_set === true && oa.check?.ok === true && oa.check.models === 5 && oa.host === `127.0.0.1:${aiSrv.address().port}` && r.v.ai.providers.length === 2 && !JSON.stringify(r.v).includes(OA_KEY) && !JSON.stringify(r.v).includes(AN_KEY) && r.v.history[0]?.action === 'ai.provider.set' && r.v.history.some((h) => h.action === 'ai.provider.set' && !h.ok),
    'ai: the providers listed (key kept, last check), never a key; the history (the failure too)', JSON.stringify(r.v.ai.providers))
  // The models, listed by the server with the stored key.
  r = await api('GET', '/v1/teams/acme/ai/models?by=ana@acme.test&provider=oa')
  check(r.status === 200 && r.v.listed === true && r.v.models.map((m) => m.id).join(',') === 'blind,eary,texty,tooly' && !JSON.stringify(r.v).includes(OA_KEY), 'ai: the provider\'s models (chat ones only), no key', JSON.stringify(r.v))
  r = await api('GET', '/v1/teams/acme/ai/models?by=ana@acme.test&provider=claude')
  check(r.v.models?.[0]?.id === 'claude-test-5' && r.v.models[0].tools === true && r.v.models[0].vision === true, 'ai: Anthropic\'s models, with the known capabilities', JSON.stringify(r.v))
  r = await api('GET', '/v1/teams/acme/ai/models?by=zoe@acme.test&provider=oa')
  check(r.status === 403, 'ai: a member may not list the models')
  r = await api('GET', '/v1/teams/acme/ai/models?by=ana@acme.test&provider=nope')
  check(r.status === 422 && /^ai noprovider/.test(r.v.error), 'ai: models of an unknown provider: 422')
  // Usages: checked before they are kept.
  r = await api('POST', '/v1/teams/acme/ai/usage', { by: 'ana@acme.test', chat: 'nope:x' })
  check(r.status === 422 && /^ai usage/.test(r.v.error), 'ai: a usage on an unknown provider: 422')
  r = await api('POST', '/v1/teams/acme/ai/usage', { by: 'ana@acme.test', chat: '', images: 'oa:tooly' })
  check(r.status === 422 && /chat model is required/.test(r.v.error), 'ai: no chat model: 422')
  r = await api('POST', '/v1/teams/acme/ai/usage', { by: 'ana@acme.test', chat: 'oa:texty' })
  task = await waitTask(r.v?.task)
  check(task.state === 'failed' && /^ai tools: chat: the model texty cannot call tools/.test(task.error) && !/llm\.usage/.test(wsToml()) && envOf('LLM_OWN') === '', 'ai: a chat model without tool calls: refused, nothing changed', JSON.stringify(task))
  r = await api('POST', '/v1/teams/acme/ai/usage', { by: 'ana@acme.test', chat: 'oa:tooly', images: 'oa:blind' })
  task = await waitTask(r.v?.task)
  check(task.state === 'failed' && /^ai vision: images: the model blind/.test(task.error) && !/llm\.usage/.test(wsToml()), 'ai: an images model that cannot read images: refused', JSON.stringify(task))
  r = await api('POST', '/v1/teams/acme/ai/usage', { by: 'ana@acme.test', chat: 'oa:tooly', dictation: 'oa:tooly' })
  task = await waitTask(r.v?.task)
  check(task.state === 'failed' && /^ai audio: dictation/.test(task.error), 'ai: a dictation model that takes no audio: refused', JSON.stringify(task))
  const dock0 = readFileSync(p('docker.log'), 'utf8').length
  r = await api('POST', '/v1/teams/acme/ai/usage', { by: 'ana@acme.test', chat: 'claude:claude-test-5', images: 'claude:claude-test-5', dictation: 'oa:eary', tasks: ['oa:tooly', 'claude:claude-test-5'], fallback: 'oa:tooly' })
  task = await waitTask(r.v?.task)
  check(task.state === 'done' && /\[llm\.usage\]\nchat = "claude:claude-test-5"\nimages = "claude:claude-test-5"\ndictation = "oa:eary"\ntasks = \["oa:tooly", "claude:claude-test-5"\]\nfallback = "oa:tooly"/.test(wsToml()) && aiCalls.some((c) => c === 'oa POST /oa/v1/chat/completions eary audio'), 'ai: usages checked (tool calls, image, audio) and committed', JSON.stringify(task).slice(-600))
  // The contract between wgd-cp and the agent.
  const provs = JSON.parse(envOf('AGENT_LLM_PROVIDERS') || 'null'), usage = JSON.parse(envOf('AGENT_LLM_USAGE') || 'null'), vis = JSON.parse(envOf('VISION_PROVIDER') || 'null')
  check(isDeepStrictEqual(provs, [{ id: 'oa', kind: 'openai-compatible', url: `${AI}/oa/v1`, region: null, api_version: null }, { id: 'claude', kind: 'anthropic', url: `${AI}/an/v1`, region: null, api_version: null }]), 'contract: AGENT_LLM_PROVIDERS, no key, url filled', envOf('AGENT_LLM_PROVIDERS'))
  check(isDeepStrictEqual(usage, { chat: 'claude:claude-test-5', images: 'claude:claude-test-5', dictation: 'oa:eary', tasks: ['oa:tooly', 'claude:claude-test-5'], fallback: 'oa:tooly' }), 'contract: AGENT_LLM_USAGE', envOf('AGENT_LLM_USAGE'))
  check(vis?.id === 'claude' && vis.kind === 'anthropic' && vis.url === `${AI}/an/v1` && vis.model === 'claude-test-5', 'contract: VISION_PROVIDER for mcp-site (the images provider and model)', envOf('VISION_PROVIDER'))
  const senv2 = readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8')
  check(readFileSync(keysEnv, 'utf8') === `LLM_KEY_OA=${OA_KEY}\nLLM_KEY_CLAUDE=${AN_KEY}\n` && (statSync(keysEnv).mode & 0o777) === 0o600 && envOf('LLM_KEYS_ENV') === keysEnv && !cEnv().includes(OA_KEY) && !cEnv().includes(AN_KEY), 'contract: LLM_KEY_<ID> in llm-keys.env (0600, the agent\'s env_file), no key in customer.env', cEnv())
  check(senv2.includes(`VISION_API_KEY=${AN_KEY}\n`) && senv2.includes(`LLM_API_KEY=${AN_KEY}\n`) && envOf('LLM_OWN') === '1' && envOf('LLM_BASE_URL') === `${AI}/an/v1` && envOf('LLM_MODEL') === 'claude-test-5' && envOf('VISION_MODEL') === 'claude-test-5' && envOf('AGENT_LLM_MODELS') === '', 'contract: VISION_API_KEY; the LLM slot on the chat provider (LLM_OWN=1, no wagudesk models)', cEnv())
  check(readFileSync(p('docker.log'), 'utf8').slice(dock0).includes('up -d --no-build --no-deps agent mcp-site mcp-llm'), 'ai: agent, mcp-site, mcp-llm recreated')
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(r.v.ai.active === true && r.v.own_llm === true && r.v.ai.providers.find((x) => x.id === 'oa').used_by.join(',') === 'dictation,tasks,fallback' && r.v.ai.models['oa:tooly']?.tools === true && r.v.history[0]?.action === 'ai.usage', 'ai: in use, wagudesk\'s credit off (as BYOK for wgd-llm), which usages each serves, the checks', JSON.stringify(r.v.ai).slice(0, 600))
  check(!serveErr.includes(OA_KEY) && !serveErr.includes(AN_KEY), 'ai: the keys in no log')
  // A provider in use cannot go; a test changes nothing.
  r = await api('POST', '/v1/teams/acme/ai/providers/remove', { by: 'ana@acme.test', id: 'oa' })
  check(r.status === 422 && /^ai inuse: oa is used for dictation, tasks, fallback/.test(r.v.error), 'ai: a provider in use cannot be removed', JSON.stringify(r.v))
  const before = wsToml()
  r = await api('POST', '/v1/teams/acme/ai/test', { by: 'ana@acme.test', provider: 'oa', model: 'blind' })
  task = await waitTask(r.v?.task)
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(task.state === 'done' && r.v.ai.models['oa:blind']?.tools === true && r.v.ai.models['oa:blind'].vision === false && r.v.ai.models['oa:blind'].audio === false && wsToml() === before && r.v.history[0]?.action === 'ai.test', 'ai: a test notes what the model can do, nothing else changes', JSON.stringify(r.v.ai.models))
  // The key replaced (same settings): no commit, the agent gets it.
  const head2 = sh(`git --git-dir="${ORIGIN}" rev-parse HEAD`).trim()
  r = await api('POST', '/v1/teams/acme/ai/providers', { by: 'ana@acme.test', id: 'oa', kind: 'openai-compatible', url: `${AI}/oa/v1`, key: 'wrong-again' })
  task = await waitTask(r.v?.task)
  check(task.state === 'failed' && age('wagudesk/acme/llm/oa').trim() === OA_KEY && readFileSync(keysEnv, 'utf8').includes(`LLM_KEY_OA=${OA_KEY}`), 'ai: a wrong new key: refused, the old one kept and in use')
  // Back to wagudesk: providers kept, unused; the credit again.
  r = await api('POST', '/v1/teams/acme/ai/wagudesk', { by: 'ana@acme.test' })
  task = await waitTask(r.v?.task)
  check(task.state === 'done' && !/llm\.usage/.test(wsToml()) && /id = "oa"/.test(wsToml()) && sh(`git --git-dir="${ORIGIN}" rev-parse HEAD~1`).trim() === head2 && envOf('AGENT_LLM_PROVIDERS') === '' && envOf('AGENT_LLM_USAGE') === '' && envOf('VISION_PROVIDER') === '' && envOf('LLM_OWN') === '' && readFileSync(keysEnv, 'utf8') === '' && readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8').includes('LLM_API_KEY=sk-or-v1-managed\n') && readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8').includes('VISION_API_KEY=\n'),
    'ai: back to wagudesk\'s credit: usages gone, providers kept, the contract\'s variables empty, the managed key', cEnv())
  r = await api('POST', '/v1/teams/acme/ai/wagudesk', { by: 'ana@acme.test' })
  check(r.status === 422 && /^ai nochange/.test(r.v.error), 'ai: back to wagudesk twice: 422')
  r = await api('GET', '/v1/teams/acme?by=ana@acme.test')
  check(r.v.ai.active === false && r.v.own_llm === false && r.v.ai.providers.length === 2, 'ai: not in use, the providers still listed')
  // In use again (checks already passed are not run again), then the superadmin takes BYOK away: the credit at once.
  const calls0 = aiCalls.length
  r = await api('POST', '/v1/teams/acme/ai/usage', { by: 'ana@acme.test', chat: 'oa:tooly' })
  task = await waitTask(r.v?.task)
  check(task.state === 'done' && envOf('LLM_MODEL') === 'tooly' && envOf('VISION_MODEL') === 'none' && envOf('VISION_PROVIDER') === '' && aiCalls.length === calls0, 'ai: in use again, the passed check not repeated; no images usage: VISION_MODEL=none', JSON.stringify({ task, calls: aiCalls.slice(calls0) }))
  r = await api('POST', '/v1/teams/acme/settings', { by: BOSS_E, byok: false })
  task = await waitTask(r.v?.task, BOSS_E)
  check(task.state === 'done' && !/byok = true/.test(wsToml()) && /\[llm\.usage\]/.test(wsToml()) && envOf('AGENT_LLM_PROVIDERS') === '' && envOf('LLM_OWN') === '' && readFileSync(keysEnv, 'utf8') === '', 'ai: BYOK no longer allowed: wagudesk\'s credit at once (redeployed), the configuration kept', JSON.stringify(task).slice(-300))
  r = await api('POST', '/v1/teams/acme/ai/usage', { by: 'ana@acme.test', chat: 'oa:tooly' })
  check(r.status === 422 && /^ai notallowed/.test(r.v.error), 'ai: usages refused while not allowed')
  // The CLI, through the server: allowed again, a provider removed once unused.
  r = await laptopAsync(['team', 'acme', 'set', '--byok', 'on', '--remote'])
  check(r.ok && /byok = true/.test(wsToml()), '[deploy] cp: `wgd team … set --byok on`', r.out)
  r = await laptopAsync(['ai', 'acme', 'wagudesk', '--remote'])
  check(r.ok && !/llm\.usage/.test(wsToml()), '[deploy] cp: `wgd ai … wagudesk` through the server', r.out)
  r = await laptopAsync(['ai', 'acme', 'provider-remove', 'oa', '--remote'])
  check(r.ok && !/id = "oa"/.test(wsToml()) && !existsSync(aiVault('oa')) && existsSync(aiVault('claude')), '[deploy] cp: `wgd ai … provider-remove` (its key gone, the other kept)', r.out)
  r = await laptopAsync(['ai', 'acme', 'models', 'claude'])
  check(r.ok && JSON.parse(r.out.slice(r.out.indexOf('{'))).models?.[0]?.id === 'claude-test-5', '[deploy] cp: `wgd ai … models` (always on the server: its vault)', r.out)

  // ---------- the pages (wgd-auth) ----------
  const AUTH_KEY = randomBytes(32)
  const AUTH = `http://127.0.0.1:${authPort}`
  auth = spawn(AUTH_BIN, [], {
    env: {
      ...process.env, AUTH_LISTEN: `127.0.0.1:${authPort}`, AUTH_PUBLIC_URL: AUTH, AUTH_KEY: AUTH_KEY.toString('hex'),
      AUTH_PROVIDERS: Buffer.from(JSON.stringify([{ id: 'test', name: 'Test', issuer: 'http://127.0.0.1:9', client_id: 'x', client_secret: 'y' }])).toString('base64'),
      AUTH_UI_DIR: resolve('ui/auth/build'), AUTH_USERS_FILE: join(DIR, 'auth/users.json'), CP_URL: CP, CP_KEY: KEY, RUST_LOG: 'warn',
    },
    stdio: ['ignore', 'inherit', 'inherit'],
  })
  for (let i = 0; i < 100; i++) { try { if ((await fetch(AUTH + '/health')).ok) break } catch {} await sleep(100) }
  // wgd-auth reaches wgd-cp (checked by `wgd release`): /v1/ping, behind the key.
  let hc = await fetch(AUTH + '/health/cp')
  check(hc.status === 200 && (await hc.text()) === 'ok', 'wgd-auth /health/cp: wgd-cp answers it')
  hc = await fetch(CP + '/v1/ping')
  check(hc.status === 401, 'wgd-cp /v1/ping: not without the key', hc.status)
  const sso = (e, n) => {
    const payload = b64u(JSON.stringify({ e, n, exp: Math.floor(Date.now() / 1000) + 3600 }))
    return `wgd_sso=${payload}.${createHmac('sha256', AUTH_KEY).update(`sso.${payload}`).digest('base64url')}`
  }
  const ANA = sso('ana@acme.test', 'Ana'), ZOE = sso('zoe@acme.test', 'Zoé'), BOSS = sso('boss@wagudesk.example', 'Boss')
  const getJ = async (path, cookie) => { const r = await fetch(AUTH + path, { headers: { Cookie: cookie } }); return { status: r.status, v: await r.json().catch(() => null) } }
  const act = async (path, cookie, token, body) => {
    const r = await fetch(AUTH + path, { method: 'POST', headers: { Cookie: cookie, 'Content-Type': 'application/json', 'X-Wgd-Token': token ?? '' }, body: JSON.stringify(body) })
    return { status: r.status, v: await r.json().catch(() => null) }
  }
  let d = (await getJ('/api/team/acme', ANA)).v
  check(d?.cp_on && d.cp?.members?.some((m) => m.email === 'zoe@acme.test') && d.cp.byok_possible === true && d.cp.byok === false && d.cp.domains === '@acme.test', 'team page: members from wgd-cp, BYOK possible, the domains', JSON.stringify(d).slice(0, 400))
  check(d.cp.history?.some((h) => h.action === 'member.add'), 'team page: the history from wgd-cp')
  const t = d.token
  let res = await act('/api/team/acme/members', ZOE, t, { email: 'dan@acme.test', name: 'Dan', role: 'member' })
  check(res.status === 403, `a member: 403 (${res.status})`)
  writeFileSync(p('slow'), '')
  res = await act('/api/team/acme/members', ANA, t, { email: 'dan@acme.test', name: 'Dan', role: 'member' })
  const added = res.v?.task
  check(res.status === 202 && added > 0, 'add: accepted, a task', JSON.stringify(res))
  d = (await getJ('/api/team/acme', ANA)).v
  check(d.cp.task?.id === added && d.cp.task.state === 'running' && d.cp.task.action === 'member.add', 'while it runs: the task, running')
  res = await act('/api/team/acme/members/remove', ANA, t, { email: 'zoe@acme.test' })
  check(res.status === 409 && res.v?.error === 'busy', `one change at a time: busy (${res.status})`)
  rmSync(p('slow'))
  for (let i = 0; i < 60 && d.cp.task?.state === 'running'; i++) { await sleep(200); d = (await getJ('/api/team/acme', ANA)).v }
  check(d.cp.task?.state === 'done' && d.cp.members.some((m) => m.email === 'dan@acme.test'), 'done: the member listed')
  res = await act('/api/team/acme/byok', ANA, t, { key: BAD })
  check(res.status === 202, `BYOK: accepted (${res.status})`)
  for (let i = 0; i < 60 && d.cp.task?.id !== res.v.task || d.cp.task?.state === 'running'; i++) { await sleep(200); d = (await getJ('/api/team/acme', ANA)).v }
  check(d.cp.task?.state === 'failed' && /OpenRouter/.test(d.cp.task.error) && !JSON.stringify(d).includes(BAD) && d.cp.byok === false, 'BYOK refused: OpenRouter said no, the key not shown', JSON.stringify(d.cp.task))
  d = (await getJ('/api/admin?team=acme', BOSS)).v
  check(d.team?.cp?.members?.length >= 3 && d.team.token && d.token !== d.team.token, 'superadmin page: the same data, a team token too')
  res = await act('/api/team/acme/members/role', BOSS, d.token, { email: 'dan@acme.test', role: 'admin' })
  check(res.v?.error === 'expired', "superadmin: the admin token is not a team's")
  res = await act('/api/team/acme/members/role', BOSS, d.team.token, { email: 'dan@acme.test', role: 'admin' })
  check(res.status === 202 && res.v?.task > 0, 'superadmin: role change, a task', JSON.stringify(res))
  // Members' GitHub accounts: collaborators of the team's repo.
  const done = async () => { for (let i = 0; i < 80; i++) { d = (await getJ('/api/team/acme', ANA)).v; if (d.cp.task?.state !== 'running') return d.cp.task; await sleep(150) } }
  await done()
  res = await act('/api/team/acme/members/github', ANA, t, { email: 'zoe@acme.test', github: 'ghost-nobody' })
  check(res.status === 422 && res.v?.error === 'ghuser', 'GitHub: an account that does not exist, refused at once', JSON.stringify(res))
  res = await act('/api/team/acme/members/github', ANA, t, { email: 'zoe@acme.test', github: '-bad-' })
  check(res.v?.error === 'ghlogin', 'GitHub: an invalid login, refused at once')
  res = await act('/api/team/acme/members/github', ZOE, t, { email: 'zoe@acme.test', github: 'zoe-gh' })
  check(res.status === 403, `GitHub: a member cannot (${res.status})`)
  res = await act('/api/team/acme/members/github', ANA, t, { email: 'zoe@acme.test', github: 'Zoe-GH' })
  let gt = await done()
  let zoe = d.cp.members.find((m) => m.email === 'zoe@acme.test')
  check(res.status === 202 && gt?.state === 'done' && gt.action === 'member.github' && [...gh.invites.values()].includes('zoe-gh') && zoe?.github === 'Zoe-GH' && zoe.github_state === 'invited', 'GitHub: zoe invited (write), shown as invited', JSON.stringify({ gt, zoe, inv: [...gh.invites.values()] }))
  check(d.cp.github?.repo === 'wagudesk/ws-acme' && !d.cp.github.error, 'GitHub: the repo named on the page')
  accept('zoe-gh')
  res = await act('/api/team/acme/members', ANA, t, { email: 'eve@other.test', name: 'Eve', role: 'member', github: 'eve-gh' })
  gt = await done()
  zoe = d.cp.members.find((m) => m.email === 'zoe@acme.test')
  const eve = d.cp.members.find((m) => m.email === 'eve@other.test')
  check(gt?.state === 'done' && eve?.github === 'eve-gh' && eve.github_state === 'invited' && zoe.github_state === 'member', 'GitHub: a new member (address outside the domain) with an account invited; zoe accepted: member', JSON.stringify({ gt, eve, zoe }))
  res = await act('/api/team/acme/members/remove', ANA, t, { email: 'eve@other.test' })
  gt = await done()
  check(gt?.state === 'done' && ![...gh.invites.values()].includes('eve-gh'), "GitHub: eve removed from the team: her invitation cancelled")
  res = await act('/api/team/acme/members/github', ANA, t, { email: 'zoe@acme.test', github: '' })
  gt = await done()
  check(gt?.state === 'done' && !gh.collabs.has('zoe-gh') && gh.collabs.has('org-bot') && !d.cp.members.find((m) => m.email === 'zoe@acme.test').github, 'GitHub: zoe without an account: access taken away; org-bot (added by hand) kept', JSON.stringify([...gh.collabs]))
  // An account that already had access (an owner, added by hand) named as a
  // member's: never invited, so never taken away when the member lets it go.
  res = await act('/api/team/acme/members/github', ANA, t, { email: 'zoe@acme.test', github: 'org-bot' })
  gt = await done()
  zoe = d.cp.members.find((m) => m.email === 'zoe@acme.test')
  check(gt?.state === 'done' && zoe?.github_state === 'member' && ![...gh.invites.values()].includes('org-bot'), 'GitHub: zoe names an account already on the repo: no invitation, shown as member', JSON.stringify({ gt, zoe }))
  res = await act('/api/team/acme/members/github', ANA, t, { email: 'zoe@acme.test', github: '' })
  gt = await done()
  check(gt?.state === 'done' && gh.collabs.has('org-bot'), 'GitHub: zoe lets it go: org-bot keeps its access (wgd did not invite it)', JSON.stringify([...gh.collabs]))
  res = await act('/api/team/acme/members/github', ANA, t, { email: 'zoe@acme.test', github: 'org-owner' })
  gt = await done()
  const ghState = JSON.parse(readFileSync(join(SERVER, '.data/customers/acme/github.json'), 'utf8'))
  check(gt?.state === 'done' && ![...gh.invites.values()].includes('org-owner') && !ghState.managed.includes('org-owner'), "GitHub: an org owner named: GitHub answers 204, not managed by wgd", JSON.stringify(ghState))
  res = await act('/api/team/acme/members/github', ANA, t, { email: 'zoe@acme.test', github: '' })
  gt = await done()
  // The superadmin page: a new team, a team's settings; the team page: secrets.
  d = (await getJ('/api/team/acme', ANA)).v
  check(d.cp.secrets?.some((x) => x.kind === 'mail' && x.account === 'contact' && x.set === true) && !JSON.stringify(d).includes('from-the-laptop'), 'team page: the secrets, set or not, never their value')
  res = await act('/api/team/acme/secrets', ZOE, t, { kind: 'dns', value: 'x' })
  check(res.status === 403, `team page: a member may not set a secret (${res.status})`)
  res = await act('/api/team/acme/secrets', ANA, t, { kind: 'mail', account: 'nope', value: 'x' })
  check(res.status === 422 && res.v?.error === 'slot', 'team page: an unknown secret, its code', JSON.stringify(res))
  res = await act('/api/team/acme/secrets', ANA, t, { kind: 'dns', value: 'page-token ' })
  gt = await done()
  check(res.status === 202 && gt?.state === 'done' && readFileSync(join(DIR, 'customers/acme/secrets.env'), 'utf8').includes('DNS_TOKEN=page-token \n'), 'team page: DNS token set (as given)', JSON.stringify(gt))
  let ad = (await getJ('/api/admin?team=acme', BOSS)).v
  res = await act('/api/admin/create', ANA, ad.token, { id: 'gamma', name: 'Gamma', domain: 'gamma.test' })
  check(res.status === 403, `superadmin page: a team admin may not create (${res.status})`)
  res = await act('/api/admin/create', BOSS, ad.token, { id: 'beta', name: 'B', domain: 'b.test' })
  check(res.status === 422 && res.v?.error === 'teamexists', 'superadmin page: an existing team, its code', JSON.stringify(res))
  res = await act('/api/admin/create', BOSS, ad.token, { id: 'gamma', name: 'Gamma', domain: 'gamma.test', admin_email: 'gil@gamma.test', admin_name: 'Gil' })
  check(res.status === 202 && res.v?.task > 0 && res.v.team === 'gamma', 'superadmin page: create, a task', JSON.stringify(res))
  for (let i = 0; i < 100; i++) { ad = (await getJ(`/api/admin?team=acme&task=${res.v.task}`, BOSS)).v; if (ad.task?.state && ad.task.state !== 'running') break; await sleep(150) }
  check(ad.task?.state === 'done' && ad.task.action === 'team.create' && ad.task.team === 'gamma', 'superadmin page: the creation followed to its end', JSON.stringify(ad.task).slice(-600))
  for (let i = 0; i < 40; i++) { ad = (await getJ('/api/admin?team=gamma', BOSS)).v; if (ad.team?.id === 'gamma') break; await sleep(250) }
  check(ad.teams.some((x) => x.id === 'gamma') && ad.team?.id === 'gamma' && ad.team.cp?.members?.[0]?.email === 'gil@gamma.test', 'superadmin page: the new team listed, its admin', JSON.stringify(ad.teams.map((x) => x.id)))
  res = await act('/api/admin/settings', BOSS, ad.token, { team: 'gamma', modules: { dns: true } })
  for (let i = 0; i < 100; i++) { ad = (await getJ('/api/admin?team=gamma', BOSS)).v; if (ad.team?.cp?.task?.state !== 'running') break; await sleep(150) }
  check(res.status === 202 && ad.team.cp.task?.action === 'team.settings' && ad.team.cp.task.state === 'done' && ad.team.cp.modules.dns === true, 'superadmin page: a module turned on, deployed again', JSON.stringify(ad.team.cp.task).slice(-500))
  res = await act('/api/admin/settings', BOSS, ad.token, { team: 'gamma', monthly_usd: 0 })
  check(res.status === 422 && res.v?.error === 'monthly', 'superadmin page: an invalid allowance, its code', JSON.stringify(res))
  res = await act('/api/admin/settings', ANA, ad.token, { team: 'acme', name: 'Nope' })
  check(res.status === 403, 'superadmin page: settings, superadmins only')

  const ws = readFileSync(join(SERVER, '.data/customers/acme/ws/customer.toml'), 'utf8')
  check(!/github/.test(ws) && /members: zoe@acme\.test: no GitHub account/.test(sh(`git -C ${join(SERVER, '.data/customers/acme/ws')} log -1 --format=%s`)), 'GitHub: customer.toml and its commit follow')
  // The team's own AI providers through the pages (wgd-auth's routes).
  const GIL = sso('gil@gamma.test', 'Gil')
  d = (await getJ('/api/team/acme', ANA)).v
  check(d.cp.ai?.allowed === true && d.cp.ai.providers?.some((x) => x.id === 'claude') && d.cp.ai.presets?.length === 11 && !JSON.stringify(d).includes(AN_KEY), 'team page: « Modèles IA » from wgd-cp, never a key', JSON.stringify(d.cp.ai).slice(0, 300))
  let mj = await getJ('/api/team/acme/ai/models?provider=claude', ANA)
  check(mj.status === 200 && mj.v.models?.[0]?.id === 'claude-test-5' && !JSON.stringify(mj.v).includes(AN_KEY), 'team page: a provider\'s models through wgd-auth', JSON.stringify(mj))
  mj = await getJ('/api/team/acme/ai/models?provider=claude', ZOE)
  check(mj.status === 403 && mj.v?.error === 'member', 'team page: a member may not list the models', JSON.stringify(mj))
  mj = await getJ('/api/team/acme/ai/models?provider=claude', GIL)
  check(mj.status === 403 && mj.v?.error === 'outsider', "team page: another team's admin may not list them", JSON.stringify(mj))
  mj = await getJ('/api/team/acme/ai/models?provider=nope', ANA)
  check(mj.status === 422 && mj.v?.error === 'ai-noprovider', 'team page: an unknown provider, its code', JSON.stringify(mj))
  res = await act('/api/team/acme/ai/providers', ZOE, t, { id: 'oa2', kind: 'openai-compatible', url: `${AI}/oa/v1`, key: OA_KEY })
  check(res.status === 403, `team page: a member may not add a provider (${res.status})`)
  const tg = (await getJ('/api/team/gamma', GIL)).v?.token
  res = await act('/api/team/acme/ai/providers', GIL, tg, { id: 'oa2', kind: 'openai-compatible', url: `${AI}/oa/v1`, key: OA_KEY })
  check(res.status === 403, `team page: another team's admin may not either (${res.status})`)
  res = await act('/api/team/acme/ai/providers', ANA, t, { id: 'pub', kind: 'openai-compatible', url: 'http://api.example.ai/v1', key: 'x' })
  check(res.status === 422 && res.v?.error === 'ai-url', 'team page: plain http to a public address, its code', JSON.stringify(res))
  res = await act('/api/team/acme/ai/providers/remove', ANA, t, { id: 'nope' })
  check(res.status === 422 && res.v?.error === 'ai-noprovider', 'team page: removing an unknown provider, its code', JSON.stringify(res))
  res = await act('/api/team/acme/ai/providers', ANA, t, { id: 'oa2', kind: 'openai-compatible', url: `${AI}/oa/v1`, key: OA_KEY })
  gt = await done()
  check(res.status === 202 && gt?.state === 'done' && gt.action === 'ai.provider.set' && d.cp.ai.providers.some((x) => x.id === 'oa2' && x.key_set) && !JSON.stringify(d).includes(OA_KEY), 'team page: a provider added (a task), its key never shown', JSON.stringify(gt))
  res = await act('/api/team/acme/ai/usage', ANA, t, { chat: 'oa2:tooly', tasks: ['claude:claude-test-5'] })
  gt = await done()
  check(gt?.state === 'done' && d.cp.ai.active === true && d.cp.own_llm === true && d.cp.ai.usage?.chat === 'oa2:tooly', 'team page: usages saved, the team on its providers', JSON.stringify(gt))
  res = await act('/api/team/acme/ai/test', ANA, t, { provider: 'oa2', model: 'eary' })
  gt = await done()
  check(gt?.state === 'done' && d.cp.ai.models['oa2:eary']?.audio === true && d.cp.ai.models['oa2:eary'].vision === false, 'team page: a model tested', JSON.stringify(d.cp.ai.models))
  res = await act('/api/team/acme/ai/wagudesk', ANA, t, {})
  gt = await done()
  check(gt?.state === 'done' && d.cp.ai.active === false && d.cp.own_llm === false, 'team page: « Revenir au crédit wagudesk »', JSON.stringify(gt))
  ad = (await getJ('/api/admin?team=acme', BOSS)).v
  check(ad.team?.cp?.ai?.allowed === true, 'superadmin page: « BYOK autorisé » shown')
  res = await act('/api/admin/settings', ANA, ad.token, { team: 'acme', byok: false })
  check(res.status === 403, 'superadmin page: « BYOK autorisé » is for superadmins')
  res = await act('/api/admin/settings', BOSS, ad.token, { team: 'acme', byok: false })
  for (let i = 0; i < 100; i++) { ad = (await getJ('/api/admin?team=acme', BOSS)).v; if (ad.team?.cp?.task?.state !== 'running') break; await sleep(150) }
  check(res.status === 202 && ad.team.cp.task?.action === 'team.settings' && ad.team.cp.task.state === 'done' && ad.team.cp.ai.allowed === false, 'superadmin page: « BYOK autorisé » turned off, deployed again', JSON.stringify(ad.team.cp.task).slice(-300))
  d = (await getJ('/api/team/acme', ANA)).v
  res = await act('/api/team/acme/ai/usage', ANA, d.token, { chat: 'oa2:tooly' })
  check(res.status === 422 && res.v?.error === 'ai-notallowed', 'team page: not allowed any more, its code', JSON.stringify(res))

  // The team's own GitHub: wagudesk's App (cp/src/gh_app.rs).
  const SW = join(SERVER, '.data/customers/acme/ws')
  const ctoml = () => readFileSync(join(SW, 'customer.toml'), 'utf8')
  const back = async (q, cookie = ANA) => {
    const r = await fetch(`${AUTH}/github/callback?${new URLSearchParams(q)}`, { headers: { Cookie: cookie }, redirect: 'manual' })
    return r.headers.get('location') ?? `(${r.status})`
  }
  d = (await getJ('/api/team/acme', ANA)).v
  const link = d.github_install ? new URL(d.github_install) : null
  const state = link?.searchParams.get('state')
  check(link?.pathname === '/apps/wagudesk-test/installations/new' && state && d.cp.github_app?.on === true && d.cp.github_app.installation == null, 'App: the install link (signed state), not connected', JSON.stringify(d.cp.github_app) + d.github_install)
  let loc = await back({ installation_id: 77, setup_action: 'install', code: 'other', state })
  check(loc === '/team/acme?github=ghnotyours' && !/installation/.test(ctoml()), "App: someone else's installation (the user cannot see it): refused, nothing changed", loc)
  loc = await back({ installation_id: 77, setup_action: 'install', code: 'good', state: state.slice(0, -2) + 'xx' })
  check(loc === '/?github=expired', 'App: a forged state: refused', loc)
  loc = await back({ installation_id: 77, setup_action: 'install', code: 'good', state }, ZOE)
  check(loc === '/team/acme?github=denied', 'App: the state of someone else (zoe signed in): refused', loc)
  loc = await back({ setup_action: 'request', state })
  check(loc === '/team/acme?github=requested', 'App: asked of the org owners: said so', loc)
  loc = await back({ installation_id: 77, setup_action: 'install', code: 'good', state })
  gt = await done()
  check(loc === '/team/acme?github=connecting' && gt?.state === 'done' && gt.action === 'github.connect' && d.cp.github_app.installation === 77 && d.cp.github_app.account === 'acme-gh' && /installation = 77/.test(ctoml()),
    'App: connected (installation 77 on acme-gh, in customer.toml)', JSON.stringify({ loc, gt, g: d.cp.github_app }))
  check(/GitHub acme-gh connected/.test(sh(`git -C ${SW} log -1 --format=%s`)) && sh(`git -C ${SW} log -1 --format=%ae`).trim() === 'ana@acme.test', 'App: the commit, by ana')
  loc = await back({ installation_id: 77, setup_action: 'update', code: 'good', state })
  check(loc === '/team/acme?github=updated', 'App: back after a change of its repositories on GitHub', loc)
  res = await getJ('/api/team/acme/github/repos', ANA)
  check(res.status === 200 && res.v.repos.length === 2 && res.v.repos[0].full_name === 'acme-gh/App' && res.v.repos.every((r) => r.added === false), 'App: the repositories it sees', JSON.stringify(res))
  res = await act('/api/team/acme/github/add', ANA, t, { name: 'app', repo: 'nope' })
  check(res.status === 422 && res.v?.error === 'ghnotseen', 'App: a repository it does not see: refused', JSON.stringify(res))
  res = await act('/api/team/acme/github/add', ANA, t, { name: 'workspace', repo: 'App' })
  check(res.v?.error === 'ghname', 'App: a reserved name: refused', JSON.stringify(res))
  res = await act('/api/team/acme/github/add', ZOE, t, { name: 'app', repo: 'App' })
  check(res.status === 403, `App: a member cannot add (${res.status})`)
  res = await act('/api/team/acme/github/add', ANA, t, { name: 'app', repo: 'app', description: 'The app', writers: 'all', protected: ['release'] })
  gt = await done()
  const tokFile = join(DIR, 'customers/acme/git/github.token')
  const gitJson = () => JSON.parse(readFileSync(join(DIR, 'customers/acme/mcp/git.json'), 'utf8'))
  let gj = gitJson().repos.find((r) => r.name === 'app')
  const tok = existsSync(tokFile) ? readFileSync(tokFile, 'utf8').trim() : ''
  check(res.status === 202 && gt?.state === 'done' && /owner = "acme-gh"/.test(ctoml()) && /default_branch = "trunk"/.test(ctoml()) && /github = "App"/.test(ctoml()), 'App: a repository added (its name and default branch from GitHub)', JSON.stringify(gt) + ctoml())
  check(gj?.url === 'https://github.com/acme-gh/App.git' && gj.token_file === '/etc/wgd-git/github.token' && !gj.key && gj.writers === 'all' && gj.protected.includes('release'), "App: mcp-git's git.json (HTTPS, the token, no key)", JSON.stringify(gj))
  check(/^ghs_\d+$/.test(tok) && (statSync(tokFile).mode & 0o777) === 0o600 && app.tokens.get(tok)?.repositories?.join() === 'App' && app.tokens.get(tok).permissions?.contents === 'write', 'App: the token (0600), for that repository only, contents: write', JSON.stringify([tok, app.tokens.get(tok)]))
  check(readFileSync(p('docker.log'), 'utf8').includes('restart mcp-git'), 'App: mcp-git restarted')
  // The agent's token for draft pull requests (backlog 13): the installation has Contents only: none written, said so.
  const prTokFile = join(DIR, 'customers/acme/agent/github.token')
  d = (await getJ('/api/team/acme', ANA)).v
  check(!existsSync(prTokFile) && d.cp.github_app.pr === 'missing: pull_requests: write, statuses: read' && ![...app.tokens.values()].some((b) => b.permissions?.pull_requests), "App: the installation lacks the pull requests' permissions: no token for the agent, the page says which", JSON.stringify(d.cp.github_app))
  d = (await getJ('/api/team/acme', ANA)).v
  check(d.cp.github_app.repos?.[0]?.repo === 'acme-gh/App' && d.cp.github_app.repos[0].writers === 'all', 'App: the page lists it', JSON.stringify(d.cp.github_app))
  // Screenshots (optional: CHROMIUM + PUPPETEER + SHOTS=<dir>): the team
  // page with members' GitHub, the team's secrets and its own GitHub; the
  // superadmin page with the settings and the new team form.
  if (process.env.CHROMIUM && process.env.PUPPETEER && process.env.SHOTS) {
    const { default: puppeteer } = await import(process.env.PUPPETEER)
    const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
    for (const [name, scheme, width, path, who, click] of [['cp-team', 'dark', 1280, '/team/acme', ANA], ['cp-team-light', 'light', 1280, '/team/acme', ANA], ['cp-team-phone', 'dark', 390, '/team/acme', ANA], ['cp-team-addrepo', 'dark', 1280, '/team/acme', ANA, 'Ajouter un dépôt'], ['cp-admin', 'dark', 1280, '/admin?team=acme', BOSS], ['cp-admin-new', 'dark', 1280, '/admin?team=acme', BOSS, 'Nouvelle équipe']]) {
      const page = await (await browser.createBrowserContext()).newPage()
      await page.setViewport({ width, height: 900, deviceScaleFactor: 1 })
      await page.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: scheme }])
      await page.setCookie({ name: 'wgd_sso', value: who.slice('wgd_sso='.length), url: AUTH })
      await page.goto(AUTH + path, { waitUntil: 'networkidle0' })
      if (click) {
        await page.evaluate((t) => [...document.querySelectorAll('button')].find((b) => b.textContent.trim() === t)?.click(), click)
        await new Promise((r) => setTimeout(r, 600))
      }
      await page.screenshot({ path: join(process.env.SHOTS, `${name}.png`), fullPage: true })
      // QA #36: on a phone, the members' actions in view, not cut by the table's scroll.
      if (name === 'cp-team-phone') {
        const cut = await page.evaluate(() => [...document.querySelectorAll('#membres .acts .link')].map((b) => {
          const r = b.getBoundingClientRect(), t = b.closest('.tbl').getBoundingClientRect()
          return { b: b.textContent.trim(), right: Math.round(r.right), box: Math.round(t.right) }
        }))
        check(cut.length >= 2 && cut.every((x) => x.right <= x.box + 1 && x.right <= 390), 'team page (390 px): « Rendre admin » / « Retirer » in view', JSON.stringify(cut))
      }
    }
    await browser.close()
    log('screenshots in', process.env.SHOTS)
  }
  res = await act('/api/team/acme/github/add', ANA, t, { name: 'app', repo: 'site' })
  check(res.v?.error === 'ghtaken', 'App: a name taken: refused', JSON.stringify(res))
  res = await act('/api/team/acme/github/add', ANA, t, { name: 'app2', repo: 'App' })
  check(res.v?.error === 'ghthere', 'App: the same repository twice: refused', JSON.stringify(res))
  // The renewal (wgd serve every 50 min; the same as `wgd github … token`).
  r = await laptopAsync(['github', 'acme', 'token', '--remote'])
  check(r.ok && readFileSync(tokFile, 'utf8').trim() !== tok && app.tokens.has(readFileSync(tokFile, 'utf8').trim()), 'App: the token renewed in place', r.out)
  check(/pull requests \(the agent's token\): none, missing: pull_requests: write, statuses: read/.test(r.out) && !existsSync(prTokFile), 'App: `wgd github … token` says the pull requests\' permissions are missing', r.out)
  // The operator added them to the App and the org accepted them: the next renewal writes the agent's token.
  // Without Checks (optional since 2026-12-19): a token all the same, the statuses only.
  app.perms = { contents: 'write', metadata: 'read', pull_requests: 'write', statuses: 'read' }
  r = await laptopAsync(['github', 'acme', 'token', '--remote'])
  const prTok0 = existsSync(prTokFile) ? readFileSync(prTokFile, 'utf8').trim() : ''
  check(r.ok && /pull requests \(the agent's token\): renewed/.test(r.out) && !('checks' in (app.tokens.get(prTok0)?.permissions ?? { checks: 1 })), 'App: without the optional Checks permission: a token without checks (the statuses only)', JSON.stringify([r.out, app.tokens.get(prTok0)]))
  app.perms = { contents: 'write', metadata: 'read', pull_requests: 'write', checks: 'read', statuses: 'read' }
  r = await laptopAsync(['github', 'acme', 'token', '--remote'])
  const prTok = existsSync(prTokFile) ? readFileSync(prTokFile, 'utf8').trim() : ''
  d = (await getJ('/api/team/acme', ANA)).v
  check(r.ok && /pull requests \(the agent's token\): renewed/.test(r.out) && /^ghs_\d+$/.test(prTok) && prTok !== readFileSync(tokFile, 'utf8').trim() && (statSync(prTokFile).mode & 0o777) === 0o600 && d.cp.github_app.pr === 'on' &&
    app.tokens.get(prTok)?.repositories?.join() === 'App' && JSON.stringify(Object.entries(app.tokens.get(prTok).permissions).sort()) === JSON.stringify(Object.entries({ pull_requests: 'write', checks: 'read', statuses: 'read', metadata: 'read' }).sort()),
    "App: permissions granted: the agent's own token (0600, AGENT_DIR), that repository only, pull requests/checks/statuses, no contents", JSON.stringify([r.out, prTok, app.tokens.get(prTok), d.cp.github_app.pr]))
  r = await laptopAsync(['github', 'acme', 'token', '--remote'])
  check(r.ok && readFileSync(prTokFile, 'utf8').trim() !== prTok && app.tokens.has(readFileSync(prTokFile, 'utf8').trim()), "App: the agent's token renewed in place too", r.out)
  // The App removed on GitHub's side: the renewal fails, the page says so;
  // back, the next renewal clears it.
  app.gone = true
  r = await laptopAsync(['github', 'acme', 'token', '--remote'])
  d = (await getJ('/api/team/acme', ANA)).v
  check(!r.ok && /404/.test(d.cp.github_app.error ?? ''), 'App: gone on GitHub: the renewal fails, the page shows it', JSON.stringify(d.cp.github_app))
  app.gone = false
  r = await laptopAsync(['github', 'acme', 'token', '--remote'])
  d = (await getJ('/api/team/acme', ANA)).v
  check(r.ok && !d.cp.github_app.error, 'App: back: the error cleared', JSON.stringify(d.cp.github_app))
  res = await act('/api/team/acme/github/remove', ANA, t, { name: 'app' })
  gt = await done()
  check(gt?.state === 'done' && !existsSync(tokFile) && !existsSync(prTokFile) && !gitJson().repos.some((x) => x.name === 'app') && !/owner =/.test(ctoml()), "App: the repository removed: out of git.json, no token left (mcp-git's nor the agent's)", JSON.stringify(gt))
  res = await act('/api/team/acme/github/disconnect', ANA, t, {})
  gt = await done()
  check(gt?.state === 'done' && !/installation/.test(ctoml()) && appCalls.includes('DELETE /app/installations/77') && d.cp.github_app.installation == null, 'App: disconnected, the App removed from acme-gh', JSON.stringify({ gt, calls: appCalls }))
  check(d.cp.history.some((h) => h.action === 'github.add' && h.by === 'ana@acme.test'), "App: in the team's history")

  // ---------- wgd release (dry run: only what can be done here) ----------
  // The operator's machine is the repository (stack/ and wagudesk.toml hashed: what a step is deployed from).
  mkdirSync(join(LAPTOP, 'stack'), { recursive: true })
  for (const f of ['shards.toml', 'images.yml']) writeFileSync(join(LAPTOP, 'stack', f), readFileSync(resolve('stack', f)))
  sh(`cd '${LAPTOP}' && git init -q && git add stack wagudesk.toml && git commit -qm release`, { env })
  r = await laptopAsync(['release', '--teams', 'nope', '--dry-run'])
  check(!r.ok && /nope: not deployed on the server/.test(r.out), 'release: an unknown team refused before anything', r.out)
  const relBefore = readFileSync(p('docker.log'), 'utf8')
  r = await laptopAsync(['release', '--dry-run'])
  const relLog = readFileSync(p('docker.log'), 'utf8').slice(relBefore.length)
  check(r.ok && /would install binary, wagudesk\.toml, unit and restart/.test(r.out) && /would run auth up/.test(r.out) && /acme\s+\S+\s+would deploy/.test(r.out) && /total/.test(r.out),
    'release --dry-run: the plan (wgd-cp to install, auth up, each deployed team) and the summary', r.out)
  check(/^build /m.test(relLog) && !/compose|exec|network/.test(relLog), 'release --dry-run: wgd built here, nothing run on the server', relLog)
} catch (e) {
  check(false, 'no exception', e.stack)
} finally {
  serve?.kill(); auth?.kill(); or.close()
  if (!process.env.KEEP) rmSync(T, { recursive: true, force: true })
  else log('kept', T)
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

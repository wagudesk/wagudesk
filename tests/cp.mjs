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
// env: WGD_BIN (default cp/target/debug/wgd), WGD_AUTH_BIN (default
//      stack/auth/target/debug/wgd-auth). Needs git, rsync, age (PATH).
import http from 'node:http'
import { spawn, execFileSync } from 'node:child_process'
import { createHmac, randomBytes } from 'node:crypto'
import { mkdtempSync, writeFileSync, readFileSync, mkdirSync, chmodSync, existsSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 1200)}`) }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const b64u = (b) => Buffer.from(b).toString('base64url')

const WGD = resolve(process.env.WGD_BIN ?? 'cp/target/debug/wgd')
const AUTH_BIN = resolve(process.env.WGD_AUTH_BIN ?? 'stack/auth/target/debug/wgd-auth')
const T = mkdtempSync(join(tmpdir(), 'wgd-cp-'))
const p = (...a) => join(T, ...a)
const sh = (cmd, opts = {}) => execFileSync('sh', ['-c', cmd], { encoding: 'utf8', ...opts })

// ---------- fake OpenRouter ----------
const GOOD = 'sk-or-v1-' + 'a'.repeat(40), BAD = 'sk-or-v1-' + 'b'.repeat(40), MK = 'mk-' + randomBytes(6).toString('hex')
const orCalls = [], ghCalls = []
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
        if (gh.collabs.has(who.toLowerCase())) return send(204, {})
        gh.invites.set(++gh.next, who.toLowerCase()); return send(201, {})
      }
      if (kind === 'collaborators' && req.method === 'DELETE') { gh.collabs.delete(who); return send(204, {}) }
      if (kind === 'invitations' && req.method === 'DELETE') { gh.invites.delete(Number(who)); return send(204, {}) }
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
const cpPort = 19500 + Math.floor(Math.random() * 300), authPort = cpPort + 300
const conf = (extra) => `[github]
org = "wagudesk"
template_repo = "workspace-template"
repo_prefix = "ws-"
token_gopass = "ops/github"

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
shim('docker', `echo "$*" >> "${p('docker.log')}"; [ -f "${p('slow')}" ] && sleep 1.5; [ -f "${p('fail')}" ] && exit 1; exit 0`)
writeFileSync(join(p('srvbin'), 'wgd'), `#!/bin/sh\nexec "${WGD}" --root "${SERVER}" "$@"\n`); chmodSync(join(p('srvbin'), 'wgd'), 0o755)
const PATHV = `${SHIMS}:${process.env.PATH}`
const env = { ...process.env, PATH: PATHV, WGD_OPENROUTER_API: OR, WGD_GITHUB_API: OR, GIT_AUTHOR_NAME: 't', GIT_AUTHOR_EMAIL: 't@t', GIT_COMMITTER_NAME: 't', GIT_COMMITTER_EMAIL: 't@t' }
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
`)
sh(`cd "${p('seed')}" && git add -A && git commit -qm init && git push -q origin main`, { env })
const LC = join(LAPTOP, '.data/customers/acme')
mkdirSync(LC, { recursive: true })
sh(`git clone -q "${ORIGIN}" "${join(LC, 'ws')}"`, { env })
writeFileSync(join(LC, 'customer.env'), 'CUSTOMER=acme\nPORT=18101\nGATEWAY_IP=172.30.5.1\n')
writeFileSync(join(LC, 'deployed'), '')
writeFileSync(join(DIR, 'customers/acme/customer.env'), 'CUSTOMER=acme\nLLM_BASE_URL=https://openrouter.ai/api/v1\nLLM_MODEL=@preset/wagudesk-team-acme\nVISION_MODEL=@preset/wagudesk-deepseek\nWGD_IMAGE_AGENT=wagudesk/agent:abc\n')

let serve, auth
try {
  // ---------- secrets ----------
  const opKey = sh('age-keygen 2>/dev/null')
  writeFileSync(p('operator.key'), opKey)
  const opPub = opKey.match(/public key: (age1\S+)/)[1]
  let r = tryRun(() => server(['secrets', 'init', '--operator', opPub, '--identity', SKEY]))
  check(r.ok && existsSync(SKEY) && (statSync(SKEY).mode & 0o777) === 0o400 && readFileSync(join(VAULT, '.recipients'), 'utf8').includes(opPub), 'secrets init: server key (0400), recipients: server + operator', r.out)
  r = tryRun(() => laptop(['secrets', 'migrate']))
  check(r.ok && /6 secret\(s\) to the server's vault/.test(r.out), 'migrate: gopass (prefix + config secrets) to the vault, over ssh', r.out)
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
  r = await api('POST', '/v1/teams/acme/members', { by: 'ana@acme.test', email: 'x@other.test', name: 'X', role: 'member' })
  check(r.status === 422 && /acme\.test only/.test(r.v.error), `add outside the domain: 422 (${r.status} ${r.v?.error})`)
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
  check(task.state === 'done' && task.log.some((l) => /customer\.toml: add cy@acme\.test/.test(l)), `add: done, logged (${task.state})`, JSON.stringify(task))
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
  r = await api('POST', '/v1/teams/acme/members/remove', { by: 'cy@acme.test', email: 'max@acme.test' })
  task = await waitTask(r.v?.task, 'cy@acme.test')
  const after = JSON.parse(readFileSync(join(DIR, 'customers/acme/agent/members.json'), 'utf8'))
  check(task.state === 'done' && !after.some((m) => m.login === 'max') && !existsSync(join(VAULT, 'wagudesk/acme/mcp/max.age')), 'remove (by the new admin): gone from the agent, bearer removed', JSON.stringify(task))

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

  // The operator's commands through the server.
  r = tryRun(() => laptop(['member', 'acme', 'add', 'zoe@acme.test', '--name', 'Zoé', '--remote']))
  check(r.ok && /customer\.toml: add zoe@acme\.test/.test(r.out) && sh(`git --git-dir="${ORIGIN}" log -1 --format=%an`).trim() === 'operator', '[deploy] cp: `wgd member … --remote` runs on the server', r.out)
  r = await laptopAsync(['byok', 'acme', 'set', '--remote'], GOOD)
  check(r.ok && existsSync(join(VAULT, 'wagudesk/acme/openrouter/byok.age')) && !existsSync(join(STORE, 'wagudesk/acme/openrouter/byok')), '[deploy] cp: `wgd byok … set` (key on stdin) into the vault, not gopass', r.out)
  r = tryRun(() => laptop(['secrets', 'export']))
  check(r.ok && readFileSync(join(STORE, 'wagudesk/acme/openrouter/byok'), 'utf8').trim() === GOOD && existsSync(join(STORE, 'wagudesk/acme/mcp/cy')) && /unchanged/.test(r.out), 'export: the vault back into gopass (only what differs)', r.out)
  r = await laptopAsync(['byok', 'acme', 'remove', '--remote'])
  check(r.ok, 'byok remove through the server', r.out)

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
  res = await act('/api/team/acme/members', ANA, t, { email: 'dan@other.test', name: 'Dan', role: 'member' })
  check(res.status === 422 && res.v?.error === 'domain', 'outside the domain: a fixed code', JSON.stringify(res))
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
  res = await act('/api/team/acme/members', ANA, t, { email: 'eve@acme.test', name: 'Eve', role: 'member', github: 'eve-gh' })
  gt = await done()
  zoe = d.cp.members.find((m) => m.email === 'zoe@acme.test')
  const eve = d.cp.members.find((m) => m.email === 'eve@acme.test')
  check(gt?.state === 'done' && eve?.github === 'eve-gh' && eve.github_state === 'invited' && zoe.github_state === 'member', 'GitHub: a new member with an account invited; zoe accepted: member', JSON.stringify({ gt, eve, zoe }))
  res = await act('/api/team/acme/members/remove', ANA, t, { email: 'eve@acme.test' })
  gt = await done()
  check(gt?.state === 'done' && ![...gh.invites.values()].includes('eve-gh'), "GitHub: eve removed from the team: her invitation cancelled")
  res = await act('/api/team/acme/members/github', ANA, t, { email: 'zoe@acme.test', github: '' })
  gt = await done()
  check(gt?.state === 'done' && !gh.collabs.has('zoe-gh') && gh.collabs.has('org-bot') && !d.cp.members.find((m) => m.email === 'zoe@acme.test').github, 'GitHub: zoe without an account: access taken away; org-bot (added by hand) kept', JSON.stringify([...gh.collabs]))
  const ws = readFileSync(join(SERVER, '.data/customers/acme/ws/customer.toml'), 'utf8')
  check(!/github/.test(ws) && /members: zoe@acme\.test: no GitHub account/.test(sh(`git -C ${join(SERVER, '.data/customers/acme/ws')} log -1 --format=%s`)), 'GitHub: customer.toml and its commit follow')
} catch (e) {
  check(false, 'no exception', e.stack)
} finally {
  serve?.kill(); auth?.kill(); or.close()
  if (!process.env.KEEP) rmSync(T, { recursive: true, force: true })
  else log('kept', T)
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

// mcp-git end to end, self-contained: a "GitHub" (local bare repo), a seed
// clone, a fake site check, the server itself (MCP_GIT_BIN), then the tools,
// the internal API and git over HTTP with the hooks.
// env: MCP_GIT_BIN (the mcp-git binary), PORT (default 18790)
import { spawn, execFileSync, execFile } from 'node:child_process'
import { mkdtempSync, writeFileSync, mkdirSync, chmodSync, readFileSync, statSync } from 'node:fs'
import { createServer } from 'node:http'
import { gunzipSync } from 'node:zlib'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createHash } from 'node:crypto'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 800)}`) }

const BIN = process.env.MCP_GIT_BIN
const PORT = Number(process.env.PORT ?? 18790)
const CHECK_PORT = PORT + 1
const BASE = `http://127.0.0.1:${PORT}`
const KEY = 'k'.repeat(40)
const T = mkdtempSync(join(tmpdir(), 'mcp-git-test-'))
const sh = (cwd, ...args) => execFileSync('git', args, { cwd, encoding: 'utf8', env: { ...process.env, GIT_AUTHOR_NAME: 't', GIT_AUTHOR_EMAIL: 't@t', GIT_COMMITTER_NAME: 't', GIT_COMMITTER_EMAIL: 't@t' } }).trim()
const shTry = (cwd, ...args) => { try { return { ok: true, out: sh(cwd, ...args) } } catch (e) { return { ok: false, out: `${e.stdout ?? ''}${e.stderr ?? ''}` } } }
// Async: the check server runs in this process (a sync call would block it).
const gitNet = (cwd, ...args) => new Promise((ok) => execFile('git', args, { cwd, encoding: 'utf8' }, (e, out, err) => ok({ ok: !e, out: `${out}${err}` })))

// ---- fixtures: "GitHub", the seed (workspace clone with a proposal branch)
const gh = join(T, 'github-ws.git'), seed = join(T, 'seed')
sh(T, 'init', '--bare', '-q', '-b', 'main', gh)
sh(T, 'init', '-q', '-b', 'main', seed)
mkdirSync(join(seed, 'sites/main/layouts'), { recursive: true })
writeFileSync(join(seed, 'sites/main/hugo.toml'), 'title = "Shop"\n[params]\naccent = "#123456"\n')
writeFileSync(join(seed, 'sites/main/layouts/home.html'), '<h1>{{ .Title }}</h1>\n<p>one</p>\n<p>one</p>\n')
writeFileSync(join(seed, 'customer.toml'), 'name = "x"\n')
sh(seed, 'add', '-A'); sh(seed, 'commit', '-qm', 'init')
sh(seed, 'branch', 'wagu/demo')
sh(seed, 'remote', 'add', 'origin', gh); sh(seed, 'push', '-q', 'origin', 'main')
const ghTools = join(T, 'github-tools.git')
sh(T, 'init', '--bare', '-q', '-b', 'main', ghTools)
writeFileSync(join(T, 'dummy_key'), 'not a key: file:// remotes need none\n')


// ---- a team's own GitHub over HTTPS (the App's installation token, in a
// file renewed in place): git http-backend behind a token check.
const ghTheir = join(T, 'their.git'), their = join(T, 'their-src')
sh(T, 'init', '--bare', '-q', '-b', 'main', ghTheir)
sh(T, 'init', '-q', '-b', 'main', their)
writeFileSync(join(their, 'app.py'), 'print("hi")\n'); sh(their, 'add', '-A'); sh(their, 'commit', '-qm', 'app')
sh(their, 'push', '-q', ghTheir, 'main')
const HTTP_PORT = PORT + 2, tokenFile = join(T, 'their.token')
const rnd = () => 'ghs_' + Math.random().toString(36).slice(2)
const tok1 = rnd(), tok2 = rnd(), tok3 = rnd()
let ghToken = tok1, ghAuths = []
writeFileSync(tokenFile, `${ghToken}\n`)
const ghHttp = createServer((req, res) => {
  const a = req.headers.authorization ?? ''
  ghAuths.push(a)
  if (a !== `Basic ${Buffer.from(`x-access-token:${ghToken}`).toString('base64')}`) { res.writeHead(401, { 'WWW-Authenticate': 'Basic realm="GitHub"' }); return res.end('no') }
  const [path, query = ''] = req.url.split('?')
  const cgi = spawn('git', ['http-backend'], { env: { ...process.env, GIT_PROJECT_ROOT: T, GIT_HTTP_EXPORT_ALL: '1', PATH_INFO: path, QUERY_STRING: query, REQUEST_METHOD: req.method, CONTENT_TYPE: req.headers['content-type'] ?? '', REMOTE_USER: 'x', GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'http.receivepack', GIT_CONFIG_VALUE_0: 'true' } })
  req.pipe(cgi.stdin)
  const out = []
  cgi.stdout.on('data', (c) => out.push(c))
  cgi.on('close', () => {
    const all = Buffer.concat(out), cut = all.indexOf('\r\n\r\n')
    const head = all.subarray(0, cut).toString().split('\r\n'), headers = {}
    let status = 200
    for (const l of head) { const [k, v] = l.split(/:\s*/, 2); if (/^status$/i.test(k)) status = Number(v.split(' ')[0]); else headers[k] = v }
    res.writeHead(status, headers); res.end(all.subarray(cut + 4))
  })
}).listen(HTTP_PORT)

// ---- the site's check: refuses a commit touching a path with "broken"
const checks = []
const checker = createServer((req, res) => {
  const chunks = []
  req.on('data', (c) => chunks.push(c))
  req.on('end', () => {
    const meta = JSON.parse(Buffer.from(req.headers['x-wgd-check'] ?? '', 'base64').toString())
    const tar = gunzipSync(Buffer.concat(chunks)).toString('latin1')
    checks.push({ key: req.headers['x-wgd-internal-key'], meta, hasHugo: tar.includes('sites/main/hugo.toml'), hasOutside: tar.includes('customer.toml') })
    const bad = meta.changed.find((c) => c.path.includes('broken'))
    if (bad) { res.writeHead(422); res.end(`the site does not build: ${bad.path}`) } else { res.writeHead(200); res.end('ok') }
  })
}).listen(CHECK_PORT)

// ---- configuration, users, hooks
const cfg = {
  repos: [
    { name: 'workspace', url: gh, key: join(T, 'dummy_key'), branches: 'wagu/*', writers: 'all', check: `http://127.0.0.1:${CHECK_PORT}/internal/check`, check_path: 'sites/main', seed, guarded: ['assistant/', 'skills/'], description: 'The website (Hugo) and the team settings.' },
    { name: 'tools', url: ghTools, key: join(T, 'dummy_key'), create_branches: true, description: 'Scripts.' },
    { name: 'their', url: `http://127.0.0.1:${HTTP_PORT}/their.git`, token_file: tokenFile, create_branches: true, description: 'On their own GitHub.' }
  ],
  personal: true
}
writeFileSync(join(T, 'git.json'), JSON.stringify(cfg))
const sha = (s) => createHash('sha256').update(s).digest('hex')
writeFileSync(join(T, 'users.json'), JSON.stringify([
  { sha256: sha('admin-bearer'), login: 'ana', email: 'ana@example.com', role: 'admin' },
  { sha256: sha('member-bearer'), login: 'bob', email: 'bob@example.com', role: 'member' }
]))
mkdirSync(join(T, 'hooks'))
for (const k of ['pre-receive', 'post-receive']) {
  writeFileSync(join(T, 'hooks', k), `#!/bin/sh\nexec '${BIN}' hook ${k}\n`)
  chmodSync(join(T, 'hooks', k), 0o755)
}
const env = { ...process.env, LISTEN: `127.0.0.1:${PORT}`, GIT_CONFIG_FILE: join(T, 'git.json'), MCP_USERS_FILE: join(T, 'users.json'), REPOS_DIR: join(T, 'repos'), GIT_HOOKS_DIR: join(T, 'hooks'), INTERNAL_KEY: KEY, RUST_LOG: 'warn' }
const server = spawn(BIN, [], { env, stdio: ['ignore', 'inherit', 'inherit'] })
for (let i = 0; i < 100; i++) {
  try { if ((await fetch(`${BASE}/health`)).ok) break } catch {}
  await new Promise((r) => setTimeout(r, 100))
}

/** A minimal MCP client (streamable HTTP). */
async function mcp(bearer) {
  let session = null, id = 0
  const post = async (body) => {
    const r = await fetch(`${BASE}/mcp`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${bearer}`, 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'mcp-session-id': session } : {}) },
      body: JSON.stringify(body)
    })
    session ??= r.headers.get('mcp-session-id')
    const text = await r.text()
    if (!r.ok) throw new Error(`HTTP ${r.status}: ${text}`)
    if (body.id == null) return null
    const json = (r.headers.get('content-type') ?? '').includes('event-stream')
      ? text.split('\n').filter((l) => l.startsWith('data:') && l.slice(5).trim()).map((l) => JSON.parse(l.slice(5))).find((m) => m.id === body.id)
      : JSON.parse(text)
    if (json.error) throw new Error(JSON.stringify(json.error))
    return json.result
  }
  await post({ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '0' } } })
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    list: async () => (await post({ jsonrpc: '2.0', id: ++id, method: 'tools/list', params: {} })).tools.map((t) => t.name),
    call: async (name, args = {}) => {
      const r = await post({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } })
      return { error: !!r.isError, text: r.content?.map((c) => c.text).join('\n') ?? '' }
    }
  }
}
const internal = async (method, what, body) => {
  const r = await fetch(`${BASE}/internal/${what}`, { method, headers: { 'x-wgd-internal-key': KEY, 'Content-Type': 'application/json' }, body: body && JSON.stringify(body) })
  return { status: r.status, text: await r.text() }
}
const ghHead = (repo, b) => shTry(repo, 'rev-parse', `refs/heads/${b}`).out

try {
  // ---------------------------------------------------------------- auth
  for (const h of [{}, { Authorization: 'Bearer nope' }]) {
    const r = await fetch(`${BASE}/mcp`, { method: 'POST', headers: { ...h, 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' }, body: '{}' })
    check(r.status === 401, `${h.Authorization ? 'unknown' : 'no'} bearer: 401 (${r.status})`)
  }
  const admin = await mcp('admin-bearer'), member = await mcp('member-bearer')
  const tools = await admin.list()
  const want = ['repo_list', 'branch_list', 'branch_create', 'git_log', 'git_diff', 'file_list', 'file_read', 'src_get', 'file_write', 'file_replace', 'file_delete', 'src_apply']
  check(want.every((t) => tools.includes(t)) && tools.length === want.length, `tools listed (${tools.length})`, tools.join(' '))

  // ---------------------------------------------------------- reading
  let r = await member.call('repo_list')
  check(!r.error && /## workspace/.test(r.text) && /## tools/.test(r.text) && /wagu\/\*/.test(r.text) && /read only for you/.test(r.text), 'repo_list: both repos, rules, member read-only on tools', r.text)
  r = await member.call('branch_list', { repo: 'workspace' })
  check(!r.error && /main \(default, protected\)/.test(r.text) && /wagu\/demo/.test(r.text), 'seeded: main and the proposal branch', r.text)
  check(ghHead(gh, 'wagu/demo').length === 40, 'startup sync pushed the seed\'s branch to GitHub', ghHead(gh, 'wagu/demo'))
  r = await member.call('file_read', { repo: 'workspace', path: 'sites/main/hugo.toml' })
  check(!r.error && r.text.includes('#123456'), 'file_read', r.text)
  r = await member.call('file_read', { repo: 'workspace', path: '../etc/passwd' })
  check(r.error && /without \.\./.test(r.text), 'file_read: no ..', r.text)
  r = await member.call('file_list', { repo: 'workspace', dir: 'sites/main' })
  check(!r.error && /sites\/main\/layouts\/home.html \(\d+ B\)/.test(r.text) && !r.text.includes('customer.toml'), 'file_list dir', r.text)
  r = await member.call('src_get', { repo: 'workspace', dir: 'sites/main' })
  check(!r.error && /===== sites\/main\/hugo.toml/.test(r.text) && /===== sites\/main\/layouts\/home.html/.test(r.text), 'src_get dir', r.text)

  // ---------------------------------------------------------- writing
  r = await member.call('file_write', { repo: 'workspace', branch: 'main', path: 'sites/main/x.txt', content: 'x' })
  check(r.error && /protected/.test(r.text), 'main is protected', r.text)
  r = await member.call('file_write', { repo: 'workspace', branch: 'feature', path: 'sites/main/x.txt', content: 'x' })
  check(r.error && /only the branches wagu\/\*/.test(r.text), 'workspace: only wagu/* change', r.text)
  r = await member.call('branch_create', { repo: 'workspace', name: 'wagu/mine' })
  check(r.error && /proposal_start/.test(r.text), 'workspace: no branch_create (proposals)', r.text)
  const before = ghHead(gh, 'wagu/demo')
  r = await member.call('file_replace', { repo: 'workspace', branch: 'wagu/demo', path: 'sites/main/hugo.toml', old: '#123456', new: '#abcdef', message: 'Accent' })
  check(!r.error && /committed .* on `wagu\/demo`.*checked/.test(r.text), 'member replaces on a proposal branch (checked)', r.text)
  const c = checks.at(-1)
  check(c && c.key === KEY && c.meta.branch === 'wagu/demo' && c.meta.login === 'bob' && c.meta.changed[0].path === 'sites/main/hugo.toml' && c.hasHugo && !c.hasOutside,
    'the check got the key, who, the changed path and only sites/main', JSON.stringify(c))
  check(ghHead(gh, 'wagu/demo') !== before, 'mirrored on GitHub')
  check(sh(gh, 'log', '-1', '--format=%an <%ae> / %cn', 'wagu/demo') === 'bob <bob@example.com> / Wagu (wagudesk)', 'author = the user, committer = Wagu', sh(gh, 'log', '-1', '--format=%an <%ae> / %cn', 'wagu/demo'))
  r = await member.call('file_replace', { repo: 'workspace', branch: 'wagu/demo', path: 'sites/main/layouts/home.html', old: '<p>one</p>', new: '<p>two</p>' })
  check(r.error && /appears 2 times/.test(r.text), 'replace: ambiguous passage refused', r.text)
  r = await member.call('file_replace', { repo: 'workspace', branch: 'wagu/demo', path: 'sites/main/hugo.toml', old: 'nope', new: 'x' })
  check(r.error && /not found/.test(r.text), 'replace: missing passage', r.text)
  const head1 = sh(join(T, 'repos/workspace.git'), 'rev-parse', 'wagu/demo')
  r = await member.call('src_apply', { repo: 'workspace', branch: 'wagu/demo', changes: [{ path: 'sites/main/layouts/new.html', content: 'ok' }, { path: 'sites/main/hugo.toml', old: 'nope', new: 'x' }] })
  check(r.error && /nothing was applied \(1 problem/.test(r.text) && /#2/.test(r.text), 'src_apply: all or nothing (plan)', r.text)
  r = await member.call('src_apply', { repo: 'workspace', branch: 'wagu/demo', changes: [{ path: 'sites/main/layouts/new.html', content: 'ok' }, { path: 'sites/main/layouts/broken.html', content: '{{' }] })
  check(r.error && /nothing was saved/.test(r.text) && /does not build: sites\/main\/layouts\/broken.html/.test(r.text), 'src_apply: refused by the check, with its reason', r.text)
  check(sh(join(T, 'repos/workspace.git'), 'rev-parse', 'wagu/demo') === head1, 'refused: branch unchanged')
  r = await member.call('src_apply', { repo: 'workspace', branch: 'wagu/demo', message: 'New partial', changes: [
    { path: 'sites/main/layouts/new.html', content: 'a\n' }, { path: 'sites/main/layouts/new.html', old: 'a', new: 'b' }, { path: 'sites/main/layouts/home.html', op: 'delete' }] })
  check(!r.error && /written: sites\/main\/layouts\/new.html/.test(r.text) && /deleted: sites\/main\/layouts\/home.html/.test(r.text), 'src_apply: write, replace in batch, delete', r.text)
  r = await member.call('file_read', { repo: 'workspace', rev: 'wagu/demo', path: 'sites/main/layouts/new.html' })
  check(r.text === 'b\n', 'replace saw the batch\'s own write', r.text)
  r = await member.call('src_apply', { repo: 'workspace', branch: 'wagu/demo', changes: [{ path: 'sites/main/layouts/new.html', content: 'b\n' }] })
  check(!r.error && /no change/.test(r.text), 'same content: no commit', r.text)
  r = await member.call('git_diff', { repo: 'workspace', to: 'wagu/demo' })
  check(!r.error && /\+accent = "#abcdef"/.test(r.text) && /deleted file mode/.test(r.text), 'git_diff: what the branch changes', r.text)
  r = await member.call('git_log', { repo: 'workspace', rev: 'wagu/demo', n: 3 })
  check(!r.error && /bob: New partial/.test(r.text) && /bob: Accent/.test(r.text), 'git_log', r.text)

  // tools: admins write, may create branches
  r = await member.call('file_write', { repo: 'tools', branch: 'feature/a', path: 'run.sh', content: 'echo' })
  check(r.error && /only an admin/.test(r.text), 'tools: member cannot write', r.text)
  r = await admin.call('branch_create', { repo: 'tools', name: 'feature/a' })
  check(r.error && /no branch or commit `main`/.test(r.text), 'empty repo: nothing to branch from', r.text)

  // ------------------------------------------------------------ internal
  let i = await fetch(`${BASE}/internal/branches?repo=workspace`)
  check(i.status === 403, `internal without key: 403 (${i.status})`)
  i = await internal('GET', 'rev?repo=workspace&rev=wagu/demo')
  check(i.status === 200 && i.text.length === 40, 'internal rev', i.text)
  i = await internal('POST', 'branch', { repo: 'workspace', name: 'wagu/second', from: 'main' })
  check(i.status === 200 && ghHead(gh, 'wagu/second').length === 40, 'internal branch (pushed)', i.text)
  i = await internal('POST', 'commit', { repo: 'workspace', branch: 'wagu/second', who: { login: 'ana', email: 'ana@example.com', role: 'admin' }, message: 'Page', changes: [{ path: 'sites/main/content/p.md', content: '# P\n' }] })
  check(i.status === 200 && /"commit":"[0-9a-f]{40}"/.test(i.text), 'internal commit', i.text)
  i = await internal('POST', 'commit', { repo: 'workspace', branch: 'wagu/second', expect: '0'.repeat(40), who: { login: 'ana' }, message: 'x', changes: [{ path: 'sites/main/content/q.md', content: 'q' }] })
  check(i.status === 422 && /changed meanwhile/.test(i.text), 'internal commit: expect guards lost updates', i.text)
  const main0 = (await internal('GET', 'rev?repo=workspace&rev=main')).text
  i = await internal('POST', 'merge', { repo: 'workspace', branch: 'wagu/second', into: 'main', who: { login: 'ana', role: 'admin' }, message: 'Publish: page' })
  const merged = JSON.parse(i.text).commit
  check(i.status === 200 && (await internal('GET', 'rev?repo=workspace&rev=main')).text === main0, 'merge made, not applied', i.text)
  i = await internal('GET', `archive?repo=workspace&rev=${merged}&path=sites/main`)
  check(i.status === 200, 'archive of the merge (for the live build)')
  i = await internal('POST', 'update', { repo: 'workspace', branch: 'main', commit: merged, expect: main0 })
  check(i.status === 200 && ghHead(gh, 'main') === merged, 'update main (pushed to GitHub)', i.text)
  i = await internal('GET', 'log?repo=workspace&rev=main&first_parent=true&n=5')
  check(i.status === 200 && JSON.parse(i.text)[0].subject === 'Publish: page', 'first-parent log (site history)', i.text)
  i = await internal('POST', 'branch', { repo: 'workspace', name: 'wagu/undo', from: 'main' })
  i = await internal('POST', 'revert', { repo: 'workspace', branch: 'wagu/undo', target: merged, who: { login: 'ana', role: 'admin' }, message: 'Undo page' })
  check(i.status === 200, 'revert a publication on a branch', i.text)
  i = await internal('GET', 'changes?repo=workspace&from=main&to=wagu/undo')
  check(i.status === 200 && JSON.parse(i.text).some((x) => x.status === 'D' && x.path === 'sites/main/content/p.md'), 'the revert deletes the page', i.text)
  i = await internal('POST', 'branch-delete', { repo: 'workspace', name: 'wagu/undo' })
  check(i.status === 200 && ghHead(gh, 'wagu/undo').length !== 40, 'branch delete (also on GitHub)', i.text)

  // log by path, with its trailers (the agent's memory page: Wagu-Thread);
  // diff between two revisions (a proposal shown to an admin).
  const TH = '00000000-0000-0000-0000-000000000001'
  i = await internal('POST', 'branch', { repo: 'workspace', name: 'wagu/trail', from: 'main' })
  const trail0 = JSON.parse(i.text).commit
  i = await internal('POST', 'commit', { repo: 'workspace', branch: 'wagu/trail', who: { login: 'ana', role: 'admin' }, message: `T\n\nWagu-Thread: ${TH}\nWagu-Task: x\nWagu-Task: y`, changes: [{ path: 'notes/t.md', content: '# T\nTRAIL-LINE\n' }] })
  const trail = JSON.parse(i.text).commit
  i = await internal('GET', 'log?repo=workspace&rev=wagu/trail&path=notes/t.md&n=5')
  let lg = JSON.parse(i.text)
  check(i.status === 200 && lg.length === 1 && lg[0].commit === trail && lg[0].subject === 'T' && lg[0].trailers['Wagu-Thread'] === TH && lg[0].trailers['Wagu-Task'] === 'y', 'log by path: that commit only, with its trailers (the last value wins)', i.text)
  i = await internal('GET', 'log?repo=workspace&rev=wagu/trail&path=sites/main/content/p.md,README.md&n=20')
  lg = JSON.parse(i.text)
  check(i.status === 200 && lg.length > 0 && !lg.some((e) => e.commit === trail) && lg.every((e) => e.trailers && typeof e.trailers === 'object'), 'log by other paths: not that commit', i.text)
  i = await internal('GET', `diff?repo=workspace&from=${trail0}&to=wagu/trail&path=notes/t.md`)
  check(i.status === 200 && /\+\+\+ b\/notes\/t\.md/.test(i.text) && /\n\+TRAIL-LINE/.test(i.text), 'diff between two revisions, for a path', i.text)
  i = await internal('GET', `diff?repo=workspace&from=${trail0}&to=wagu/trail&path=sites/main/hugo.toml`)
  check(i.status === 200 && i.text === '', 'diff of an unchanged path: empty', i.text)
  i = await internal('GET', 'log?repo=workspace&rev=main&path=../x')
  const i2 = await internal('GET', `diff?repo=workspace&from=${trail0}&to=wagu/trail&path=a/../../x`)
  check(i.status === 422 && i2.status === 422, `log and diff: a path out of the repository refused (${i.status}, ${i2.status})`)
  // Paths are literal: a glob or pathspec magic matches nothing.
  i = await internal('GET', 'log?repo=workspace&rev=wagu/trail&path=notes/*&n=5')
  const i3 = await internal('GET', `diff?repo=workspace&from=${trail0}&to=wagu/trail&path=${encodeURIComponent(':(glob)**')}`)
  check(i.status === 200 && JSON.parse(i.text).length === 0 && i3.status === 200 && i3.text === '', 'log and diff: paths literal (no glob, no magic)', [i.text, i3.text])
  // A proposal decided as it was shown: merge that commit, delete only if
  // the branch did not move since.
  i = await internal('POST', 'commit', { repo: 'workspace', branch: 'wagu/trail', who: { login: 'ana', role: 'admin' }, message: 'T2', changes: [{ path: 'notes/t2.md', content: 'LATER\n' }] })
  const trail2 = JSON.parse(i.text).commit
  i = await internal('POST', 'merge', { repo: 'workspace', branch: 'wagu/trail', commit: trail, into: 'main', who: { login: 'ana', role: 'admin' }, message: 'Pinned' })
  const pinned = JSON.parse(i.text).commit
  const tree = sh(join(T, 'repos/workspace.git'), 'ls-tree', '-r', '--name-only', pinned)
  check(i.status === 200 && /notes\/t\.md/.test(tree) && !/notes\/t2\.md/.test(tree), 'merge of a given commit of the branch: not what came after', i.text)
  i = await internal('POST', 'branch-delete', { repo: 'workspace', name: 'wagu/trail', expect: trail })
  check(i.status === 422 && /changed meanwhile/.test(i.text) && (await internal('GET', 'rev?repo=workspace&rev=wagu/trail')).text === trail2, 'branch delete with an old expect: refused, kept', i.text)
  i = await internal('POST', 'branch-delete', { repo: 'workspace', name: 'wagu/trail', expect: trail2 })
  check(i.status === 200 && (await internal('GET', 'rev?repo=workspace&rev=wagu/trail')).status === 404, 'branch delete with its head as expect', i.text)

  // GitHub moved (the operator): sync fast-forwards.
  const op = join(T, 'op'); sh(T, 'clone', '-q', gh, op)
  writeFileSync(join(op, 'README.md'), 'hi\n'); sh(op, 'add', '-A'); sh(op, 'commit', '-qm', 'readme'); sh(op, 'push', '-q', 'origin', 'main')
  i = await internal('POST', 'sync', { repo: 'workspace' })
  check(i.status === 200 && /fast-forwarded: main/.test(i.text), 'sync: fast-forward from GitHub', i.text)
  // Someone pushes the team's memory to main on GitHub: a proposal, main put back.
  const mainBefore = ghHead(gh, 'main')
  sh(op, 'pull', '-q', 'origin', 'main')
  mkdirSync(join(op, 'assistant'), { recursive: true })
  writeFileSync(join(op, 'assistant/context.md'), 'pushed on GitHub\n'); sh(op, 'add', '-A'); sh(op, 'commit', '-qm', 'memory on GitHub'); sh(op, 'push', '-q', 'origin', 'main')
  const pushed = ghHead(gh, 'main')
  i = await internal('POST', 'sync', { repo: 'workspace' })
  const prop = `wagu/memoire-github-${pushed.slice(0, 7)}`
  check(i.status === 200 && i.text.includes(`kept as the proposal ${prop}`), 'sync: main on GitHub touching a guarded path becomes a proposal', i.text)
  check(ghHead(gh, 'main') === mainBefore && (await internal('GET', 'rev?repo=workspace&rev=main')).text === mainBefore, 'sync: main put back on GitHub, not moved here', [ghHead(gh, 'main'), mainBefore])
  check((await internal('GET', `rev?repo=workspace&rev=${prop}`)).text === pushed && ghHead(gh, prop) === pushed, 'sync: the proposal branch here and on GitHub', prop)
  i = await internal('POST', 'sync', { repo: 'workspace' })
  check(i.status === 200 && !/kept as the proposal/.test(i.text), 'sync again: nothing more', i.text)


  // -------------------------------------------- their own GitHub (token)
  const basic = (t) => `Basic ${Buffer.from(`x-access-token:${t}`).toString('base64')}`
  r = await admin.call('file_read', { repo: 'their', path: 'app.py' })
  check(!r.error && r.text.includes('print("hi")') && ghAuths.includes(basic(tok1)), 'token: cloned over HTTPS with the token (an Authorization header)', r.text)
  r = await admin.call('branch_create', { repo: 'their', name: 'wagu/t' })
  r = await admin.call('file_write', { repo: 'their', branch: 'wagu/t', path: 'b.txt', content: 'b\n', message: 'b' })
  check(!r.error && ghHead(ghTheir, 'wagu/t').length === 40, 'token: a commit pushed to their GitHub', r.text)
  // Renewed in place (wgd-cp, every 50 min): the next fetch uses the new one.
  ghToken = tok2; writeFileSync(tokenFile, tok2 + '\n'); ghAuths = []
  i = await internal('POST', 'sync', { repo: 'their' })
  check(i.status === 200 && ghAuths.includes(basic(tok2)) && !ghAuths.includes(basic(tok1)), 'token: renewed in its file, used at once', i.text + JSON.stringify(ghAuths))
  ghToken = tok3
  i = await internal('POST', 'sync', { repo: 'their' })
  check(i.status !== 200 || /fail|denied|401|error/i.test(i.text), 'token: an expired token, the sync says so', i.text)
  check(!JSON.stringify(execFileSync('ps', ['-eo', 'args'], { encoding: 'utf8' })).includes(tok2), 'token: never on a command line')

  // -------------------------------------------------------- git over HTTP
  i = await internal('POST', 'token', { who: { login: 'bob', email: 'bob@example.com', role: 'member' }, repos: ['workspace'] })
  const token = JSON.parse(i.text).token
  check(i.status === 200 && /^[0-9a-f]{48}$/.test(token), 'token issued', i.text)
  const hdr = (t) => ['-c', `http.extraHeader=Authorization: Bearer ${t}`]
  const vm = join(T, 'vm')
  let g = await gitNet(T, ...hdr('wrong'), 'clone', '-q', `${BASE}/r/workspace`, join(T, 'nope'))
  check(!g.ok, 'clone with a bad token refused', g.out)
  g = await gitNet(T, ...hdr(token), 'clone', '-q', `${BASE}/r/tools`, join(T, 'nope2'))
  check(!g.ok && /not found|404/i.test(g.out), 'token for another repo: 404', g.out)
  g = await gitNet(T, ...hdr(token), 'clone', '-q', `${BASE}/r/workspace`, vm)
  check(g.ok && readFileSync(join(vm, 'README.md'), 'utf8') === 'hi\n', 'clone over HTTP', g.out)
  sh(vm, 'config', 'user.name', 'bob'); sh(vm, 'config', 'user.email', 'bob@example.com')
  sh(vm, 'checkout', '-q', 'wagu/demo')
  writeFileSync(join(vm, 'sites/main/layouts/vm.html'), 'from the vm\n'); sh(vm, 'add', '-A'); sh(vm, 'commit', '-qm', 'From the VM')
  g = await gitNet(vm, ...hdr(token), 'push', 'origin', 'wagu/demo')
  check(g.ok && ghHead(gh, 'wagu/demo') === sh(vm, 'rev-parse', 'HEAD'), 'push a proposal branch: checked, mirrored on GitHub', g.out)
  check(checks.at(-1).meta.changed.some((x) => x.path === 'sites/main/layouts/vm.html') && checks.at(-1).hasHugo, 'the push was checked (quarantined objects archived)', JSON.stringify(checks.at(-1)))
  writeFileSync(join(vm, 'sites/main/layouts/broken.html'), '{{'); sh(vm, 'add', '-A'); sh(vm, 'commit', '-qm', 'Broken')
  g = await gitNet(vm, ...hdr(token), 'push', 'origin', 'wagu/demo')
  check(!g.ok && /refused by the site's checks/.test(g.out) && /does not build/.test(g.out), 'broken push refused, with the reason', g.out)
  sh(vm, 'reset', '-q', '--hard', 'HEAD~1')
  sh(vm, 'checkout', '-q', 'main'); writeFileSync(join(vm, 'x.txt'), 'x'); sh(vm, 'add', '-A'); sh(vm, 'commit', '-qm', 'x')
  g = await gitNet(vm, ...hdr(token), 'push', 'origin', 'main')
  check(!g.ok && /protected/.test(g.out), 'push to main refused', g.out)
  g = await gitNet(vm, ...hdr(token), 'push', 'origin', 'main:refs/heads/wagu/new')
  check(!g.ok && /not created here/.test(g.out), 'new branch refused on the workspace', g.out)
  sh(vm, 'checkout', '-q', 'wagu/demo'); sh(vm, 'commit', '-q', '--amend', '-m', 'rewritten')
  g = await gitNet(vm, ...hdr(token), 'push', '-f', 'origin', 'wagu/demo')
  check(!g.ok && /force push/.test(g.out), 'force push refused on a checked repo', g.out)
  g = await gitNet(vm, ...hdr(token), 'push', 'origin', ':wagu/demo')
  check(!g.ok, 'delete over HTTP refused', g.out)

  // ------------------------------------------- personal repositories (memory)
  r = await member.call('repo_list')
  check(!r.error && /## user-bob/.test(r.text) && /yours only/.test(r.text) && !/user-ana/.test(r.text), 'repo_list: my personal repository, not the others\'', r.text)
  r = await member.call('file_write', { repo: 'user-bob', branch: 'main', path: 'context.md', content: 'Bob aime le thé.\n' })
  check(!r.error, 'my personal repository: I write its main', r.text)
  r = await member.call('file_read', { repo: 'user-bob', path: 'context.md' })
  check(!r.error && r.text.includes('thé'), 'and read it back', r.text)
  r = await admin.call('file_read', { repo: 'user-bob', path: 'context.md' })
  check(r.error && /someone else/.test(r.text), 'someone else\'s, even for an admin: not read', r.text)
  r = await admin.call('file_write', { repo: 'user-bob', branch: 'main', path: 'x.md', content: 'x' })
  check(r.error && /someone else/.test(r.text), 'nor written', r.text)
  i = await internal('POST', 'token', { who: { login: 'ana', email: 'ana@example.com', role: 'admin' }, repos: ['user-bob'] })
  check(i.status === 422, 'no git access to someone else\'s for the VM', i.text)
  i = await internal('POST', 'token', { who: { login: 'bob', email: 'bob@example.com', role: 'member' }, repos: ['user-bob'] })
  check(i.status === 200, 'my own: yes', i.text)

  // No secret in a personal repository (lib/secrets, as the agent's memory tools).
  const mine = JSON.parse(i.text).token
  r = await member.call('file_write', { repo: 'user-bob', branch: 'main', path: 'notes/wifi.md', content: '# Wi-Fi\nmdp: Atelier#42\n' })
  check(r.error && /refused, nothing was saved: this looks like a password/.test(r.text), 'personal: a password in a file, refused', r.text)
  r = await member.call('file_replace', { repo: 'user-bob', branch: 'main', path: 'context.md', old: 'thé', new: 'thé ; clé sk-or-v1-0123456789abcdef0123456789abcdef' })
  check(r.error && /an API key or token/.test(r.text), 'personal: a key in a replaced passage, refused', r.text)
  r = await member.call('file_write', { repo: 'user-bob', branch: 'main', path: 'notes/a.md', content: '# A\n', message: 'from ghp_0123456789abcdefghijABCDEFGHIJ012345' })
  check(r.error && /an API key or token/.test(r.text), 'personal: a key in the message, refused', r.text)
  r = await member.call('src_apply', { repo: 'user-bob', branch: 'main', changes: [{ path: 'notes/b.md', op: 'write', content: '# B\n' }, { path: 'notes/iban.md', op: 'write', content: 'IBAN : CH93 0076 2011 6238 5295 7\n' }] })
  i = await internal('GET', 'file?repo=user-bob&path=notes/b.md')
  check(r.error && /an IBAN/.test(r.text) && i.status === 404, 'personal: a batch with an IBAN, nothing saved', r.text)
  r = await member.call('file_write', { repo: 'user-bob', branch: 'main', path: 'notes/wifi.md', content: '# Wi-Fi\nLe mot de passe est dans mon gestionnaire.\n' })
  check(!r.error, 'personal: where it is, not the secret: fine', r.text)
  r = await admin.call('file_write', { repo: 'their', branch: 'wagu/t', path: 'x.cfg', content: 'password = Bijoux2024!\n' })
  check(!r.error, 'a team repository: not filtered (code, its own rules)', r.text)
  // Pushed from the code workspace: the same.
  const pv = join(T, 'pvm')
  g = await gitNet(T, ...hdr(mine), 'clone', '-q', `${BASE}/r/user-bob`, pv)
  check(g.ok, 'personal: cloned over HTTP', g.out)
  sh(pv, 'config', 'user.name', 'bob'); sh(pv, 'config', 'user.email', 'bob@example.com')
  writeFileSync(join(pv, 'keys.env'), 'API_KEY=4f9a1c2e8b7d6a5f4e3d2c1b0a9f8e7d\n'); sh(pv, 'add', '-A'); sh(pv, 'commit', '-qm', 'keys')
  g = await gitNet(pv, ...hdr(mine), 'push', 'origin', 'main')
  check(!g.ok && /keys\.env: refused, nothing was saved: this looks like a password/.test(g.out), 'personal push: a secret in a file, refused', g.out)
  sh(pv, 'reset', '-q', '--hard', 'origin/main')
  writeFileSync(join(pv, 'notes/c.md'), '# C\n'); sh(pv, 'add', '-A'); sh(pv, 'commit', '-qm', 'token ghp_0123456789abcdefghijABCDEFGHIJ012345')
  g = await gitNet(pv, ...hdr(mine), 'push', 'origin', 'main')
  check(!g.ok && /a commit message: refused/.test(g.out), 'personal push: a secret in a message, refused', g.out)
  sh(pv, 'commit', '-q', '--amend', '-m', 'note C')
  g = await gitNet(pv, ...hdr(mine), 'push', 'origin', 'main')
  i = await internal('GET', 'file?repo=user-bob&path=notes/c.md')
  check(g.ok && i.status === 200, 'personal push: clean, accepted', g.out)
  i = await internal('GET', 'files?repo=user-ana')
  check(i.status === 200 && JSON.parse(i.text).files.length === 0 && JSON.parse(i.text).commit?.length === 40, 'internal: a new personal repository, empty, with its main', i.text)
  i = await internal('GET', 'file?repo=user-bob&path=context.md')
  check(i.status === 200 && i.text.includes('thé'), 'internal: a file', i.text)
  i = await internal('GET', 'file?repo=user-bob&path=nope.md')
  check(i.status === 404, `internal: no such file, 404 (${i.status})`)
  i = await internal('GET', 'files?repo=workspace&path=sites/main/content')
  check(i.status === 200 && JSON.parse(i.text).files.some((f) => f.path.endsWith('.md')), 'internal: the files of a folder', i.text)
  // #56: git failing for a moment (the repository unreadable) is an error,
  // never « empty » (the agent would take every task for gone).
  const wsDir = join(T, 'repos', 'workspace.git'), wsMode = statSync(wsDir).mode & 0o777
  chmodSync(wsDir, 0o000)
  const i56 = [await internal('GET', 'files?repo=workspace'), await internal('GET', 'rev?repo=workspace&rev=main')]
  chmodSync(wsDir, wsMode)
  check(i56.every((x) => x.status === 503) && !/"commit":\s*null/.test(i56[0].text), `#56: git failing: files and rev are 503, no empty list (${i56.map((x) => x.status)})`, i56.map((x) => x.text))
  i = await internal('GET', 'files?repo=workspace')
  check(i.status === 200 && JSON.parse(i.text).commit?.length === 40, '#56: …and fine again once git is', i.text)
  // Backlog 13: the team's repositories for wgd-agent's pull requests (local "GitHubs" here: no github name).
  i = await internal('GET', 'repos')
  const repoList = i.status === 200 ? JSON.parse(i.text) : []
  check(repoList.map((r) => r.name).join(',') === 'workspace,tools,their' && repoList.every((r) => r.github === null && r.protected[0] === r.default_branch) && !repoList.some((r) => r.name.startsWith('user-')),
    'internal: repos, without the personal ones, the default branch protected first', i.text)
  i = await fetch(`${BASE}/internal/repos`)
  check(i.status === 403, `internal: repos needs the key (${i.status})`)
  i = await internal('GET', 'files?repo=user-..%2Fworkspace')
  check(i.status === 422, `internal: no path trick in a login (${i.status})`, i.text)
} catch (e) {
  check(false, 'unexpected error', e.stack)
} finally {
  server.kill()
  checker.close()
  ghHttp.close()
}
log(`${pass} passed, ${fail} failed (${T})`)
process.exit(fail ? 1 : 0)

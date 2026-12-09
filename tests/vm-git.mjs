// Code workspace <-> the team's repositories, end to end: the WebUI open in
// headless Chromium (the VM runs there), MCP clients in IronClaw's place for
// mcp-vm, mcp-site and mcp-git (same user). A proposal is started on the
// site; its branch is cloned in the VM (vm_git_clone: git.internal is
// mcp-git, through mcp-vm's WISP relay), edited, built and pushed there:
// checked by mcp-site, a broken push refused, main protected. Discarded.
// env: CHROMIUM, PUPPETEER, BASE_URL, BASIC_AUTH=user:password,
//      VM_MCP_URL, SITE_MCP_URL, GIT_MCP_URL (container addresses),
//      MCP_HOST (their public name), MCP_BEARER (the same user)
const { default: puppeteer } = await import(process.env.PUPPETEER)
const http = await import('node:http')
const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 600)}`) }

/** HTTP with a Host override (the servers accept their public name only). */
function request(url, { method = 'GET', headers = {}, body } = {}) {
  const u = new URL(url)
  return new Promise((resolve, reject) => {
    const req = http.request({ host: u.hostname, port: u.port, path: u.pathname + u.search, method, headers: { ...headers, Host: process.env.MCP_HOST } }, (res) => {
      const chunks = []
      res.on('data', (c) => chunks.push(c))
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }))
    })
    req.on('error', reject)
    req.end(body)
  })
}

async function mcp(url) {
  let session = null, id = 0
  const post = async (body) => {
    const r = await request(url, {
      method: 'POST',
      headers: { Authorization: `Bearer ${process.env.MCP_BEARER}`, 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'mcp-session-id': session } : {}) },
      body: JSON.stringify(body)
    })
    session ??= r.headers['mcp-session-id']
    const text = r.body.toString()
    if (r.status >= 300) throw new Error(`HTTP ${r.status}: ${text}`)
    if (body.id == null) return null
    const json = (r.headers['content-type'] ?? '').includes('event-stream')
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


const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, headless: true, args: ['--no-sandbox'], protocolTimeout: 600_000 })
let proposal = null
const site = await mcp(process.env.SITE_MCP_URL)
try {
  const vm = await mcp(process.env.VM_MCP_URL), git = await mcp(process.env.GIT_MCP_URL)
  const vmTools = await vm.list(), siteTools = await site.list(), gitTools = await git.list()
  check(vmTools.includes('vm_git_clone') && !vmTools.includes('vm_import_site') && !vmTools.includes('vm_export_tar'), 'mcp-vm: vm_git_clone, no archive tools', vmTools.join(' '))
  check(!siteTools.some((t) => /^(file_|src_)|load_from_vm/.test(t)) && siteTools.includes('proposal_publish'), 'mcp-site: no code tools left', siteTools.join(' '))
  check(['repo_list', 'file_read', 'src_apply', 'git_diff'].every((t) => gitTools.includes(t)), 'mcp-git: its tools', gitTools.join(' '))

  // Internal routes: the key.
  const siteBase = new URL(process.env.SITE_MCP_URL).origin, gitBase = new URL(process.env.GIT_MCP_URL).origin
  let r = await request(`${siteBase}/internal/check`, { method: 'POST' })
  check(r.status === 403, `site check without the key: ${r.status}`)
  r = await request(`${gitBase}/internal/token`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{"who":{"login":"x"},"repos":["workspace"]}' })
  check(r.status === 403, `git token without the key: ${r.status}`)
  r = await request(`${gitBase}/r/workspace/info/refs?service=git-upload-pack`)
  check(r.status === 401, `git over HTTP without a token: ${r.status}`)

  r = await git.call('repo_list')
  check(!r.error && /## workspace/.test(r.text) && /wagu\/\*/.test(r.text), 'repo_list: the workspace', r.text)

  const page = await browser.newPage()
  const [username, ...rest] = process.env.BASIC_AUTH.split(':')
  await page.authenticate({ username, password: rest.join(':') })
  await page.goto(process.env.BASE_URL, { waitUntil: 'networkidle2' })
  for (let i = 0; i < 40; i++) { r = await vm.call('vm_status'); if (/page connected/.test(r.text)) break; await new Promise((s) => setTimeout(s, 250)) }
  check(/page connected/.test(r.text), 'page connected', r.text)
  r = await vm.call('vm_use')
  check(!r.error && /Machine ready/.test(r.text), 'vm_use', r.text)

  r = await site.call('proposal_start', { title: 'Test depuis la VM' })
  proposal = r.text.match(/^proposal `([a-z0-9-]+)`/)?.[1]
  check(!r.error && proposal, `proposal_start (${proposal})`, r.text)
  const branch = `wagu/${proposal}`

  let tc = Date.now()
  r = await vm.call('vm_git_clone', { repo: 'workspace', branch, folder: 'site' })
  log(`vm_git_clone (${((Date.now() - tc) / 1000).toFixed(1)}s):`, JSON.stringify(r.text))
  check(!r.error && /cloned into ~\/work\/site/.test(r.text) && r.text.includes(branch) && !/Bearer [0-9a-f]/.test(r.text), 'vm_git_clone: the proposal branch in ~/work/site (token not shown)', r.text)
  r = await vm.call('vm_exec', { command: 'cd site && git branch --show-current && git config user.name && test -f sites/main/hugo.toml && echo ok' })
  check(!r.error && r.text.includes(branch) && r.text.includes(username) && /ok\s*$/.test(r.text), 'on the branch, as the user', r.text)
  tc = Date.now()
  r = await vm.call('vm_exec', { command: 'cd site/sites/main && hugo --quiet -d /tmp/out && ls /tmp/out/index.html', timeout_s: 300 })
  log(`hugo in the VM (${((Date.now() - tc) / 1000).toFixed(1)}s)`)
  check(!r.error && /\/tmp\/out\/index.html/.test(r.text), 'the site builds in the VM (hugo)', r.text)

  // Edit, commit, push: checked by mcp-site.
  const css = (await vm.call('vm_exec', { command: 'cd site/sites/main && ls assets/css/*.css static/css/*.css 2>/dev/null | head -1' })).text.split('\n')[1].trim()
  log('css file:', css)
  r = await vm.call('vm_exec', { command: `cd site/sites/main && printf '\\n/* from the VM */\\n.vm-test{color:red}\\n' >> ${css} && mkdir -p layouts/_partials && printf '<p class="vm-test">vm</p>\\n' > layouts/_partials/vm-test.html && git add -A && git commit -qm 'Test VM' && git push -q 2>&1; echo "push=$?"`, timeout_s: 300 })
  check(!r.error && /push=0/.test(r.text), 'push from the VM accepted (checked)', r.text)
  r = await git.call('file_read', { repo: 'workspace', rev: branch, path: `sites/main/${css}` })
  check(r.text.includes('.vm-test{color:red}'), 'the change is on the proposal branch', r.text.slice(-200))
  r = await git.call('git_log', { repo: 'workspace', rev: branch, n: 1 })
  check(new RegExp(`${username}: Test VM`).test(r.text), 'authored by the user', r.text)
  const good = (await vm.call('vm_exec', { command: 'cd site && git rev-parse HEAD' })).text.split('\n')[1].trim()

  // A broken template: refused, with the reason; the branch keeps the good version.
  r = await vm.call('vm_exec', { command: 'cd site/sites/main && printf "{{ if }}\\n" > layouts/_partials/vm-test.html && git commit -qam broken && git push 2>&1; echo "push=$?"', timeout_s: 300 })
  check(/push=1/.test(r.text) && /does not build/.test(r.text) && /vm-test.html/.test(r.text), 'broken push refused, reason shown', r.text)
  r = await git.call('git_log', { repo: 'workspace', rev: branch, n: 1 })
  check(r.text.startsWith(good.slice(0, 7)), 'branch unchanged', r.text)
  await vm.call('vm_exec', { command: 'cd site && git reset -q --hard HEAD~1' })

  // main is protected; another branch cannot be created.
  r = await vm.call('vm_exec', { command: 'cd site && git push origin HEAD:main 2>&1; echo "push=$?"' })
  check(/push=1/.test(r.text) && /protected/.test(r.text), 'push to main refused', r.text)
  r = await vm.call('vm_exec', { command: 'cd site && git push origin HEAD:refs/heads/wagu/other 2>&1; echo "push=$?"' })
  check(/push=1/.test(r.text) && /not created here/.test(r.text), 'new branch refused', r.text)

  // Renew the access; reach nothing else through git.internal.
  r = await vm.call('vm_git_clone', { repo: 'workspace', branch, folder: 'site' })
  check(!r.error && /access renewed, fetched/.test(r.text), 'vm_git_clone again: access renewed', r.text)
  r = await vm.call('vm_git_clone', { repo: 'nope' })
  check(r.error && /unknown repository/.test(r.text), 'unknown repository: clear error', r.text)
  r = await vm.call('vm_git_clone', { repo: "x'; id" })
  check(r.error && /not a repository name/.test(r.text), 'repository name validated', r.text)
  r = await vm.call('vm_exec', { command: 'curl -s -m 5 -o /dev/null -w "%{http_code}" http://git.internal:8000/health; echo " rc=$?"; curl -s -m 5 http://git.internal/internal/branches?repo=workspace; echo " rc=$?"' })
  check(!/^exit 0\n200/.test(r.text) && /internal only/.test(r.text), 'only port 80 of git.internal; its internal API needs the key', r.text)

  // The site sees it: preview.
  r = await site.call('proposal_preview', { proposal })
  check(!r.error && /vm-test\.html/.test(r.text), 'proposal_preview lists the VM\'s changes', r.text)
} finally {
  if (proposal) {
    const d = await site.call('proposal_discard', { proposal })
    log('discarded:', d.text.slice(0, 80))
  }
  await browser.close()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

// Code workspace <-> site editor, end to end: the WebUI open in headless
// Chromium (the VM runs there), MCP clients in IronClaw's place for mcp-vm
// and mcp-site (same user). The site goes into the VM (vm_import_site), is
// edited and built there, comes back as an archive (vm_export_tar) and is
// loaded into a proposal (load_from_vm), which is then discarded.
// env: CHROMIUM, PUPPETEER, BASE_URL, BASIC_AUTH=user:password, OUT,
//      VM_MCP_URL, SITE_MCP_URL (container addresses), MCP_HOST (their
//      public name), MCP_BEARER (the same user), INTERNAL_KEY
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
  const vm = await mcp(process.env.VM_MCP_URL)
  const vmTools = await vm.list(), siteTools = await site.list()
  check(vmTools.includes('vm_import_site') && vmTools.includes('vm_export_tar') && siteTools.includes('load_from_vm'), 'tools listed (vm_import_site, vm_export_tar, load_from_vm)')

  // The internal routes: the key, and the same user.
  const vmBase = new URL(process.env.VM_MCP_URL).origin, siteBase = new URL(process.env.SITE_MCP_URL).origin
  let r = await request(`${siteBase}/internal/site.tgz`)
  check(r.status === 403, `site.tgz without the key: ${r.status}`)
  r = await request(`${siteBase}/internal/site.tgz`, { headers: { 'x-wgd-internal-key': 'x'.repeat(64) } })
  check(r.status === 403, `site.tgz with a wrong key: ${r.status}`)
  r = await request(`${vmBase}/internal/export/abc`, { headers: { 'x-wgd-internal-key': process.env.INTERNAL_KEY, 'x-wgd-user': 'nobody' } })
  check(r.status === 404, `unknown export: ${r.status}`)

  const page = await browser.newPage()
  const [username, ...rest] = process.env.BASIC_AUTH.split(':')
  await page.authenticate({ username, password: rest.join(':') })
  await page.goto(process.env.BASE_URL, { waitUntil: 'networkidle2' })
  for (let i = 0; i < 40; i++) { r = await vm.call('vm_status'); if (/page connected/.test(r.text)) break; await new Promise((s) => setTimeout(s, 250)) }
  check(/page connected/.test(r.text), 'page connected', r.text)

  r = await vm.call('vm_use')
  check(!r.error && /Fresh machine/.test(r.text), 'vm_use', r.text)
  let tc = Date.now()
  r = await vm.call('vm_import_site')
  log(`vm_import_site (${((Date.now() - tc) / 1000).toFixed(1)}s):`, JSON.stringify(r.text))
  check(!r.error && /unpacked in \/home\/user\/work\/site/.test(r.text) && /loaded the live site: \d+ files/.test(r.text), 'vm_import_site: the live site in ~/work/site', r.text)
  r = await vm.call('vm_exec', { command: 'cd site && git log --oneline | wc -l && test -f hugo.toml && ls -d public 2>/dev/null; git status --porcelain | wc -l' })
  check(!r.error && /^exit 0\n1\n0\n?$/.test(r.text), 'a git repository with one commit, clean, no public/', r.text)
  r = await vm.call('vm_import_site')
  check(r.error && /not empty/.test(r.text), 'importing over a folder refused', r.text)
  tc = Date.now()
  r = await vm.call('vm_exec', { command: 'cd site && hugo --quiet -d /tmp/out && ls /tmp/out/index.html', timeout_s: 300 })
  log(`hugo in the VM (${((Date.now() - tc) / 1000).toFixed(1)}s)`)
  check(!r.error && /^exit 0\n\/tmp\/out\/index.html/.test(r.text), 'the site builds in the VM (hugo)', r.text)

  // Edit in the VM: a CSS rule appended, a new partial, an image (skipped later), a build output (left out).
  const css = (await vm.call('vm_exec', { command: 'cd site && ls assets/css/*.css static/css/*.css 2>/dev/null | grep -v wagulu.css | head -1' })).text.split('\n')[1].trim()
  log('css file:', css)
  r = await vm.call('vm_exec', { command: `cd site && printf '\\n/* from the VM */\\n.vm-test{color:red}\\n' >> ${css} && mkdir -p layouts/_partials && printf '<p class="vm-test">vm</p>\\n' > layouts/_partials/vm-test.html && head -c 300 /dev/urandom > static/vm-test.png && hugo --quiet && git status --porcelain` })
  check(!r.error && /^exit 0\n/.test(r.text), 'edited in the VM', r.text)

  r = await vm.call('vm_export_tar', { folder: 'site' })
  const exportId = r.text.match(/export_id: ([0-9a-f]+)/)?.[1]
  check(!r.error && exportId, 'vm_export_tar gives an export_id', r.text)
  r = await request(`${vmBase}/internal/export/${exportId}`, { headers: { 'x-wgd-internal-key': process.env.INTERNAL_KEY, 'x-wgd-user': 'someone-else' } })
  check(r.status === 404, `another user cannot fetch it: ${r.status}`)
  r = await request(`${vmBase}/internal/export/${exportId}`, { headers: { 'x-wgd-user': username } })
  check(r.status === 403, `without the key: ${r.status}`)

  r = await site.call('proposal_start', { title: 'Test depuis la VM' })
  proposal = r.text.match(/`([a-z0-9-]+)`/)?.[1] ?? r.text.match(/proposal[^a-z0-9]*([a-z0-9-]{6,})/i)?.[1]
  check(!r.error && proposal, `proposal_start (${proposal})`, r.text)
  r = await site.call('load_from_vm', { proposal, export_id: exportId, summary: 'Test: chargé depuis la VM' })
  log('load_from_vm:', JSON.stringify(r.text))
  check(!r.error && r.text.includes(`written: ${css}`) && r.text.includes('written: layouts/_partials/vm-test.html') && /static\/vm-test\.png \(not a text file\)/.test(r.text) && !/favicon/.test(r.text) && !/public\//.test(r.text), 'load_from_vm: changed files written, new image skipped (unchanged ones not listed), public/ left out', r.text)
  r = await site.call('file_read', { proposal, path: css })
  check(r.text.includes('.vm-test{color:red}'), 'the change is in the proposal', r.text.slice(-200))
  r = await site.call('load_from_vm', { proposal, export_id: exportId })
  check(!r.error && /no change/.test(r.text), 'loading the same export again: no change', r.text)

  // A change that does not build: nothing applied.
  await vm.call('vm_exec', { command: 'cd site && printf "{{ if }}\\n" > layouts/_partials/vm-test.html' })
  const bad = (await vm.call('vm_export_tar', { folder: 'site' })).text.match(/export_id: ([0-9a-f]+)/)?.[1]
  r = await site.call('load_from_vm', { proposal, export_id: bad })
  check(r.error && /does not build/.test(r.text), 'a broken template: nothing applied', r.text)
  r = await site.call('file_read', { proposal, path: 'layouts/_partials/vm-test.html' })
  check(r.text.includes('class="vm-test"'), 'the proposal kept the good version', r.text)

  r = await site.call('load_from_vm', { proposal, export_id: 'ffffffffffffffffffffffff' })
  check(r.error && /unknown or expired/.test(r.text), 'unknown export_id: clear error', r.text)
  r = await vm.call('vm_export_tar', { folder: 'nope' })
  check(r.error && /no such folder/.test(r.text), 'export of a missing folder: clear error', r.text)
} finally {
  if (proposal) {
    const d = await site.call('proposal_discard', { proposal })
    log('discarded:', d.text.slice(0, 80))
  }
  await browser.close()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

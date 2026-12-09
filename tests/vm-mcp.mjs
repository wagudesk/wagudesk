// mcp-vm end to end: the WebUI open in headless Chromium (vm.js connects the
// bridge), and an MCP client in IronClaw's place calling the vm_* tools.
// env: CHROMIUM, PUPPETEER, BASE_URL, BASIC_AUTH=user:password, MCP_URL,
//      MCP_BEARER (the same user), MCP_BEARER_OTHER (another user, no tab), OUT
const { default: puppeteer } = await import(process.env.PUPPETEER)
const t0 = Date.now()
const ts = () => `${((Date.now() - t0) / 1000).toFixed(1)}s`
const log = (...a) => console.log(ts(), ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 400)}`) }

/** A minimal MCP client (streamable HTTP). */
/** fetch, or http.request when MCP_HOST overrides the Host header (mcp-vm
 * accepts its public name only, as the edge sends it; fetch cannot set Host). */
async function request(url, { method, headers, body }) {
  if (!process.env.MCP_HOST) return fetch(url, { method, headers, body })
  const http = await import('node:http')
  const u = new URL(url)
  return new Promise((resolve, reject) => {
    const req = http.request({ host: u.hostname, port: u.port, path: u.pathname, method, headers: { ...headers, Host: process.env.MCP_HOST } }, (res) => {
      const chunks = []
      res.on('data', (c) => chunks.push(c))
      res.on('end', () => {
        const text = Buffer.concat(chunks).toString()
        resolve({ ok: res.statusCode < 300, status: res.statusCode, headers: { get: (k) => res.headers[k.toLowerCase()] ?? null }, text: async () => text })
      })
    })
    req.on('error', reject)
    req.end(body)
  })
}

async function mcp(bearer) {
  let session = null, id = 0
  const post = async (body) => {
    const r = await request(process.env.MCP_URL, {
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

const browser = await puppeteer.launch({
  executablePath: process.env.CHROMIUM, headless: true,
  args: ['--no-sandbox', '--window-size=1280,900'], protocolTimeout: 600_000,
  defaultViewport: { width: 1280, height: 900 }
})
const errors = []
try {
  const me = await mcp(process.env.MCP_BEARER)
  const other = await mcp(process.env.MCP_BEARER_OTHER)
  const tools = await me.list()
  check(['vm_use', 'vm_exec', 'vm_read', 'vm_write', 'vm_replace', 'vm_stop', 'vm_status'].every((t) => tools.includes(t)), `tools listed: ${tools.join(' ')}`)
  // The page's links (bridge, WISP) only through the gateway: its key required.
  if (process.env.MCP_HOST) {
    const base = new URL(process.env.MCP_URL)
    for (const p of ['/bridge', '/wisp/']) {
      const r = await request(`${base.origin}${p}`, { method: 'GET', headers: { Connection: 'Upgrade', Upgrade: 'websocket', 'Sec-WebSocket-Version': '13', 'Sec-WebSocket-Key': 'dGhlIHNhbXBsZSBub25jZQ==', 'X-Wgd-User': process.env.BASIC_AUTH.split(':')[0] } })
      check(r.status === 403, `${p} without the gateway's key: refused (${r.status})`)
    }
  }
  let r = await me.call('vm_status')
  check(/not connected/.test(r.text), 'no page yet: vm_status says so', r.text)
  r = await me.call('vm_exec', { command: 'true' })
  check(r.error && /not connected/.test(r.text), 'no page yet: vm_exec is a clear error', r.text)

  const page = await browser.newPage()
  const [username, ...rest] = process.env.BASIC_AUTH.split(':')
  await page.authenticate({ username, password: rest.join(':') })
  page.on('pageerror', (e) => errors.push('pageerror: ' + e))
  page.on('console', (m) => { if (m.type() === 'error' && !/^\[(host|net)\] /.test(m.text())) errors.push(m.text().slice(0, 300)) })
  await page.goto(process.env.BASE_URL, { waitUntil: 'networkidle2' })
  for (let i = 0; i < 40 && /not connected/.test(r.text); i++) { await new Promise((s) => setTimeout(s, 250)); r = await me.call('vm_status') }
  check(/page connected; machine: off/.test(r.text), 'page open: bridge connected, no machine yet', r.text)
  check(await page.$('#wgd-vm-drawer iframe') == null, 'no VM started by just opening the page')

  let tc = Date.now()
  r = await me.call('vm_use', { packages: ['jq'], repo: 'https://github.com/octocat/Hello-World' })
  log(`vm_use (${((Date.now() - tc) / 1000).toFixed(1)}s):`, JSON.stringify(r.text))
  check(!r.error && /Machine ready/.test(r.text) && /kept in the user.s browser/.test(r.text) && /installed: jq/.test(r.text) && /cloned/.test(r.text), 'vm_use: machine ready (files kept) + apk add + git clone', r.text)
  check(await page.$eval('#wgd-vm-drawer', (d) => d.hidden), 'the VM runs in the background (drawer hidden)')

  r = await me.call('vm_exec', { command: 'pwd; git log --oneline -1 | cut -c1-7; jq --version; whoami' })
  check(!r.error && /^exit 0\n\/home\/user\/work\n[0-9a-f]{7}\njq-[\d.]+\nuser/.test(r.text), 'vm_exec in ~/work, as user', r.text)
  r = await me.call('vm_exec', { command: 'echo out; echo err >&2; exit 3' })
  check(!r.error && /^exit 3\nout\nerr/.test(r.text), 'vm_exec: exit code, stdout+stderr', r.text)
  r = await me.call('vm_exec', { command: 'sleep 30', timeout_s: 2 })
  check(r.error && /timeout/.test(r.text), 'vm_exec: timeout', r.text)

  r = await me.call('vm_write', { path: 'notes/a b.txt', content: 'hello\nworld $(id) `x`\n' })
  check(!r.error && /written: notes\/a b.txt \(\d+ bytes\)/.test(r.text), 'vm_write (new dir, spaces, shell chars kept as text)', r.text)
  r = await me.call('vm_read', { path: 'notes/a b.txt' })
  check(r.text === 'hello\nworld $(id) `x`\n', 'vm_read: exact content back', JSON.stringify(r.text))
  r = await me.call('vm_replace', { path: 'notes/a b.txt', old: 'world', new: 'wagu' })
  const after = await me.call('vm_read', { path: 'notes/a b.txt' })
  check(!r.error && after.text === 'hello\nwagu $(id) `x`\n', 'vm_replace', after.text)
  r = await me.call('vm_replace', { path: 'notes/a b.txt', old: 'absent', new: 'x' })
  check(r.error && /not found/.test(r.text), 'vm_replace: passage not found is an error', r.text)
  r = await me.call('vm_read', { path: '/nope' })
  check(r.error && /no such file/.test(r.text), 'vm_read: missing file is an error', r.text)
  r = await me.call('vm_use', { packages: ['jq; rm -rf /'] })
  check(r.error && /not an Alpine package/.test(r.text), 'vm_use: package names checked', r.text)

  r = await other.call('vm_exec', { command: 'cat ~/work/README' })
  check(r.error && /not connected/.test(r.text), "another user cannot reach this user's machine", r.text)

  tc = Date.now()
  r = await me.call('vm_use')
  log(`vm_use again (${((Date.now() - tc) / 1000).toFixed(1)}s)`)
  r = await me.call('vm_exec', { command: 'ls -A ~/work | wc -l; command -v jq || echo no-jq' })
  check(!r.error && /^exit 0\n[1-9]\d*\n\/usr\/bin\/jq/.test(r.text), 'vm_use again: the same machine, files and packages kept', r.text)

  await page.click('#wgd-vm-btn')
  await new Promise((s) => setTimeout(s, 1500))
  await page.screenshot({ path: `${process.env.OUT}/mcp-vm.png` })

  r = await me.call('vm_stop')
  check(!r.error && /Stopped.*files stay/.test(r.text), 'vm_stop (files kept)', r.text)
  r = await me.call('vm_exec', { command: 'true' })
  check(r.error && /vm_use first/.test(r.text), 'after vm_stop: vm_exec asks for vm_use', r.text)

  await page.reload({ waitUntil: 'networkidle2' })
  await new Promise((s) => setTimeout(s, 1000))
  r = await me.call('vm_status')
  check(/page connected; machine: off/.test(r.text), 'page reloaded after vm_stop: reconnected, machine not started again', r.text)
  check(errors.length === 0, `no page errors${errors.length ? ': ' + JSON.stringify(errors.slice(0, 5)) : ''}`)
} finally {
  await browser.close()
}
log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

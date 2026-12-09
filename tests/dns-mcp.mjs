// mcp-dns end to end, against a fake Infomaniak DNS API (in this script):
// no real zone is touched. Starts the binary itself.
// env: MCP_DNS_BIN (default mcp/dns/target/release/mcp-dns)
import http from 'node:http'
import { spawn } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 900)}`) }

// The fake API: two zones the token sees (one not the team's), bearer checked.
const TOKEN = 'tok-' + randomBytes(8).toString('hex')
let nextId = 100
const zones = {
  'example.com': [
    { id: 1, source: '.', type: 'NS', ttl: 3600, target: 'ns1.infomaniak.com' },
    { id: 2, source: '.', type: 'A', ttl: 3600, target: '192.0.2.1' },
    { id: 3, source: 'www', type: 'CNAME', ttl: 3600, target: 'example.com' },
    { id: 4, source: '.', type: 'MX', ttl: 3600, target: '10 mx.example.net' },
    { id: 5, source: 'desk', type: 'A', ttl: 300, target: '198.51.100.7' },
    { id: 6, source: 'chat-x.desk', type: 'A', ttl: 300, target: '198.51.100.7' },
  ],
  'other.org': [{ id: 50, source: '.', type: 'A', ttl: 3600, target: '203.0.113.9' }],
}
const calls = []
const api = http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', () => {
    const send = (code, v) => { res.writeHead(code, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
    if (req.headers.authorization !== `Bearer ${TOKEN}`) return send(401, { result: 'error', error: { code: 'not_authorized', description: 'Not authorized' } })
    const u = new URL(req.url, 'http://x')
    const m = u.pathname.match(/^\/2\/zones\/([^/]+)\/records(?:\/(\d+))?$/)
    if (!m || !zones[m[1]]) return send(404, { result: 'error', error: { code: 'not_found', description: 'zone not found' } })
    const recs = zones[m[1]]
    calls.push(`${req.method} ${u.pathname}`)
    if (req.method === 'GET' && !m[2]) return send(200, { result: 'success', data: recs })
    if (req.method === 'POST' && !m[2]) {
      const b = JSON.parse(body)
      if (!b.type || !b.target || !b.ttl) return send(422, { result: 'error', error: { code: 'validation_failed', description: 'Validation failed', errors: [{ description: 'missing field' }] } })
      const r = { id: ++nextId, source: b.source || '.', type: b.type, ttl: b.ttl, target: b.target }
      recs.push(r)
      return send(200, { result: 'success', data: r })
    }
    const i = recs.findIndex((r) => r.id === Number(m[2]))
    if (i < 0) return send(404, { result: 'error', error: { code: 'not_found', description: 'record not found' } })
    if (req.method === 'PUT') { const b = JSON.parse(body); Object.assign(recs[i], { target: b.target, ttl: b.ttl }); return send(200, { result: 'success', data: recs[i] }) }
    if (req.method === 'DELETE') { recs.splice(i, 1); return send(200, { result: 'success', data: true }) }
    send(405, {})
  })
})
await new Promise((r) => api.listen(0, '127.0.0.1', r))
const apiUrl = `http://127.0.0.1:${api.address().port}`

// Users: an admin and a member.
const sha = (s) => createHash('sha256').update(s).digest('hex')
const bAdmin = randomBytes(16).toString('hex'), bMember = randomBytes(16).toString('hex')
const dir = mkdtempSync(join(tmpdir(), 'wgd-dns-'))
writeFileSync(join(dir, 'users.json'), JSON.stringify([
  { sha256: sha(bAdmin), login: 'ana', email: 'ana@example.com', role: 'admin' },
  { sha256: sha(bMember), login: 'max', email: 'max@example.com', role: 'member' },
]))
const port = 18000 + Math.floor(Math.random() * 1000)
const srv = spawn(process.env.MCP_DNS_BIN ?? 'mcp/dns/target/release/mcp-dns', [], {
  env: { ...process.env, LISTEN: `127.0.0.1:${port}`, MCP_USERS_FILE: join(dir, 'users.json'), DNS_API_URL: apiUrl, DNS_TOKEN: TOKEN, DNS_ZONES: 'example.com', DNS_PROTECTED: 'desk.example.com,*.desk.example.com', RUST_LOG: 'warn' },
  stdio: ['ignore', 'inherit', 'inherit'],
})
const URL_ = `http://127.0.0.1:${port}/mcp`
for (let i = 0; i < 50; i++) { try { if ((await fetch(`http://127.0.0.1:${port}/health`)).ok) break } catch {} await new Promise((r) => setTimeout(r, 100)) }

async function mcp(bearer) {
  let session = null, id = 0
  const post = async (body) => {
    const r = await fetch(URL_, { method: 'POST', headers: { Authorization: `Bearer ${bearer}`, 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream', ...(session ? { 'mcp-session-id': session } : {}) }, body: JSON.stringify(body) })
    session ??= r.headers.get('mcp-session-id')
    const text = await r.text()
    if (!r.ok) throw new Error(`HTTP ${r.status}: ${text}`)
    if (body.id == null) return null
    const json = text.split('\n').filter((l) => l.startsWith('data:') && l.slice(5).trim()).map((l) => JSON.parse(l.slice(5))).find((m) => m.id === body.id) ?? JSON.parse(text)
    if (json.error) throw new Error(JSON.stringify(json.error))
    return json.result
  }
  await post({ jsonrpc: '2.0', id: ++id, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '0' } } })
  await post({ jsonrpc: '2.0', method: 'notifications/initialized' })
  return {
    list: async () => (await post({ jsonrpc: '2.0', id: ++id, method: 'tools/list', params: {} })).tools.map((t) => t.name),
    call: async (name, args = {}) => { const r = await post({ jsonrpc: '2.0', id: ++id, method: 'tools/call', params: { name, arguments: args } }); return { error: !!r.isError, text: r.content?.map((c) => c.text).join('\n') ?? '' } },
  }
}
const writes = () => calls.filter((c) => !c.startsWith('GET')).length

try {
  const r401 = await fetch(URL_, { method: 'POST', headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' }, body: '{}' })
  check(r401.status === 401, `no bearer: 401 (${r401.status})`)
  const admin = await mcp(bAdmin), member = await mcp(bMember)
  const tools = await admin.list()
  check(['dns_zones', 'dns_records', 'dns_add', 'dns_update', 'dns_delete'].every((t) => tools.includes(t)), `tools listed (${tools.length})`, tools.join(' '))

  let r = await admin.call('dns_zones')
  check(/example\.com: 6 records/.test(r.text) && !/other\.org/.test(r.text) && /protected/.test(r.text), "zones: only the team's", r.text)
  r = await member.call('dns_records')
  check(!r.error && /#2 example\.com A 192\.0\.2\.1 \(ttl 3600\)/.test(r.text) && /#3 www\.example\.com CNAME example\.com/.test(r.text), 'member reads the records (one zone: default)', r.text)
  check(/#1 example\.com NS [^\n]*\[read-only\]/.test(r.text) && /#5 desk\.example\.com A [^\n]*\[read-only\]/.test(r.text) && /#6 chat-x\.desk\.example\.com A [^\n]*\[read-only\]/.test(r.text) && !/#2 [^\n]*read-only/.test(r.text), 'NS and protected names marked read-only', r.text)
  r = await admin.call('dns_records', { zone: 'other.org' })
  check(r.error && /not one of this team's zones/.test(r.text), "another zone of the token: refused", r.text)
  r = await admin.call('dns_records', { name: 'www' })
  check(/1 record/.test(r.text) && /www\.example\.com CNAME/.test(r.text), 'filter by name', r.text)
  r = await admin.call('dns_records', { name: '@', type: 'mx' })
  check(/1 record/.test(r.text) && /MX 10 mx\.example\.net/.test(r.text), 'filter @ + type', r.text)

  // Add: preview + code, then the yes.
  const add = { name: 'shop', type: 'A', target: '192.0.2.50', ttl: 600 }
  r = await member.call('dns_add', add)
  check(r.error && /only an admin/.test(r.text), 'member cannot write', r.text)
  r = await admin.call('dns_add', add)
  const code = r.text.match(/code: "([0-9a-f]{8})"/)?.[1]
  check(!r.error && /^Nothing changed yet/.test(r.text) && /Add to example\.com: shop\.example\.com A 192\.0\.2\.50 \(ttl 600\)/.test(r.text) && code && writes() === 0, 'add without code: preview and code, nothing written', r.text)
  r = await admin.call('dns_add', { ...add, code, confirmed: false })
  check(/confirmed is not true/.test(r.text) && writes() === 0, 'code without confirmed: nothing', r.text)
  r = await admin.call('dns_add', { ...add, target: '192.0.2.66', code, confirmed: true })
  check(/differs/.test(r.text) && writes() === 0, 'other value with the old code: nothing', r.text)
  r = await member.call('dns_add', { ...add, code, confirmed: true })
  check(r.error && writes() === 0, 'member with the code: refused', r.text)
  r = await admin.call('dns_add', { ...add, code, confirmed: true })
  check(!r.error && /^Added: #\d+ shop\.example\.com A 192\.0\.2\.50 \(ttl 600\)/.test(r.text) && writes() === 1, 'add with code + confirmed: written', r.text)
  const shopId = Number(r.text.match(/#(\d+)/)?.[1])

  // Refusals before any code.
  for (const [args, re, what] of [
    [{ name: 'desk', type: 'A', target: '1.2.3.4' }, /protected/, 'protected name'],
    [{ name: 'chat-x.desk', type: 'TXT', target: 'x' }, /protected/, 'name under a protected one'],
    [{ name: '@', type: 'NS', target: 'ns.evil.example' }, /NS records are not changed/, 'NS'],
    [{ name: 'www', type: 'A', target: '1.2.3.4' }, /is a CNAME/, 'record beside a CNAME'],
    [{ name: '@', type: 'CNAME', target: 'x.example.net' }, /CNAME must be alone/, 'CNAME on a used name'],
    [{ name: 'bad name!', type: 'A', target: '1.2.3.4' }, /letters, digits/, 'bad name'],
    [{ name: 'x', type: 'A', target: '1.2.3.4', ttl: 5 }, /ttl/, 'ttl too small'],
    [{ zone: 'other.org', name: 'x', type: 'A', target: '1.2.3.4' }, /not one of this team's zones/, 'other zone'],
  ]) {
    r = await admin.call('dns_add', args)
    check(r.error && re.test(r.text), `add refused: ${what}`, r.text)
  }
  r = await admin.call('dns_add', { name: 'shop.example.com', type: 'TXT', target: 'hello' })
  check(/shop\.example\.com TXT hello/.test(r.text), 'full name accepted', r.text)

  // Update: the code binds the record's current value too.
  r = await admin.call('dns_update', { id: shopId, target: '192.0.2.51' })
  const ucode = r.text.match(/code: "([0-9a-f]{8})"/)?.[1]
  check(/before: 192\.0\.2\.50 \(ttl 600\)\n  after:  192\.0\.2\.51 \(ttl 600\)/.test(r.text) && ucode, 'update preview: before / after', r.text)
  zones['example.com'].find((x) => x.id === shopId).target = '192.0.2.99' // changed meanwhile, elsewhere
  r = await admin.call('dns_update', { id: shopId, target: '192.0.2.51', code: ucode, confirmed: true })
  check(/differs/.test(r.text) && writes() === 1, 'record changed meanwhile: the old code no longer applies', r.text)
  const ucode2 = r.text.match(/code: "([0-9a-f]{8})"/)?.[1]
  r = await admin.call('dns_update', { id: shopId, target: '192.0.2.51', code: ucode2, confirmed: true })
  check(/^Changed: #\d+ shop\.example\.com A 192\.0\.2\.51/.test(r.text) && writes() === 2, 'update applied', r.text)
  r = await admin.call('dns_update', { id: 5, target: '1.2.3.4' })
  check(r.error && /protected/.test(r.text), 'update of a protected record refused', r.text)
  r = await admin.call('dns_update', { id: 1, target: 'ns.evil.example' })
  check(r.error && /NS records/.test(r.text), 'update of NS refused', r.text)
  r = await admin.call('dns_update', { id: 999 })
  check(r.error && /no record #999/.test(r.text), 'unknown id', r.text)

  // Delete.
  r = await admin.call('dns_delete', { id: shopId })
  const dcode = r.text.match(/code: "([0-9a-f]{8})"/)?.[1]
  check(/Delete from example\.com: #\d+ shop\.example\.com A 192\.0\.2\.51/.test(r.text) && writes() === 2, 'delete preview', r.text)
  r = await admin.call('dns_delete', { id: shopId, code: dcode, confirmed: true })
  check(/^Deleted:/.test(r.text) && writes() === 3 && !zones['example.com'].some((x) => x.id === shopId), 'deleted', r.text)
  r = await admin.call('dns_delete', { id: 6 })
  check(r.error && /protected/.test(r.text), 'delete of a protected record refused', r.text)

  // API errors come back readable.
  r = await admin.call('dns_add', { name: 'y', type: 'TXT', target: 'x' })
  const c3 = r.text.match(/code: "([0-9a-f]{8})"/)?.[1]
  const saved = zones['example.com']; delete zones['example.com']
  r = await admin.call('dns_add', { name: 'y', type: 'TXT', target: 'x', code: c3, confirmed: true })
  check(r.error && /Infomaniak 404: zone not found/.test(r.text), 'API error passed on', r.text)
  zones['example.com'] = saved
} finally {
  srv.kill()
  api.close()
}
console.log(`\n${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

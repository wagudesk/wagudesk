// wgd-shot (stack/shot, issue #3) end to end with a real headless Chromium
// and a fake team site over HTTPS (self-signed, SHOT_INSECURE_TLS=1):
//   CHROMIUM=<chromium> [SHOT_BIN=target/debug/wgd-shot] [SHOTS=<dir>] node tests/shot.mjs
// Needs openssl on PATH. Checks: keys (none, wrong), the team's hosts only
// (another team's, any other, http, other port, sizes), the picture (size,
// scripts ran), what the page loads (the team's other site yes; other
// hosts, IP addresses and plain HTTP refused and listed, never reached), no
// cookies or storage from one page to the next, one page at a time, the
// timeout (Chromium killed, its temporary profile removed).
import { spawn, execFileSync } from 'node:child_process'
import fs from 'node:fs'
import http from 'node:http'
import https from 'node:https'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import zlib from 'node:zlib'

const bin = process.env.SHOT_BIN || 'target/debug/wgd-shot'
const chromium = process.env.CHROMIUM
if (!chromium) throw new Error('CHROMIUM=<path to chromium> required')
const t = fs.mkdtempSync(path.join(os.tmpdir(), 'wgd-shot-test-'))
const tmp = path.join(t, 'tmp')
fs.mkdirSync(tmp)

let pass = 0
let fail = 0
const check = (name, ok, detail = '') => {
  if (ok) { pass++; console.log(`ok   ${name}`) } else { fail++; console.log(`FAIL ${name} ${detail}`) }
}

// A certificate for the fake sites.
execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', `${t}/key.pem`, '-out', `${t}/cert.pem`, '-days', '1',
  '-subj', '/CN=site.test', '-addext', 'subjectAltName=DNS:site.test,DNS:boutique-site.test,DNS:b.test,DNS:evil.test'], { stdio: 'ignore' })

// The canary: a plain HTTP server nothing may reach.
let canary = 0
const plain = http.createServer((req, res) => { canary++; res.end('x') })
await new Promise((r) => plain.listen(0, '127.0.0.1', r))
const cport = plain.address().port

// The team's sites (all names on one HTTPS server: SHOT_CONNECT).
const seen = []
const site = https.createServer({ key: fs.readFileSync(`${t}/key.pem`), cert: fs.readFileSync(`${t}/cert.pem`) }, (req, res) => {
  seen.push({ host: req.headers.host, url: req.url, cookie: req.headers.cookie || '' })
  const html = (body) => { res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Set-Cookie': 'k=1; Path=/; Max-Age=3600' }); res.end(body) }
  if (req.url === '/') {
    return html(`<!doctype html><html><body style="margin:0;background:#f00"><h1>Atelier</h1>
<img src="https://boutique-site.test/logo.svg" width=40 height=40>
<img src="https://other.test/y.png">
<script>
document.body.style.background = '#00ff00'
fetch('https://evil.test/steal').catch(() => {})
fetch('http://127.0.0.1:${cport}/hit').catch(() => {})
fetch('https://127.0.0.1:${cport}/hit').catch(() => {})
</script></body></html>`)
  }
  if (req.url === '/logo.svg') {
    res.writeHead(200, { 'Content-Type': 'image/svg+xml' })
    return res.end('<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="#00f"/></svg>')
  }
  if (req.url === '/storage') {
    // Green when nothing was kept from a page before, red otherwise.
    return html(`<!doctype html><html><body style="margin:0;background:#888"><script>
const kept = localStorage.getItem('k') || document.cookie.includes('j=') || sessionStorage.getItem('k')
document.body.style.background = kept ? '#ff0000' : '#00ff00'
localStorage.setItem('k', '1'); sessionStorage.setItem('k', '1'); document.cookie = 'j=2; max-age=3600'
</script></body></html>`)
  }
  if (req.url === '/hang') return // never answers
  res.writeHead(404); res.end()
})
await new Promise((r) => site.listen(0, '127.0.0.1', r))
const sport = site.address().port

// wgd-shot: two teams.
const sha = (k) => execFileSync('sh', ['-c', `printf %s '${k}' | sha256sum | cut -d' ' -f1`]).toString().trim()
fs.writeFileSync(`${t}/config.json`, JSON.stringify({ teams: {
  atelier: { key_sha256: sha('key-atelier-0123456789'), hosts: ['site.test', 'boutique-site.test'] },
  other: { key_sha256: sha('key-other-0123456789'), hosts: ['b.test'] },
} }))
const free = await new Promise((r) => { const s = net.createServer(); s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => r(p)) }) })
const proc = spawn(bin, [], {
  env: { ...process.env, LISTEN: `127.0.0.1:${free}`, SHOT_CONFIG: `${t}/config.json`, CHROMIUM: chromium, SHOT_CONNECT: `127.0.0.1:${sport}`,
    SHOT_INSECURE_TLS: '1', SHOT_TIMEOUT: process.env.SHOT_TIMEOUT || '20', SHOT_BUDGET_MS: '2000', TMPDIR: tmp, RUST_LOG: process.env.RUST_LOG || 'info' },
  stdio: ['ignore', 'inherit', 'inherit'],
})
const base = `http://127.0.0.1:${free}`
for (let i = 0; i < 100; i++) {
  try { if ((await fetch(`${base}/health`)).ok) break } catch {}
  await new Promise((r) => setTimeout(r, 100))
}

const shot = async (body, key = 'key-atelier-0123456789') => {
  const r = await fetch(`${base}/shot`, { method: 'POST', headers: { 'Content-Type': 'application/json', ...(key ? { Authorization: `Bearer ${key}` } : {}) }, body: JSON.stringify(body) })
  const buf = Buffer.from(await r.arrayBuffer())
  return { status: r.status, notes: r.headers.get('x-shot-notes') || '', buf, text: r.headers.get('content-type')?.startsWith('image/') ? '' : buf.toString() }
}

// The pixel at (x, y) of an 8-bit RGB(A) PNG (non-interlaced).
const pixel = (png, x, y) => {
  const w = png.readUInt32BE(16)
  const ct = png[25]
  const bpp = ct === 6 ? 4 : 3
  let off = 8
  const idat = []
  while (off < png.length) {
    const len = png.readUInt32BE(off)
    const type = png.toString('ascii', off + 4, off + 8)
    if (type === 'IDAT') idat.push(png.subarray(off + 8, off + 8 + len))
    off += 12 + len
  }
  const raw = zlib.inflateSync(Buffer.concat(idat))
  const stride = w * bpp
  let prev = Buffer.alloc(stride)
  let row
  for (let r = 0; r <= y; r++) {
    const f = raw[r * (stride + 1)]
    const src = raw.subarray(r * (stride + 1) + 1, (r + 1) * (stride + 1))
    row = Buffer.alloc(stride)
    for (let i = 0; i < stride; i++) {
      const a = i >= bpp ? row[i - bpp] : 0
      const b = prev[i]
      const c = i >= bpp ? prev[i - bpp] : 0
      const p = a + b - c
      const pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c)
      const paeth = pa <= pb && pa <= pc ? a : pb <= pc ? b : c
      row[i] = (src[i] + [0, a, b, (a + b) >> 1, paeth][f]) & 255
    }
    prev = row
  }
  return [...row.subarray(x * bpp, x * bpp + 3)]
}
const size = (png) => [png.readUInt32BE(16), png.readUInt32BE(20)]
const green = (p) => p[0] < 40 && p[1] > 200 && p[2] < 40
const save = (name, buf) => { if (process.env.SHOTS && buf.length) { fs.mkdirSync(process.env.SHOTS, { recursive: true }); fs.writeFileSync(path.join(process.env.SHOTS, name), buf) } }

try {
  let r = await shot({ url: 'https://site.test/' }, null)
  check('no key: 401', r.status === 401, r.status)
  r = await shot({ url: 'https://site.test/' }, 'wrong-key-0123456789')
  check('wrong key: 401', r.status === 401, r.status)
  r = await shot({ url: 'https://b.test/' })
  check("another team's site: 403", r.status === 403 && /not one of the team's sites/.test(r.text), `${r.status} ${r.text}`)
  r = await shot({ url: 'https://evil.test/' })
  check('any other host: 403', r.status === 403, r.status)
  r = await shot({ url: 'http://site.test/' })
  check('plain http: 400', r.status === 400, r.status)
  r = await shot({ url: 'https://site.test:8443/' })
  check('another port: 400', r.status === 400, r.status)
  r = await shot({ url: `https://127.0.0.1:${cport}/` })
  check('an IP address: refused', r.status === 403 || r.status === 400, r.status)
  r = await shot({ url: 'https://site.test/', width: 5000, height: 800 })
  check('size out of bounds: 400', r.status === 400, r.status)

  seen.length = 0
  r = await shot({ url: 'https://site.test/', width: 800, height: 600 })
  save('shot-home-800x600.png', r.buf)
  check('the page: a PNG', r.status === 200 && r.buf.subarray(1, 4).toString() === 'PNG', `${r.status} ${r.text}`)
  if (r.status === 200) {
    check('the size asked (800 x 600)', size(r.buf).join('x') === '800x600', size(r.buf))
    check("the site's scripts ran (background turned green)", green(pixel(r.buf, 700, 500)), pixel(r.buf, 700, 500))
    check("an image of the team's other site loaded", seen.some((s) => s.host === 'boutique-site.test' && s.url === '/logo.svg'), JSON.stringify(seen))
    check('other hosts refused and listed', /refused/.test(r.notes) && /evil\.test/.test(r.notes) && /other\.test/.test(r.notes), r.notes)
    check("Chromium's own calls not listed", !/google\.com/.test(r.notes), r.notes)
    check('an IP address refused and listed', /127\.0\.0\.1/.test(r.notes), r.notes)
    check('plain http refused and listed', /http:\/\/127\.0\.0\.1/.test(r.notes), r.notes)
    check('nothing reached the canary (IP addresses, plain http)', canary === 0, canary)
    check('only the team\'s hosts reached the site', seen.every((s) => ['site.test', 'boutique-site.test'].includes(s.host)), JSON.stringify(seen))
  }
  r = await shot({ url: 'https://site.test/', width: 390, height: 844 })
  save('shot-home-390x844.png', r.buf)
  check('a phone size (390 x 844)', r.status === 200 && size(r.buf).join('x') === '390x844', r.status)

  seen.length = 0
  const a = await shot({ url: 'https://site.test/storage', width: 400, height: 300 })
  const b = await shot({ url: 'https://site.test/storage', width: 400, height: 300 })
  check('storage: first page clean', a.status === 200 && green(pixel(a.buf, 200, 150)), a.status)
  check('no cookies or storage kept to the next page', b.status === 200 && green(pixel(b.buf, 200, 150)), b.status === 200 ? pixel(b.buf, 200, 150) : b.status)
  const pages = seen.filter((s) => s.url === '/storage')
  check('no cookie sent back to the site by the next page', pages.length === 2 && pages.every((s) => !s.cookie), JSON.stringify(seen))

  // Two at once: one after the other, both done.
  const t0 = Date.now()
  const both = await Promise.all([shot({ url: 'https://site.test/', width: 640, height: 480 }), shot({ url: 'https://boutique-site.test/', width: 640, height: 480 })])
  check('two pages asked at once: both rendered (one at a time)', both.every((x) => x.status === 200), both.map((x) => x.status))

  const t1 = Date.now()
  r = await shot({ url: 'https://site.test/hang' })
  const took = (Date.now() - t1) / 1000
  check('a page that never ends: 504 after SHOT_TIMEOUT', r.status === 504 && took < 30, `${r.status} ${took}s ${r.text}`)
  await new Promise((res) => setTimeout(res, 500))
  const left = execFileSync('sh', ['-c', `pgrep -f 'user-data-di[r]=${tmp}' || true`]).toString().trim()
  check('Chromium killed (no process left)', left === '', left)
  check('temporary profiles removed', fs.readdirSync(tmp).filter((f) => f.startsWith('wgd-shot-')).length === 0, fs.readdirSync(tmp))
  console.log(`(two pages at once: ${((t1 - t0) / 1000).toFixed(1)} s)`)
} finally {
  proc.kill()
  site.close(); plain.close()
  fs.rmSync(t, { recursive: true, force: true })
}
console.log(`\n${pass}/${pass + fail} passed`)
process.exit(fail ? 1 : 0)

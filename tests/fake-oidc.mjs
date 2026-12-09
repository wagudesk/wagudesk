// A fake OpenID Connect provider for tests/auth-sso.mjs (node, no deps):
// discovery, /authorize (a form: which email, verified or not), /token
// (client secret, redirect URI and PKCE S256 checked; each code once),
// /userinfo. env: ISSUER (its own base URL), CLIENT_ID, CLIENT_SECRET, PORT.
import http from 'node:http'
import crypto from 'node:crypto'

const { ISSUER, CLIENT_ID, CLIENT_SECRET } = process.env
const PORT = Number(process.env.PORT || 8080)
const codes = new Map() // code -> {email, verified, challenge, redirect_uri}
const tokens = new Map() // access token -> {email, verified}
const b64url = (b) => Buffer.from(b).toString('base64url')
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`)
const json = (res, code, v) => { res.writeHead(code, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
const body = (req) => new Promise((r) => { let s = ''; req.on('data', (d) => (s += d)); req.on('end', () => r(new URLSearchParams(s))) })

http.createServer(async (req, res) => {
  const u = new URL(req.url, ISSUER)
  if (u.pathname === '/.well-known/openid-configuration') {
    return json(res, 200, { issuer: ISSUER, authorization_endpoint: `${ISSUER}/authorize`, token_endpoint: `${ISSUER}/token`, userinfo_endpoint: `${ISSUER}/userinfo`, jwks_uri: `${ISSUER}/jwks` })
  }
  if (u.pathname === '/authorize' && req.method === 'GET') {
    const q = u.searchParams
    const bad = q.get('client_id') !== CLIENT_ID ? 'client_id' : q.get('response_type') !== 'code' ? 'response_type'
      : q.get('code_challenge_method') !== 'S256' || !q.get('code_challenge') ? 'pkce' : !/openid/.test(q.get('scope') || '') ? 'scope' : !q.get('state') ? 'state' : null
    if (bad) { res.writeHead(400); return res.end(`bad request: ${bad}`) }
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
    const hidden = ['redirect_uri', 'state', 'code_challenge'].map((k) => `<input type="hidden" name="${k}" value="${esc(q.get(k))}">`).join('')
    return res.end(`<!DOCTYPE html><title>Fake IdP</title><form method="post" action="/approve">${hidden}
      <input id="email" name="email"><label><input id="verified" type="checkbox" name="verified" checked>verified</label>
      <button id="ok">OK</button></form>`)
  }
  if (u.pathname === '/approve' && req.method === 'POST') {
    const f = await body(req)
    const code = b64url(crypto.randomBytes(16))
    codes.set(code, { email: f.get('email'), verified: f.get('verified') === 'on', challenge: f.get('code_challenge'), redirect_uri: f.get('redirect_uri') })
    const to = new URL(f.get('redirect_uri'))
    to.searchParams.set('code', code)
    to.searchParams.set('state', f.get('state'))
    res.writeHead(302, { Location: to.href })
    return res.end()
  }
  if (u.pathname === '/token' && req.method === 'POST') {
    const f = await body(req)
    const c = codes.get(f.get('code'))
    codes.delete(f.get('code'))
    if (f.get('client_id') !== CLIENT_ID || f.get('client_secret') !== CLIENT_SECRET) return json(res, 401, { error: 'invalid_client' })
    if (!c || f.get('grant_type') !== 'authorization_code' || f.get('redirect_uri') !== c.redirect_uri) return json(res, 400, { error: 'invalid_grant' })
    if (b64url(crypto.createHash('sha256').update(f.get('code_verifier') || '').digest()) !== c.challenge) return json(res, 400, { error: 'invalid_grant', error_description: 'pkce' })
    const at = b64url(crypto.randomBytes(24))
    tokens.set(at, c)
    return json(res, 200, { access_token: at, token_type: 'Bearer', expires_in: 3600 })
  }
  if (u.pathname === '/userinfo') {
    const c = tokens.get((req.headers.authorization || '').replace(/^Bearer /, ''))
    if (!c) return json(res, 401, { error: 'invalid_token' })
    return json(res, 200, { sub: crypto.createHash('sha256').update(c.email).digest('hex').slice(0, 16), email: c.email, email_verified: c.verified, name: c.email.split('@')[0] })
  }
  res.writeHead(404)
  res.end()
}).listen(PORT, () => console.log(`fake OIDC on ${PORT}`))

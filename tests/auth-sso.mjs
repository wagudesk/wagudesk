// Sign-in by wgd-auth (cp/src/auth.rs, stack/auth/) end to end, with a fake
// OpenID provider (tests/fake-oidc.mjs): a local stack started with
// WGD_AUTH=sso, a local wgd-auth (`wgd auth up`) whose only provider is the
// fake one. Run by tests/auth-sso.sh.
// env: CHROMIUM, PUPPETEER, CHAT (the chat's origin), AUTH (wgd-auth's),
//      MEMBER (a team user's email), LOGIN (their login), USERS_FILE
//      (wgd-auth's users.json, changed then restored), CUSTOMER (its id),
//      PASSWORD (the login's team password), SHOTS (optional: screenshots dir)
import fs from 'node:fs'
const { default: puppeteer } = await import(process.env.PUPPETEER)
const { CHAT, AUTH, MEMBER, LOGIN, USERS_FILE, CUSTOMER } = process.env
const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 400)}`) }
const get = (url, headers = {}) => fetch(url, { redirect: 'manual', headers })

const browser = await puppeteer.launch({ executablePath: process.env.CHROMIUM, args: ['--no-sandbox'] })
const errors = []
async function signIn(page, email, { verified = true } = {}) {
  await page.waitForSelector('#email', { timeout: 15_000 })
  await page.type('#email', email)
  if (!verified) await page.click('#verified')
  await Promise.all([page.waitForNavigation({ waitUntil: 'networkidle2' }), page.click('#ok')])
}
const users0 = fs.readFileSync(USERS_FILE, 'utf8')

try {
  // --- not signed in
  let r = await get(`${CHAT}/`, { Accept: 'text/html' })
  const loc = r.headers.get('location') || ''
  check(r.status === 302 && loc.startsWith(`${AUTH}/login?rd=`) && decodeURIComponent(loc).includes(`${CHAT}/`), 'page load without a session: to the sign-in, with the way back', `${r.status} ${loc}`)
  r = await get(`${CHAT}/__wgd/whoami`)
  check(r.status === 401, 'a script request without a session: 401', r.status)
  r = await get(`${CHAT}/__wgd/whoami`, { 'X-Wgd-User': LOGIN, Cookie: 'wgd_session=forged.sig' })
  check(r.status === 401, 'forged cookie and X-Wgd-User header: 401', r.status)

  // --- sign in (the member)
  const ctx = await browser.createBrowserContext()
  const page = await ctx.newPage()
  page.on('pageerror', (e) => errors.push(String(e)))
  const tickets = []
  page.on('request', (q) => { if (q.url().includes('/__wgd/auth/callback?ticket=')) tickets.push(q.url()) })
  await page.goto(`${CHAT}/`, { waitUntil: 'networkidle2' })
  check(page.url().startsWith(`${AUTH}/login`), 'browser: the sign-in page', page.url())
  const buttons = (await page.$$eval('a.btn', (a) => a.map((x) => x.textContent))).filter((t) => /^Continuer avec/.test(t))
  check(buttons.length === 1 && /Continuer avec Test/.test(buttons[0]), `provider buttons: ${buttons.join(', ')}`)
  await Promise.all([page.waitForNavigation(), page.click('a.btn')])
  await signIn(page, MEMBER.toUpperCase())
  check(page.url().startsWith(`${CHAT}/`), 'signed in (email in capitals): back in the chat', page.url())
  check(tickets.length === 1, 'the hand-off went through one ticket', tickets.length)
  await page.waitForSelector('#wgd-vm-btn', { timeout: 30_000 }).catch(() => {})
  const who = await page.evaluate(() => fetch('/__wgd/whoami').then((r) => r.text()))
  check(who === LOGIN, `the gateway knows the user: ${who}`)
  const so = await page.waitForSelector('header #wgd-signout', { timeout: 15_000 }).then((e) => e.evaluate((a) => a.getAttribute('href'))).catch(() => null)
  check(so === '/__wgd/auth/logout', 'sign-out icon in the top bar', so)
  const token = await page.evaluate(() => sessionStorage.getItem('ironclaw_token'))
  check(/^wgk_/.test(token || ''), 'boot.js gave the WebUI its gateway key')
  const api = await page.evaluate(() => fetch('/api/webchat/v2/threads', { headers: { Authorization: `Bearer ${sessionStorage.getItem('ironclaw_token')}` } }).then((r) => r.status))
  check(api === 200, `IronClaw API with the gateway key: ${api}`)
  // WebSockets (code workspace: the VM's network) pass the sign-in too.
  const ws = await page.evaluate(() => new Promise((res) => {
    const s = new WebSocket(`${location.origin.replace(/^http/, 'ws')}/__wgd/vm/wisp/`)
    s.onopen = () => { s.close(); res('open') }
    s.onerror = () => res('error')
    setTimeout(() => res('timeout'), 5000)
  }))
  check(ws === 'open', `WebSocket through the sign-in: ${ws}`)
  const cookies = await ctx.cookies(CHAT)
  const sess = cookies.find((c) => c.name === 'wgd_session')
  check(sess && sess.httpOnly && sess.sameSite === 'Lax' && !sess.domain.startsWith('.'), 'chat cookie: host-only, HttpOnly, SameSite=Lax', JSON.stringify(sess))
  const ssoCookie = (await ctx.cookies(AUTH)).find((c) => c.name === 'wgd_sso')
  check(!!ssoCookie && ssoCookie.httpOnly, "the sign-in's own cookie, on its host only")

  // --- the ticket is single use
  r = await get(tickets[0])
  check(r.status === 302 && !r.headers.get('set-cookie') && (r.headers.get('location') || '').startsWith(`${AUTH}/login`), 'ticket replayed: refused, no cookie', `${r.status} ${r.headers.get('location')}`)
  // A ticket for another customer is refused (signature bound to its customer).
  r = await get(`${CHAT}/__wgd/auth/callback?ticket=${encodeURIComponent('eyJjIjoib3RoZXIifQ.AAAA')}&rd=/`)
  check(r.status === 302 && !r.headers.get('set-cookie'), 'forged ticket: refused', r.status)

  // --- the cookie works from outside the browser too (and only for this customer)
  const cookie = `wgd_session=${sess.value}`
  r = await get(`${CHAT}/__wgd/whoami`, { Cookie: cookie })
  check(r.status === 200 && (await r.text()) === LOGIN, 'session cookie: signed in', r.status)
  r = await get(`${AUTH}/verify`, { Cookie: cookie, 'X-Wgd-Customer': 'another' })
  check(r.status === 403 || r.status === 401, "this customer's cookie for another customer: refused", r.status)

  // --- the redirect target is checked
  r = await get(`${AUTH}/go?rd=${encodeURIComponent('https://evil.example/x')}`, { Cookie: `wgd_sso=${ssoCookie.value}` })
  check(r.status === 302 && r.headers.get('location') === '/', 'sign-in to a foreign URL: not followed', r.headers.get('location'))
  r = await get(`${AUTH}/go?rd=${encodeURIComponent(`${CHAT}//evil.example/`)}`, { Cookie: `wgd_sso=${ssoCookie.value}` })
  const l2 = decodeURIComponent(r.headers.get('location') || '')
  check(r.status === 302 && l2.startsWith(`${CHAT}/__wgd/auth/callback`) && /rd=\/$/.test(l2), "'//host' path: back to / instead", l2)

  // --- the sign-in's home lists the team
  await page.goto(`${AUTH}/`, { waitUntil: 'networkidle2' })
  const teams = await page.$$eval('a.tl', (a) => a.map((x) => x.getAttribute('href')))
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/home.png` })
  check(teams.includes(`${CHAT}/`), `the sign-in's home lists the team: ${teams.join(' ')}`)

  // --- removed from the team: signed out at once
  const u = JSON.parse(users0)
  for (const c of Object.values(u.customers)) c.users = c.users.filter((m) => m.email !== MEMBER.toLowerCase())
  fs.writeFileSync(USERS_FILE + '.tmp', JSON.stringify(u)); fs.renameSync(USERS_FILE + '.tmp', USERS_FILE)
  await new Promise((s) => setTimeout(s, 1100))
  r = await get(`${CHAT}/__wgd/whoami`, { Cookie: cookie })
  check(r.status === 401, 'user removed from the team: the session no longer works', r.status)
  fs.writeFileSync(USERS_FILE + '.tmp', users0); fs.renameSync(USERS_FILE + '.tmp', USERS_FILE)
  await new Promise((s) => setTimeout(s, 1100))
  r = await get(`${CHAT}/__wgd/whoami`, { Cookie: cookie })
  check(r.status === 200, 'back in the team: works again', r.status)

  // --- sign out
  await page.goto(`${CHAT}/__wgd/auth/logout`, { waitUntil: 'networkidle2' })
  check(page.url().startsWith(`${AUTH}/logout`) && /déconnecté/.test(await page.content()), 'sign-out: the sign-in says so', page.url())
  check(!(await ctx.cookies(CHAT)).some((c) => c.name === 'wgd_session') && !(await ctx.cookies(AUTH)).some((c) => c.name === 'wgd_sso'), 'both cookies gone')
  await page.goto(`${CHAT}/`, { waitUntil: 'networkidle2' })
  check(page.url().startsWith(`${AUTH}/login`), 'after sign-out: the chat asks to sign in again', page.url())
  await ctx.close()

  // --- someone not on the team
  const c2 = await browser.createBrowserContext()
  const p2 = await c2.newPage()
  await p2.goto(`${CHAT}/`, { waitUntil: 'networkidle2' })
  await Promise.all([p2.waitForNavigation(), p2.click('a.btn')])
  await signIn(p2, 'stranger@example.com')
  const txt = await p2.$eval('main', (m) => m.textContent)
  if (process.env.SHOTS) await p2.screenshot({ path: `${process.env.SHOTS}/no-access.png` })
  check(p2.url().startsWith(`${AUTH}/go`) && /Pas d'accès/.test(txt) && /stranger@example.com/.test(txt), 'not on the team: "Pas d\'accès", with the account', p2.url())
  check(!(await c2.cookies(CHAT)).some((c) => c.name === 'wgd_session'), 'not on the team: no chat cookie')
  await c2.close()

  // --- email not verified by the provider
  const c3 = await browser.createBrowserContext()
  const p3 = await c3.newPage()
  await p3.goto(`${CHAT}/`, { waitUntil: 'networkidle2' })
  await Promise.all([p3.waitForNavigation(), p3.click('a.btn')])
  await signIn(p3, MEMBER, { verified: false })
  check(p3.url().startsWith(`${AUTH}/login?`) && /error=1/.test(p3.url()) && !(await c3.cookies(AUTH)).some((c) => c.name === 'wgd_sso'), 'unverified email: refused, not signed in', p3.url())
  await c3.close()

  // --- the team's login and password, next to the providers (a form here)
  const c4 = await browser.createBrowserContext()
  const p4 = await c4.newPage()
  const pwForm = async (login, password) => {
    if (!(await p4.$eval('details', (d) => d.open))) await p4.click('details summary')
    await p4.$eval('input[name=login]', (e) => { e.value = '' })
    await p4.type('input[name=login]', login)
    await p4.type('input[name=password]', password)
    await Promise.all([p4.waitForNavigation({ waitUntil: 'load' }), p4.click('form button[type=submit]')])
  }
  await p4.goto(`${CHAT}/`, { waitUntil: 'networkidle2' })
  check(!!(await p4.$('details summary')) && /mot de passe/.test(await p4.$eval('details summary', (s) => s.textContent)), 'sign-in page: a password option (folded)')
  await pwForm(LOGIN, 'wrong-password-xxxxxxxx')
  const err4 = await p4.$eval('main', (m) => m.textContent)
  check(/incorrect/.test(err4) && (await p4.$eval('details', (d) => d.open)) && (await p4.$eval('input[name=login]', (e) => e.value)) === LOGIN, 'wrong password: said, form open, login kept', err4.slice(0, 200))
  await pwForm(LOGIN, process.env.PASSWORD)
  const who4 = await p4.evaluate(() => fetch('/__wgd/whoami').then((r) => r.text()))
  check(new URL(p4.url()).origin === CHAT && who4 === LOGIN, `password sign-in: in the chat as ${who4}`, p4.url())
  check((await c4.cookies(CHAT)).some((c) => c.name === 'wgd_session'), 'password sign-in: the same session cookie')
  await c4.close()
  // By email too; then too many tries for one login.
  const c5 = await browser.createBrowserContext()
  const p5 = await c5.newPage()
  await p5.goto(`${CHAT}/`, { waitUntil: 'networkidle2' })
  const form5 = async (login, password) => {
    if (!(await p5.$eval('details', (d) => d.open))) await p5.click('details summary')
    await p5.$eval('input[name=login]', (e) => { e.value = '' })
    await p5.type('input[name=login]', login)
    await p5.type('input[name=password]', password)
    await Promise.all([p5.waitForNavigation({ waitUntil: 'load' }), p5.click('form button[type=submit]')])
  }
  for (let i = 0; i < 5; i++) await form5('nobody', 'x')
  await form5('nobody', 'x')
  check(/Trop d'essais/.test(await p5.$eval('main', (m) => m.textContent)), 'too many tries for a login: refused for a while')
  await form5(MEMBER, process.env.PASSWORD)
  check(new URL(p5.url()).origin === CHAT, 'password sign-in with the email as login', p5.url())
  await c5.close()
  // A form token from elsewhere, or none: refused.
  r = await fetch(`${AUTH}/password`, { method: 'POST', redirect: 'manual', headers: { 'Content-Type': 'application/x-www-form-urlencoded' }, body: new URLSearchParams({ rd: `${CHAT}/`, t: 'forged.x', login: LOGIN, password: process.env.PASSWORD }) })
  check(r.status === 302 && /error=1/.test(r.headers.get('location') || '') && !r.headers.get('set-cookie'), 'password form without its token: refused', `${r.status} ${r.headers.get('location')}`)

  // --- screenshots of the pages (SHOTS: a directory)
  if (process.env.SHOTS) {
    const shot = async (name, url, { dark = false, mobile = false, open = false } = {}) => {
      const c = await browser.createBrowserContext()
      const p = await c.newPage()
      await p.setViewport(mobile ? { width: 390, height: 844, deviceScaleFactor: 2 } : { width: 1280, height: 860 })
      await p.emulateMediaFeatures([{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }])
      await p.goto(url, { waitUntil: 'networkidle2' })
      if (open) await p.click('details summary')
      await p.screenshot({ path: `${process.env.SHOTS}/${name}.png` })
      await c.close()
    }
    const login = `${AUTH}/login?rd=${encodeURIComponent(`${CHAT}/`)}`
    await shot('login', login)
    await shot('login-open', login, { open: true })
    await shot('login-dark', login, { dark: true, open: true })
    await shot('login-mobile-open', login, { mobile: true, open: true })
    await shot('login-mobile', login, { mobile: true })
    await shot('login-error', `${login}&error=1`)
    await shot('logout', `${AUTH}/logout?rd=${encodeURIComponent(`${CHAT}/`)}`)
  }

  // --- public paths of the sign-in only
  r = await get(`${AUTH}/start/nope`)
  check(r.status === 404, 'unknown provider: 404', r.status)
  r = await get(`${AUTH}/callback/test?code=x&state=y`)
  check(r.status === 302 && (r.headers.get('location') || '').startsWith('/login?error'), 'callback without its state cookie: refused', r.headers.get('location'))
  check(errors.length === 0, `no page errors ${JSON.stringify(errors.slice(0, 3))}`)
} finally {
  fs.writeFileSync(USERS_FILE + '.tmp', users0); fs.renameSync(USERS_FILE + '.tmp', USERS_FILE)
  await browser.close()
}
console.log(`\n${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

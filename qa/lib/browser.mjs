// QA browser helper: sign in to the qa team with a password, talk to the
// chat through its own API (the page's cookie), take screenshots.
// Usage from a script (run with `env -u LD_LIBRARY_PATH node`):
//
//   import { open, signIn, chat, shot, close } from '../lib/browser.mjs'
//   const s = await open({ width: 1280 })              // or 390 for a phone
//   await signIn(s.page, 'qa-admin')                   // password from gopass
//   const r = await chat(s.page, 'Bonjour, qui es-tu ?') // waits for the end
//   console.log(r.answer, r.gates)
//   await shot(s.page, 'hello')                        // qa/runs/<run>/shots/hello.png
//   await close(s)
//
// Env: QA_RUN (run folder name, default today's date), CHROMIUM, PUPPETEER
// (paths; defaults below), QA_CHAT / QA_AUTH (URLs; defaults: the qa team).
import { execFileSync } from 'node:child_process'
import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const HERE = dirname(fileURLToPath(import.meta.url))
export const CHAT = process.env.QA_CHAT ?? 'https://chat-qa.desk.wagu.lu'
export const AUTH = process.env.QA_AUTH ?? 'https://auth.desk.wagu.lu'
export const SITE = process.env.QA_SITE ?? 'https://qa.desk.wagu.lu'
export const RUN = process.env.QA_RUN ?? new Date().toISOString().slice(0, 10)
export const RUN_DIR = join(HERE, '..', 'runs', RUN)

const CHROMIUM = process.env.CHROMIUM ?? '/nix/store/p0frqxc6jrlcxnhy0jk4di8hv691fcry-chromium-158.0.8127.88/bin/chromium'
const PUPPETEER = process.env.PUPPETEER ?? '/tmp/claude-1000/-home-westixy-dev-gh-wagudesk/ba121ff7-a163-49ab-91be-f1ee9aedcf0b/scratchpad/pptr/node_modules/puppeteer-core/lib/esm/puppeteer/puppeteer-core.js'

/** The password of a qa login, from gopass (never printed). */
export function password(login) {
  return execFileSync('gopass', ['show', '-o', `wagudesk/qa/login/${login}`], { encoding: 'utf8' }).trim()
}

/** A browser and a page; console errors and failed requests are collected in s.errors. */
export async function open({ width = 1280, height = width <= 500 ? 844 : 900, headless = true } = {}) {
  const puppeteer = (await import(PUPPETEER)).default
  const browser = await puppeteer.launch({ executablePath: CHROMIUM, headless, args: ['--no-sandbox'] })
  const ctx = await browser.createBrowserContext()
  const page = await ctx.newPage()
  await page.setViewport({ width, height, isMobile: width <= 500, hasTouch: width <= 500 })
  const errors = []
  page.on('console', (m) => { if (m.type() === 'error') errors.push(`console: ${m.text()}`) })
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`))
  page.on('requestfailed', (r) => errors.push(`requestfailed: ${r.url()} ${r.failure()?.errorText}`))
  page.on('response', (r) => { if (r.status() >= 500) errors.push(`http ${r.status()}: ${r.url()}`) })
  return { browser, ctx, page, errors }
}

export async function close(s) { await s.browser.close() }

/** Sign in with the folded login/password form, end in the chat. */
export async function signIn(page, login, pw = password(login)) {
  await page.goto(`${CHAT}/`, { waitUntil: 'networkidle2' })
  if (new URL(page.url()).origin === CHAT) return // already in
  await page.waitForSelector('details summary', { timeout: 10_000 })
  if (!(await page.$eval('details', (d) => d.open))) await page.click('details summary')
  await page.type('input[name=login]', login)
  await page.type('input[name=password]', pw)
  await Promise.all([page.waitForNavigation({ waitUntil: 'networkidle2' }), page.click('form button[type=submit]')])
  const me = await api(page, 'GET', '/me').catch(() => null)
  if (me?.login !== login) throw new Error(`sign-in as ${login} failed (now at ${page.url()})`)
}

/** The chat's API (/api/v1...) from the page, with its cookie. */
export async function api(page, method, path, body) {
  return page.evaluate(async (method, path, body) => {
    const r = await fetch(`/api/v1${path}`, { method, headers: body ? { 'content-type': 'application/json' } : {}, body: body ? JSON.stringify(body) : undefined })
    const t = await r.text()
    let j; try { j = JSON.parse(t) } catch { j = t }
    if (!r.ok) throw new Error(`${method} ${path}: ${r.status} ${typeof j === 'string' ? j : JSON.stringify(j)}`)
    return j
  }, method, path, body ?? null)
}

/**
 * Send a message (a new conversation unless `thread` is given), wait until
 * the answer is done or a confirmation waits. Returns { thread, answer,
 * gates, messages, ms }. `answer` is the text of the last assistant message.
 */
export async function chat(page, text, { thread, timeout = 300_000 } = {}) {
  const t0 = Date.now()
  if (!thread) { thread = await page.evaluate(() => crypto.randomUUID()); await api(page, 'PUT', `/threads/${thread}`) }
  const id = await page.evaluate(() => crypto.randomUUID())
  await api(page, 'POST', `/threads/${thread}/messages`, { id, text })
  let t
  await new Promise((r) => setTimeout(r, 1500))
  for (;;) {
    t = await api(page, 'GET', `/threads/${thread}`)
    if (!t.running || (t.gates ?? []).length) break
    if (Date.now() - t0 > timeout) throw new Error(`no end after ${timeout} ms (thread ${thread})`)
    await new Promise((r) => setTimeout(r, 2000))
  }
  const last = [...(t.messages ?? [])].reverse().find((m) => m.role === 'assistant')
  const answer = (last?.parts ?? []).filter((p) => p.type === 'text').map((p) => p.text).join('\n') || last?.text || ''
  return { thread, answer, gates: t.gates ?? [], messages: t.messages ?? [], ms: Date.now() - t0 }
}

/** Answer a waiting confirmation, then wait like chat(). */
export async function answerGate(page, thread, call, allow, { timeout = 300_000 } = {}) {
  await api(page, 'POST', `/threads/${thread}/gates/${encodeURIComponent(call)}`, { allow })
  const t0 = Date.now()
  let t
  for (;;) {
    await new Promise((r) => setTimeout(r, 2000))
    t = await api(page, 'GET', `/threads/${thread}`)
    if (!t.running || (t.gates ?? []).length) break
    if (Date.now() - t0 > timeout) throw new Error(`no end after ${timeout} ms`)
  }
  return t
}

/** Open the conversation in the UI (to look at it, screenshot it). */
export async function openThread(page, thread) {
  await page.goto(`${CHAT}/t/${thread}`, { waitUntil: 'networkidle2' })
}

/** Full-page screenshot into qa/runs/<run>/shots/<name>.png; returns the path. */
export async function shot(page, name) {
  const file = join(RUN_DIR, 'shots', `${name}.png`)
  mkdirSync(dirname(file), { recursive: true })
  await page.screenshot({ path: file, fullPage: true })
  return file
}

/** Append a line to qa/runs/<run>/log.md (what was done, what was seen). */
export function log(line) {
  mkdirSync(RUN_DIR, { recursive: true })
  writeFileSync(join(RUN_DIR, 'log.md'), `- ${new Date().toISOString().slice(11, 19)} ${line}\n`, { flag: 'a' })
}

/** Layout check: no horizontal scroll (phones). */
export async function fits(page) {
  // Compare with the width asked for: with isMobile, innerWidth grows with
  // an overflowing content, so it cannot tell.
  const w = page.viewport()?.width ?? 1280
  return page.evaluate((w) => document.documentElement.scrollWidth <= w + 1, w)
}

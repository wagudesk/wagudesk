// Smoke test of the QA kit: both accounts sign in, one short exchange.
import { open, signIn, chat, shot, close, api, fits, log } from '../lib/browser.mjs'
let bad = 0
const ok = (c, what, extra = '') => { console.log(`${c ? 'ok  ' : 'FAIL'} ${what}${extra ? ` — ${extra}` : ''}`); if (!c) bad++ }
for (const [login, width] of [[process.env.QA_LOGIN ?? 'qa-admin', 1280], ['qa-member', 390]]) {
  const s = await open({ width })
  try {
    await signIn(s.page, login)
    const me = await api(s.page, 'GET', '/me')
    ok(me.login === login, `${login}: signed in`, `role ${me.role ?? '?'}`)
    if (login !== 'qa-member') {
      const r = await chat(s.page, 'Réponds juste « pong », sans rien d’autre.')
      ok(/pong/i.test(r.answer), 'chat: an answer', `${r.ms} ms: ${r.answer.slice(0, 80)}`)
      await api(s.page, 'DELETE', `/threads/${r.thread}`)
    }
    await s.page.goto(s.page.url(), { waitUntil: 'networkidle2' })
    ok(await fits(s.page), `${login}: page fits ${width}px`)
    console.log('     shot:', await shot(s.page, `smoke-${login}`))
    ok(!s.errors.length, `${login}: no console/network errors`, s.errors.slice(0, 3).join(' | '))
  } catch (e) { ok(false, `${login}: ${e.message}`) } finally { await close(s) }
}
log(`smoke: ${bad ? `${bad} failure(s)` : 'all ok'}`)
process.exit(bad ? 1 : 0)

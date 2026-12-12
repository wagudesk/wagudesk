// mcp-compta end to end, against a Dolibarr (a throwaway one: it writes).
// env: MCP_URL, MCP_BEARER (an admin), MCP_BEARER_MEMBER (a member),
//      DOLIBARR_URL, DOLIBARR_API_KEY (to set up a bank account)
const t0 = Date.now()
const log = (...a) => console.log(`${((Date.now() - t0) / 1000).toFixed(1)}s`, ...a)
let pass = 0, fail = 0
const check = (ok, what, detail) => { ok ? pass++ : fail++; log(ok ? 'PASS' : 'FAIL', what, ok || detail == null ? '' : `\n      ${String(detail).slice(0, 600)}`) }

/** A minimal MCP client (streamable HTTP). */
async function mcp(bearer) {
  let session = null, id = 0
  const post = async (body) => {
    const r = await fetch(process.env.MCP_URL, {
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
const num = (re, s) => Number(s.match(re)?.[1])

// No bearer, unknown bearer: 401.
for (const h of [{}, { Authorization: 'Bearer nope' }]) {
  const r = await fetch(process.env.MCP_URL, { method: 'POST', headers: { ...h, 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' }, body: '{}' })
  check(r.status === 401, `${h.Authorization ? 'unknown' : 'no'} bearer: 401 (${r.status})`)
}

// A bank account to receive payments (setup, outside the tools).
const D = `${process.env.DOLIBARR_URL}/api/index.php`, K = { DOLAPIKEY: process.env.DOLIBARR_API_KEY, 'Content-Type': 'application/json' }
let banks = await (await fetch(`${D}/bankaccounts`, { headers: K })).json()
if (!Array.isArray(banks) || !banks.length) {
  const r = await fetch(`${D}/bankaccounts`, { method: 'POST', headers: K, body: JSON.stringify({ ref: 'POST', label: 'PostFinance', type: 1, courant: 1, country_id: 6, currency_code: 'CHF', date_solde: Math.floor(Date.now() / 1000), solde: 0 }) })
  log('bank account created:', r.status, (await r.text()).slice(0, 100))
}

const admin = await mcp(process.env.MCP_BEARER)
const member = await mcp(process.env.MCP_BEARER_MEMBER)
const tools = await admin.list()
const want = ['compta_thirdparties', 'compta_thirdparty', 'compta_products', 'compta_proposals', 'compta_proposal', 'compta_invoices', 'compta_invoice', 'compta_overdue_invoices', 'compta_payment_setup',
  'compta_create_thirdparty', 'compta_create_proposal', 'compta_validate_proposal', 'compta_close_proposal', 'compta_create_invoice', 'compta_validate_invoice', 'compta_add_payment']
check(want.every((t) => tools.includes(t)), `tools listed (${tools.length})`, tools.join(' '))

const name = `Test Atelier ${Date.now() % 100000}`
let r = await admin.call('compta_create_thirdparty', { name, email: 'atelier@example.ch', town: 'Lausanne', zip: '1003', confirmed: false })
check(r.error && /confirmed: true/.test(r.text), 'write without confirmed: refused, says how to confirm', r.text)
r = await member.call('compta_create_thirdparty', { name, confirmed: true })
check(r.error && /only an admin/.test(r.text), 'member cannot write', r.text)
r = await admin.call('compta_create_thirdparty', { name, email: 'atelier@example.ch', town: 'Lausanne', zip: '1003', confirmed: true })
check(!r.error && r.text.includes(name), 'admin creates a customer', r.text)
const soc = num(/#(\d+)/, r.text)

r = await member.call('compta_thirdparties', { search: name.split(' ').pop() })
check(!r.error && r.text.includes(name), 'member can read: search finds it', r.text)
r = await admin.call('compta_thirdparties', { search: "x') or (1:=:1" })
check(!r.error && !r.text.includes(name), 'search text cannot widen the filter', r.text)
r = await admin.call('compta_thirdparty', { id: soc })
check(!r.error && /1003 Lausanne, CH/.test(r.text), 'thirdparty detail (address, country)', r.text)

const lines = [{ description: 'Audit infrastructure', qty: 2, unit_price: 950, vat_rate: 8.1 }, { description: 'Mise en place CI/CD', qty: 1, unit_price: 1200, vat_rate: 8.1 }]
r = await admin.call('compta_create_proposal', { thirdparty_id: soc, date: '2026-12-09', lines, public_note: 'Merci !', confirmed: true })
check(!r.error && /3100\.00 HT \/ 3351\.10 TTC · draft/.test(r.text) && /2 × 950\.00 HT/.test(r.text), 'draft quote with lines and totals', r.text)
const prop = num(/#(\d+)/, r.text)
r = await admin.call('compta_validate_proposal', { id: prop, confirmed: true })
check(!r.error && /validated/.test(r.text) && !/\(PROV/.test(r.text), 'quote validated (final number)', r.text)
r = await admin.call('compta_close_proposal', { id: prop, signed: true, confirmed: true })
check(!r.error && /signed/.test(r.text), 'quote signed', r.text)
r = await member.call('compta_proposals', { thirdparty_id: soc, status: 'signed' })
check(!r.error && r.text.startsWith('1 quotes'), 'quotes filtered by customer and status', r.text)

r = await admin.call('compta_create_invoice', { thirdparty_id: soc, from_proposal_id: prop, date: '2026-12-09', confirmed: true })
check(!r.error && /3100\.00 HT \/ 3351\.10 TTC · draft/.test(r.text) && (r.text.match(/\n  - /g) ?? []).length === 2 && /marked billed/.test(r.text), 'invoice from the quote (2 lines, not doubled), quote billed', r.text)
const inv = num(/#(\d+)/, r.text)
r = await admin.call('compta_proposal', { id: prop })
check(/billed/.test(r.text), 'quote now billed', r.text)
r = await admin.call('compta_add_payment', { invoice_id: inv, date: '2026-12-10', payment_type_id: 1, bank_account_id: 1, confirmed: true })
check(r.error && /is draft/.test(r.text), 'payment on a draft invoice: refused', r.text)
r = await admin.call('compta_validate_invoice', { id: inv, confirmed: true })
check(!r.error && /unpaid/.test(r.text), 'invoice validated (unpaid)', r.text)

r = await admin.call('compta_payment_setup')
check(!r.error && /bank accounts:/.test(r.text) && /payment types:/.test(r.text), 'payment setup', r.text)
const bank = num(/bank accounts:\n#(\d+)/, r.text)
const vir = num(/#(\d+) [^\n]*\(VIR\)/, r.text)
r = await admin.call('compta_add_payment', { invoice_id: inv, date: '2026-12-10', amount: 1000, payment_type_id: vir, bank_account_id: bank, reference: 'acompte', confirmed: true })
check(!r.error && /unpaid/.test(r.text) && /remaining to pay: 2351\.10/.test(r.text), 'partial payment', r.text)
r = await admin.call('compta_add_payment', { invoice_id: inv, date: '2026-12-11', payment_type_id: vir, bank_account_id: bank, confirmed: true })
check(!r.error && /paid/.test(r.text) && !/unpaid/.test(r.text), 'payment of the rest: invoice paid', r.text)
r = await member.call('compta_invoice', { id: inv })
check(!r.error && (r.text.match(/\n  - 2026-12-1/g) ?? []).length === 2, 'invoice detail lists both payments', r.text)
r = await member.call('compta_invoices', { thirdparty_id: soc, status: 'paid' })
check(!r.error && r.text.startsWith('1 invoices'), 'invoices filtered by status', r.text)
// Backlog 04: a paid invoice is never overdue (JSON, an empty list).
r = await member.call('compta_overdue_invoices', { id: inv })
check(!r.error && JSON.parse(r.text).invoices.length === 0, 'paid invoice: not overdue', r.text)

r = await admin.call('compta_invoice', { id: 999999 })
check(r.error && /Dolibarr 404/.test(r.text) && !/debug|\.php/.test(r.text), 'unknown id: short error, no Dolibarr debug', r.text)
r = await admin.call('compta_create_proposal', { thirdparty_id: soc, date: '9.12.2026', lines, confirmed: true })
check(r.error && /YYYY-MM-DD/.test(r.text), 'bad date refused', r.text)

log(`${pass} passed, ${fail} failed`)
process.exit(fail ? 1 : 0)

// Fake AI providers for a team's own providers (BYOK,
// docs/developers/llm-providers.md), in-process for tests/agent.mjs:
// - fakeOpenAi: OpenAI chat completions under /v1 (streamed; a non-streamed
//   request, as dictation's, gets one JSON answer), Bearer <key>.
// - fakeAnthropic: Anthropic Messages under /v1/messages (streamed events),
//   x-api-key <key> and anthropic-version.
// Each: { url, requests, script, fail, close }. `script`: next answers,
// {text} or {tool, args}; empty: "Réponse de <name>." `fail`: an HTTP
// status for every request while set (503: down). A wrong key gets 401
// with the key it was sent echoed back (as some providers do), so a test
// can check it never reaches a log or the model.
import http from 'node:http'
import { randomBytes } from 'node:crypto'

const serve = (handler) => new Promise((ok) => {
  const s = http.createServer((req, res) => {
    let body = ''
    req.on('data', (d) => { body += d })
    req.on('end', () => handler(req, res, body))
  })
  s.listen(0, '127.0.0.1', () => ok(s))
})

export async function fakeOpenAi({ name = 'openai', key }) {
  const f = { requests: [], script: [], fail: 0 }
  const s = await serve((req, res, body) => {
    if (req.method !== 'POST' || !req.url.startsWith('/v1/chat/completions')) { res.writeHead(404); return res.end('{}') }
    const b = JSON.parse(body || '{}')
    f.requests.push({ ...b, headers: req.headers, url: req.url })
    if (req.headers.authorization !== `Bearer ${key}`) {
      res.writeHead(401, { 'Content-Type': 'application/json' })
      return res.end(JSON.stringify({ error: { message: `Incorrect API key provided: ${req.headers.authorization}`, code: 401 } }))
    }
    if (f.fail) { res.writeHead(f.fail, { 'Content-Type': 'application/json' }); return res.end(JSON.stringify({ error: { message: `fail ${f.fail}`, code: f.fail } })) }
    if (!b.stream) {
      res.writeHead(200, { 'Content-Type': 'application/json' })
      return res.end(JSON.stringify({ id: 'x', object: 'chat.completion', model: b.model, choices: [{ index: 0, message: { role: 'assistant', content: f.script.shift()?.text ?? `Transcription de ${name}.` }, finish_reason: 'stop' }] }))
    }
    const next = f.script.shift()
    const gid = `gen-${randomBytes(6).toString('hex')}`
    const c = (delta, finish) => `data: ${JSON.stringify({ id: gid, object: 'chat.completion.chunk', created: 1, model: b.model, choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`
    res.writeHead(200, { 'Content-Type': 'text/event-stream' })
    if (next?.tool) {
      res.write(c({ role: 'assistant', content: '', tool_calls: [{ index: 0, id: next.id ?? `call_${randomBytes(4).toString('hex')}`, type: 'function', function: { name: next.tool, arguments: JSON.stringify(next.args ?? {}) } }] }, null))
      res.write(c({}, 'tool_calls'))
    } else {
      res.write(c({ role: 'assistant', content: next?.text ?? `Réponse de ${name}.` }, null))
      res.write(c({}, 'stop'))
    }
    res.write(`data: ${JSON.stringify({ id: gid, object: 'chat.completion.chunk', created: 1, model: b.model, choices: [], usage: { prompt_tokens: 21, completion_tokens: 4, total_tokens: 25, cost: 0.5 } })}\n\n`)
    res.write('data: [DONE]\n\n')
    res.end()
  })
  return { get requests() { return f.requests }, script: f.script, set fail(v) { f.fail = v }, get fail() { return f.fail }, url: `http://127.0.0.1:${s.address().port}/v1`, close: () => s.close() }
}

export async function fakeAnthropic({ name = 'anthropic', key }) {
  const f = { requests: [], script: [], fail: 0 }
  const s = await serve((req, res, body) => {
    if (req.method !== 'POST' || !req.url.startsWith('/v1/messages')) { res.writeHead(404); return res.end('{}') }
    const b = JSON.parse(body || '{}')
    f.requests.push({ ...b, headers: req.headers, url: req.url })
    if (req.headers['x-api-key'] !== key || !req.headers['anthropic-version']) {
      res.writeHead(401, { 'Content-Type': 'application/json' })
      return res.end(JSON.stringify({ type: 'error', error: { type: 'authentication_error', message: `invalid x-api-key ${req.headers['x-api-key']}` } }))
    }
    if (f.fail) { res.writeHead(f.fail, { 'Content-Type': 'application/json' }); return res.end(JSON.stringify({ type: 'error', error: { type: 'overloaded_error', message: `fail ${f.fail}` } })) }
    const next = f.script.shift()
    const ev = (type, data) => `event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`
    res.writeHead(200, { 'Content-Type': 'text/event-stream' })
    res.write(ev('message_start', { message: { id: `msg_${randomBytes(6).toString('hex')}`, type: 'message', role: 'assistant', model: b.model, content: [], stop_reason: null, usage: { input_tokens: 30, output_tokens: 1 } } }))
    if (next?.tool) {
      res.write(ev('content_block_start', { index: 0, content_block: { type: 'tool_use', id: next.id ?? `toolu_${randomBytes(4).toString('hex')}`, name: next.tool, input: {} } }))
      res.write(ev('content_block_delta', { index: 0, delta: { type: 'input_json_delta', partial_json: JSON.stringify(next.args ?? {}) } }))
      res.write(ev('content_block_stop', { index: 0 }))
      res.write(ev('message_delta', { delta: { stop_reason: 'tool_use' }, usage: { output_tokens: 6 } }))
    } else {
      res.write(ev('content_block_start', { index: 0, content_block: { type: 'text', text: '' } }))
      res.write(ev('content_block_delta', { index: 0, delta: { type: 'text_delta', text: next?.text ?? `Réponse de ${name}.` } }))
      res.write(ev('content_block_stop', { index: 0 }))
      res.write(ev('message_delta', { delta: { stop_reason: 'end_turn' }, usage: { output_tokens: 6 } }))
    }
    res.write(ev('message_stop', {}))
    res.end()
  })
  return { get requests() { return f.requests }, script: f.script, set fail(v) { f.fail = v }, get fail() { return f.fail }, url: `http://127.0.0.1:${s.address().port}/v1`, close: () => s.close() }
}

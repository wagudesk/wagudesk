// A fake OpenAI-compatible model (OpenRouter's paths) for a local stack
// without a real key: streams "pong" by default; a script of answers
// (POST /__script, a JSON array of {tool, args} or {text}) makes it call
// tools. GET /__requests: the requests it got (the last 20).
// Run in a container on the stack's network (tests/workspace-browser.sh):
//   docker run -d --network wagudesk-<id>_default --ip <net>.30 \
//     -v $PWD/tests/fake-llm.mjs:/f.mjs:ro node:22-alpine node /f.mjs
// and the stack's [llm] base_url = http://<net>.30:8080/api/v1.
import http from 'node:http'
import { randomBytes } from 'node:crypto'

const script = []
const requests = []
const sse = (res, delta, finish) => res.write(`data: ${JSON.stringify({ id: 'gen-fake', object: 'chat.completion.chunk', created: Math.floor(Date.now() / 1000), model: 'test/model', choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`)

http.createServer((req, res) => {
  let body = ''
  req.on('data', (d) => { body += d })
  req.on('end', () => {
    if (req.url === '/__script' && req.method === 'POST') {
      script.push(...JSON.parse(body))
      res.writeHead(200); return res.end('{}')
    }
    if (req.url === '/__requests') {
      res.writeHead(200, { 'Content-Type': 'application/json' }); return res.end(JSON.stringify(requests))
    }
    if (req.url.startsWith('/api/v1/models')) {
      res.writeHead(200, { 'Content-Type': 'application/json' })
      return res.end(JSON.stringify({ data: [{ id: 'test/model', name: 'Test', context_length: 100000, supported_parameters: ['tools'], pricing: { prompt: '0', completion: '0' } }] }))
    }
    if (req.method === 'POST' && req.url.startsWith('/api/v1/chat/completions')) {
      let b = {}
      try { b = JSON.parse(body) } catch {}
      requests.push({ at: Date.now(), messages: (b.messages ?? []).slice(-3), tools: (b.tools ?? []).map((t) => t.function?.name) })
      requests.splice(0, Math.max(0, requests.length - 20))
      res.writeHead(200, { 'Content-Type': 'text/event-stream' })
      const next = script.shift()
      if (next?.tool) {
        sse(res, { role: 'assistant', content: '', tool_calls: [{ index: 0, id: `call_${randomBytes(4).toString('hex')}`, type: 'function', function: { name: next.tool, arguments: JSON.stringify(next.args ?? {}) } }] }, null)
        sse(res, {}, 'tool_calls')
      } else {
        sse(res, { role: 'assistant', content: next?.text ?? 'pong' }, null)
        sse(res, {}, 'stop')
      }
      res.write('data: {"id":"gen-fake","object":"chat.completion.chunk","choices":[],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}\n\n')
      res.write('data: [DONE]\n\n')
      return res.end()
    }
    res.writeHead(404); res.end('{}')
  })
}).listen(8080, () => console.log('fake LLM on :8080'))

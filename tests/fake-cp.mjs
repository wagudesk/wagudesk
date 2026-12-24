// A fake wgd-cp (cp/src/serve.rs) for the page tests (tests/team-page.mjs,
// tests/admin-page.mjs): the teams as wgd-cp shows them, with the team's own
// AI providers (cp/src/team_llm.rs), every call recorded; each action a task
// done at once. Its rights are wgd-cp's: a superadmin or the team's admins.
// startFakeCp({ teams: { <id>: { admins: [email], allowed } }, superadmins }) ->
// { url, key, calls, ai(id), close() }.
import http from 'node:http'
import { randomBytes } from 'node:crypto'

// A few of the presets (cp/src/providers.rs), as wgd-cp gives them.
export const PRESETS = [
  { kind: 'openrouter', label: 'OpenRouter', protocol: 'openai', url: 'https://openrouter.ai/api/v1', url_hint: '', needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: 'https://openrouter.ai/settings/keys', note: 'Des centaines de modèles avec une seule clé.' },
  { kind: 'anthropic', label: 'Anthropic', protocol: 'anthropic', url: 'https://api.anthropic.com/v1', url_hint: '', needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: 'https://console.anthropic.com/settings/keys', note: "Claude, par l'API Messages d'Anthropic." },
  { kind: 'mistral', label: 'Mistral', protocol: 'openai', url: 'https://api.mistral.ai/v1', url_hint: '', needs_url: false, needs_region: false, api_version: false, needs_key: true, key_url: 'https://console.mistral.ai/api-keys', note: 'Modèles européens (France).' },
  { kind: 'bedrock', label: 'AWS Bedrock', protocol: 'openai', url: 'https://bedrock-runtime.{region}.amazonaws.com/openai/v1', url_hint: '', needs_url: false, needs_region: true, api_version: false, needs_key: true, key_url: '', note: "Son point d'accès compatible OpenAI." },
  { kind: 'openai-compatible', label: 'Compatible OpenAI', protocol: 'openai', url: '', url_hint: 'https://…/v1 (ou http://10.x.x.x:11434/v1)', needs_url: true, needs_region: false, api_version: false, needs_key: false, key_url: '', note: "vLLM, LiteLLM, Ollama, llama.cpp… : n'importe quel serveur compatible OpenAI." },
]

export async function startFakeCp({ teams, superadmins }) {
  const key = randomBytes(32).toString('hex')
  const calls = []
  const tasks = new Map()
  let n = 0
  const state = {}
  for (const [id, t] of Object.entries(teams)) {
    state[id] = {
      task: null,
      history: [],
      ai: {
        allowed: !!t.allowed, active: false, error: null, usage: null, models: {}, presets: PRESETS,
        providers: t.allowed ? [{ id: 'mistral', kind: 'mistral', label: 'Mistral', url: 'https://api.mistral.ai/v1', url_set: null, host: 'api.mistral.ai', region: null, api_version: null, key_set: true, check: { at: 1798000000, ok: true, models: 2 }, used_by: [] }] : [],
      },
    }
  }
  const may = (id, by) => superadmins.includes(by) || (teams[id]?.admins ?? []).includes(by)
  const team = (id, by) => {
    const s = state[id]
    return {
      team: id, name: id, domains: `@${id}.example`, members: (teams[id].admins ?? []).map((e) => ({ email: e, name: e, role: 'admin', login: e.split('@')[0], github: '', github_state: '' })),
      byok: false, byok_possible: true, endpoint: null, history: s.history, task: s.task, secrets: [],
      modules: { code: true, runner: false, runner_chat: false, mail: false, compta: false, dns: false, browser: false, procedures: false, telegram: false, voice: false, routines: false, api: false, mqtt: false, trajectories: false, shot: false },
      browser_sites: [], memory: 'files', monthly_usd: null, superadmin: superadmins.includes(by), sites: [], sites_max: 3, sites_max_set: null,
      github: { repo: `wagudesk/ws-${id}`, error: '' }, github_app: { on: false }, ai: s.ai, own_llm: s.ai.active,
    }
  }
  const done = (id, action, by) => {
    const t = { id: ++n, team: id, action, by, state: 'done', log: [], error: '', started: 1, ended: 2 }
    tasks.set(t.id, t)
    state[id].task = t
    state[id].history.unshift({ at: 1798000000, by, action, detail: '', ok: true })
    return t.id
  }
  const server = http.createServer((req, res) => {
    let raw = ''
    req.on('data', (d) => { raw += d })
    req.on('end', () => {
      const send = (c, v) => { res.writeHead(c, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(v)) }
      if (req.headers['x-wgd-cp-key'] !== key) return send(401, { error: 'bad key' })
      const u = new URL(req.url, 'http://x')
      const b = raw ? JSON.parse(raw) : {}
      const by = req.method === 'GET' ? u.searchParams.get('by') : b.by
      calls.push({ method: req.method, path: u.pathname, query: Object.fromEntries(u.searchParams), body: b })
      if (u.pathname === '/v1/ping') return send(200, { ok: true })
      let m = u.pathname.match(/^\/v1\/tasks\/(\d+)$/)
      if (m) return tasks.has(+m[1]) ? send(200, tasks.get(+m[1])) : send(404, { error: 'no such task' })
      m = u.pathname.match(/^\/v1\/teams\/([^/]+)(\/.*)?$/)
      if (!m || !state[m[1]]) return send(404, { error: 'no such team' })
      const [, id, rest = ''] = m
      if (!may(id, by)) return send(403, { error: 'not an admin of this team' })
      const ai = state[id].ai
      if (req.method === 'GET' && rest === '') return send(200, team(id, by))
      if (req.method === 'GET' && rest === '/ai/models') {
        if (!ai.providers.some((p) => p.id === u.searchParams.get('provider'))) return send(422, { error: 'ai noprovider: no provider' })
        return send(200, { provider: u.searchParams.get('provider'), listed: true, models: [
          { id: 'mistral-large-latest', tools: true, vision: false, audio: false, checked: false },
          { id: 'pixtral-large-latest', tools: true, vision: true, audio: false, checked: false },
          { id: 'voxtral-small-latest', tools: null, vision: null, audio: true, checked: false },
        ] })
      }
      if (req.method !== 'POST') return send(404, { error: 'not found' })
      if (rest === '/settings') {
        if (!superadmins.includes(by)) return send(403, { error: 'superadmins only' })
        if (typeof b.byok === 'boolean') ai.allowed = b.byok
        return send(202, { task: done(id, 'team.settings', by) })
      }
      if (rest.startsWith('/ai/') && !ai.allowed) return send(422, { error: 'ai notallowed: the team\'s own AI providers are not allowed for this team' })
      if (rest === '/ai/providers') {
        if (b.url && /^http:\/\/(?!10\.|127\.|192\.168\.)/.test(b.url)) return send(422, { error: 'ai url: https://… (plain http only to a private address)' })
        if (!ai.providers.some((p) => p.id === b.id)) ai.providers.push({ id: b.id, kind: b.kind, label: b.kind, url: b.url, url_set: b.url || null, host: (b.url || '').replace(/^https?:\/\//, '').split('/')[0], region: b.region || null, api_version: b.api_version || null, key_set: !!b.key, check: { at: 1798000000, ok: true, models: 1 }, used_by: [] })
        return send(202, { task: done(id, 'ai.provider.set', by) })
      }
      if (rest === '/ai/providers/remove') {
        if (!ai.providers.some((p) => p.id === b.id)) return send(422, { error: `ai noprovider: no provider "${b.id}"` })
        ai.providers = ai.providers.filter((p) => p.id !== b.id)
        return send(202, { task: done(id, 'ai.provider.remove', by) })
      }
      if (rest === '/ai/usage') {
        if (!b.chat) return send(422, { error: 'ai usage: the chat model is required' })
        ai.usage = { chat: b.chat, images: b.images, dictation: b.dictation, tasks: b.tasks, fallback: b.fallback }
        ai.active = true
        return send(202, { task: done(id, 'ai.usage', by) })
      }
      if (rest === '/ai/test') return send(202, { task: done(id, 'ai.test', by) })
      if (rest === '/ai/wagudesk') {
        ai.usage = null
        ai.active = false
        return send(202, { task: done(id, 'ai.wagudesk', by) })
      }
      send(404, { error: 'not found' })
    })
  })
  await new Promise((r) => server.listen(0, '127.0.0.1', r))
  return { url: `http://127.0.0.1:${server.address().port}`, key, calls, ai: (id) => state[id].ai, close: () => server.close() }
}

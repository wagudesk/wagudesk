// Le seul fichier qui parle au serveur. Contrat : WebChat v2 (voir PROBE.md).
// Remplacer IronClaw par notre serveur = ne rien changer ici si les routes tiennent.
import { writable } from 'svelte/store';

export const conn = writable({ base: '', token: '' });

let current = { base: '', token: '' };
conn.subscribe((v) => (current = v));

const K_BASE = 'wgupoc_base';
const K_TOKEN = 'wgupoc_token';

export function loadConn() {
  conn.set({
    base: sessionStorage.getItem(K_BASE) ?? '',
    token: sessionStorage.getItem(K_TOKEN) ?? ''
  });
}

export function saveConn(base, token) {
  sessionStorage.setItem(K_BASE, base.trim());
  sessionStorage.setItem(K_TOKEN, token.trim());
  conn.set({ base: base.trim(), token: token.trim() });
}

export function forgetConn() {
  sessionStorage.removeItem(K_TOKEN);
  conn.set({ base: current.base, token: '' });
}

export const newActionId = () =>
  globalThis.crypto?.randomUUID?.() ?? `a${Date.now()}${Math.random().toString(16).slice(2)}`;

const origin = (base) => base.replace(/\/+$/, '');
const v2 = (path) => `${origin(current.base)}/api/webchat/v2${path}`;

export class ApiError extends Error {
  constructor(status, payload) {
    super(`HTTP ${status}`);
    this.status = status;
    this.payload = payload;
  }
}

async function call(path, { method = 'GET', body } = {}) {
  if (!current.base) throw new Error('Aucune base URL configurée.');
  const res = await fetch(v2(path), {
    method,
    headers: {
      'content-type': 'application/json',
      ...(current.token ? { authorization: `Bearer ${current.token}` } : {})
    },
    body: body === undefined ? undefined : JSON.stringify(body)
  });
  const raw = await res.text();
  let payload = null;
  try {
    payload = raw ? JSON.parse(raw) : null;
  } catch {
    payload = raw;
  }
  if (!res.ok) throw new ApiError(res.status, payload);
  return payload;
}

export const api = {
  health: async () => (await fetch(`${origin(current.base)}/api/health`)).ok,
  session: () => call('/session'),
  threads: () => call('/threads'),
  newThread: (clientActionId) =>
    call('/threads', { method: 'POST', body: { client_action_id: clientActionId } }),
  timeline: (threadId) => call(`/threads/${encodeURIComponent(threadId)}/timeline`),
  send: (threadId, clientActionId, content) =>
    call('/channels/web-app/messages', {
      method: 'POST',
      body: { client_action_id: clientActionId, thread_id: threadId, content }
    }),
  settingsTools: () => call('/settings/tools')
};

// Les formes de réponse ne sont pas documentées : on tolère plusieurs clés.
export function listOf(payload, ...keys) {
  if (Array.isArray(payload)) return payload;
  for (const k of keys) if (Array.isArray(payload?.[k])) return payload[k];
  return [];
}

export function textOf(content) {
  if (content == null) return '';
  if (typeof content === 'string') return content;
  if (Array.isArray(content))
    return content.map((p) => (typeof p === 'string' ? p : p?.text ?? '')).join('');
  return content.text ?? JSON.stringify(content);
}

export const idOf = (payload, ...keys) => {
  for (const k of keys) if (payload?.[k]) return payload[k];
  return payload?.id ?? null;
};

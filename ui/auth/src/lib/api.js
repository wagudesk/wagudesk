// wgd-auth's JSON API (stack/auth/src/api.rs). Errors are fixed codes.

export class ApiError extends Error {
  constructor(status, code, detail = '') {
    super(code)
    this.status = status
    this.code = code
    // wgd-cp's reason for a refused value (the superadmin's configuration).
    this.detail = detail
  }
}

async function call(method, path, body, token) {
  const headers = { Accept: 'application/json' }
  if (body !== undefined) headers['Content-Type'] = 'application/json'
  if (token) headers['X-Wgd-Token'] = token
  let r
  try {
    r = await fetch(path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body), credentials: 'same-origin', cache: 'no-store' })
  } catch {
    throw new ApiError(0, 'network')
  }
  const v = await r.json().catch(() => null)
  if (!r.ok) throw new ApiError(r.status, v?.error ?? 'server', v?.detail ?? '')
  return { status: r.status, ...(v ?? {}) }
}

export const get = (path) => call('GET', path)
export const post = (path, body, token) => call('POST', path, body ?? {}, token)

/** Not signed in (any more): to the sign-in. */
export function signin() {
  location.assign('/login')
}

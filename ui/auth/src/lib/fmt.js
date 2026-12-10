// Numbers, dates and names as the pages show them.

export const usd = (x) => `${(x ?? 0).toFixed(2)} $`
export const chf = (x) => `${(x ?? 0).toFixed(2)} CHF`

/** "2026-12-10 14:05 UTC" from a Unix time. */
export function when(secs) {
  if (secs == null) return ''
  const d = new Date(secs * 1000)
  const p = (n) => String(n).padStart(2, '0')
  return `${d.getUTCFullYear()}-${p(d.getUTCMonth() + 1)}-${p(d.getUTCDate())} ${p(d.getUTCHours())}:${p(d.getUTCMinutes())} UTC`
}

const MONTHS = ['janvier', 'février', 'mars', 'avril', 'mai', 'juin', 'juillet', 'août', 'septembre', 'octobre', 'novembre', 'décembre']
/** "2026-12" -> "décembre". */
export function month(ym) {
  const m = Number(String(ym ?? '').split('-')[1])
  return MONTHS[m - 1] ?? 'ce mois'
}

/** The first letter, for an avatar or a team's tile. */
export const initial = (s) => ([...(s ?? '')].find((c) => /[\p{L}\p{N}]/u.test(c)) ?? '?').toUpperCase()

/** Credit level: ok, low (under a quarter), out, or na (unknown). */
export function level(t) {
  const limit = t?.limit, left = t?.remaining
  if (limit == null || left == null) return 'na'
  if (left <= 0.005) return 'out'
  if (limit > 0 && left / limit < 0.25) return 'low'
  return 'ok'
}

// The page's prefix under its host ("" or "/v2", vite.config.js UI_BASE).
// SvelteKit 3 has no `base` export any more: resolve('/') is base + "/".
import { resolve } from '$app/paths'

export const base = resolve('/').replace(/\/$/, '')

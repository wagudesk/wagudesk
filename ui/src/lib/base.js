// The page's prefix under its host ("" at the root, or a path: vite.config.js UI_BASE).
// SvelteKit 3 has no `base` export any more: resolve('/') is base + "/".
import { resolve } from '$app/paths'

export const base = resolve('/').replace(/\/$/, '')

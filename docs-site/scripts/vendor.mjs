// Copy the browser files the site loads into public/vendor/ (self-hosted:
// no CDN, so the site's CSP stays 'self'). Run before each build.
import { cpSync, rmSync, mkdirSync } from 'node:fs'

const out = new URL('../public/vendor/mermaid/', import.meta.url)
const src = new URL('../node_modules/mermaid/dist/', import.meta.url)
rmSync(out, { recursive: true, force: true })
mkdirSync(out, { recursive: true })
const noMaps = (p) => !p.endsWith('.map')
cpSync(new URL('mermaid.esm.min.mjs', src), new URL('mermaid.esm.min.mjs', out))
cpSync(new URL('chunks/mermaid.esm.min/', src), new URL('chunks/mermaid.esm.min/', out), { recursive: true, filter: noMaps })

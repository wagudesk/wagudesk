import adapter from '@sveltejs/adapter-static'
import { sveltekit } from '@sveltejs/kit/vite'
import { readFileSync, existsSync } from 'node:fs'

// SvelteKit 3: no svelte.config.js, everything through the plugin.
//
// UI_BASE: where the page lives under its host ("" at the root; "/v2" next
// to IronClaw while both run, agent/Dockerfile).
//
// Dev: /api goes to a local wgd-agent with what the gateway adds in
// production (X-Wgd-Gateway-Key, X-Wgd-User). AGENT_URL (default
// http://127.0.0.1:3190), AGENT_GATEWAY_KEY (default: the key of
// .data/agent-dev, see its run.sh), AGENT_USER (default esteban).
const base = (process.env.UI_BASE ?? '').replace(/\/$/, '')
const keyFile = new URL('../.data/agent-dev/gateway-key', import.meta.url)
const key = process.env.AGENT_GATEWAY_KEY ?? (existsSync(keyFile) ? readFileSync(keyFile, 'utf8').trim() : '')

export default {
  plugins: [
    sveltekit({
      adapter: adapter({ fallback: 'index.html' }),
      paths: { base, relative: false },
      // In the page (meta tag), with the hashes of SvelteKit's own inline
      // script: nothing else runs. Inline style attributes (gauges) only.
      csp: {
        mode: 'hash',
        directives: {
          'default-src': ['self'],
          'script-src': ['self'],
          'style-src': ['self', 'unsafe-inline'],
          'img-src': ['self', 'data:', 'blob:'],
          'font-src': ['self'],
          'connect-src': ['self'],
          'object-src': ['none'],
          'base-uri': ['self'],
          'form-action': ['self'],
        },
      },
    }),
  ],
  server: {
    proxy: {
      [`${base}/api`]: {
        target: process.env.AGENT_URL ?? 'http://127.0.0.1:3190',
        rewrite: (p) => p.slice(base.length),
        headers: { 'X-Wgd-Gateway-Key': key, 'X-Wgd-User': process.env.AGENT_USER ?? 'esteban' },
      },
    },
  },
}

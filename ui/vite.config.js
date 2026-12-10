import adapter from '@sveltejs/adapter-static'
import { sveltekit } from '@sveltejs/kit/vite'
import { readFileSync, existsSync } from 'node:fs'

// SvelteKit 3: no svelte.config.js, everything through the plugin.
//
// Dev: /api goes to a local wgd-agent with what the gateway adds in
// production (X-Wgd-Gateway-Key, X-Wgd-User). AGENT_URL (default
// http://127.0.0.1:3190), AGENT_GATEWAY_KEY (default: the key of
// .data/agent-dev, see its run.sh), AGENT_USER (default esteban).
const keyFile = new URL('../.data/agent-dev/gateway-key', import.meta.url)
const key = process.env.AGENT_GATEWAY_KEY ?? (existsSync(keyFile) ? readFileSync(keyFile, 'utf8').trim() : '')

export default {
  plugins: [sveltekit({ adapter: adapter({ fallback: 'index.html' }) })],
  server: {
    proxy: {
      '/api': {
        target: process.env.AGENT_URL ?? 'http://127.0.0.1:3190',
        headers: { 'X-Wgd-Gateway-Key': key, 'X-Wgd-User': process.env.AGENT_USER ?? 'esteban' },
      },
    },
  },
}

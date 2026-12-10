import adapter from '@sveltejs/adapter-static'
import { sveltekit } from '@sveltejs/kit/vite'

// The sign-in's pages (wgd-auth, stack/auth: web.rs serves build/, api.rs
// the data). Same look as the chat: ../src/app.css, ../src/lib (#lib/*),
// ../static (brand); its own pieces are #auth/* (package.json). A single-page app: every page is index.html.
//
// Dev: /api goes to a wgd-auth (AUTH_URL, default http://127.0.0.1:8000).
export default {
  plugins: [
    sveltekit({
      adapter: adapter({ pages: 'build', assets: 'build', fallback: 'index.html' }),
      files: { assets: '../static' },
      // In the page (meta tag), with the hashes of SvelteKit's own inline
      // script: nothing else runs (wgd-auth adds frame-ancestors).
      csp: {
        mode: 'hash',
        directives: {
          'default-src': ['self'],
          'script-src': ['self'],
          'style-src': ['self', 'unsafe-inline'],
          'img-src': ['self', 'data:'],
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
    proxy: { '/api': process.env.AUTH_URL ?? 'http://127.0.0.1:8000' },
  },
}

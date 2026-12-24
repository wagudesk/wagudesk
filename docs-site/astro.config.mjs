// @ts-check
// The documentation site. Its content is the repository's docs/ folder,
// read as plain Markdown (src/content.config.ts); this file only sets the
// display: the sidebar's order and labels, the look.
import { defineConfig } from 'astro/config'
import starlight from '@astrojs/starlight'
import mdLinks from './plugins/md-links.mjs'

const user = ['getting-started', 'chat', 'confirmations', 'memory', 'skills', 'tasks-and-activity', 'sharing',
  'website', 'code-workspace', 'web', 'business-modules', 'connectors-and-github', 'credit-and-models',
  'team-admin', 'api-access', 'phone', 'privacy']

export default defineConfig({
  site: 'https://docs.desk.wagu.lu',
  markdown: { remarkPlugins: [mdLinks] },
  integrations: [
    starlight({
      title: 'wagudesk docs',
      description: 'User, operations and developer documentation for wagudesk, the team assistant.',
      logo: { src: './src/assets/logo.svg', alt: 'wagudesk' },
      favicon: '/favicon.svg',
      customCss: ['./src/styles/theme.css'],
      head: [
        {
          // ```mermaid blocks (plugins/md-links.mjs) drawn in the browser.
          tag: 'script',
          attrs: { type: 'module' },
          content: `if (document.querySelector('pre.mermaid')) {
  const { default: mermaid } = await import('/vendor/mermaid/mermaid.esm.min.mjs')
  const dark = document.documentElement.dataset.theme !== 'light'
  mermaid.initialize({ startOnLoad: false, theme: dark ? 'dark' : 'default' })
  await mermaid.run({ querySelector: 'pre.mermaid' })
}`,
        },
      ],
      sidebar: [
        { label: 'Start here', items: [{ label: 'Overview', link: '/' }, 'concepts'] },
        { label: 'User guide', items: [{ label: 'Contents', slug: 'user' }, ...user.map((p) => `user/${p}`)] },
        {
          label: 'Operations',
          items: [
            { label: 'Overview', slug: 'operations' },
            'operations/configuration',
            'operations/modules',
            { label: 'Deploying', slug: 'deploy' },
            { label: 'Team model & self-hosting', slug: 'self-hosting' },
          ],
        },
        {
          label: 'Developers',
          items: [
            { label: 'Overview', slug: 'developers' },
            'developers/contributing',
            'project',
            { label: 'How wagudesk works', slug: 'map-wagudesk' },
          ],
        },
        {
          label: 'Design notes',
          collapsed: true,
          items: ['agent', 'agent-spec', 'memory', 'background', 'control-plane'],
        },
      ],
    }),
  ],
})

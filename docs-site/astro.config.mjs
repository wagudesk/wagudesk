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
          content: `const blocks = [...document.querySelectorAll('pre.mermaid')]
if (blocks.length) {
  const { default: mermaid } = await import('/vendor/mermaid/mermaid.esm.min.mjs')
  for (const b of blocks) b.dataset.src = b.textContent
  // Nord, as the chat page; redrawn when the reader switches the theme.
  const draw = async () => {
    const dark = document.documentElement.dataset.theme !== 'light'
    mermaid.initialize({
      startOnLoad: false,
      theme: 'base',
      fontFamily: 'inherit',
      themeVariables: dark
        ? { background: '#2e3440', primaryColor: '#3b4252', primaryTextColor: '#eceff4', primaryBorderColor: '#81a1c1', lineColor: '#88c0d0', secondaryColor: '#434c5e', tertiaryColor: '#2e3440', noteBkgColor: '#4c566a', noteTextColor: '#eceff4', actorBkg: '#3b4252', actorTextColor: '#eceff4', signalColor: '#d8dee9', signalTextColor: '#d8dee9', labelBoxBkgColor: '#434c5e' }
        : { background: '#ffffff', primaryColor: '#e5ecf4', primaryTextColor: '#2e3440', primaryBorderColor: '#5e81ac', lineColor: '#4c6f99', secondaryColor: '#eef1f6', tertiaryColor: '#ffffff', noteBkgColor: '#fbf3dd', noteTextColor: '#2e3440', actorBkg: '#e5ecf4', actorTextColor: '#2e3440', signalColor: '#3b4252', signalTextColor: '#3b4252', labelBoxBkgColor: '#eef1f6' },
    })
    for (const b of blocks) { b.removeAttribute('data-processed'); b.textContent = b.dataset.src }
    await mermaid.run({ nodes: blocks })
  }
  await draw()
  new MutationObserver(draw).observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })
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
            'developers/self-development',
            'developers/llm-providers',
            'developers/superadmin-parity',
            'developers/deployments',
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

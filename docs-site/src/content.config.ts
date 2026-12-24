// The site has no content of its own: it reads the repository's docs/, the
// single place where wagudesk's documentation is written, as plain Markdown
// (no front matter). Each page's title is its file's first `# Heading`, its
// description the first paragraph after it; README.md files are a folder's
// index page.
import { readFileSync } from 'node:fs'
import { defineCollection } from 'astro:content'
import { glob } from 'astro/loaders'
import { docsSchema } from '@astrojs/starlight/schema'

function meta(filePath: string | undefined) {
  if (!filePath) return {}
  let text = ''
  try { text = readFileSync(new URL(filePath, new URL('../', import.meta.url)), 'utf8') } catch { return {} }
  const lines = text.split('\n')
  const at = lines.findIndex((l) => /^# /.test(l))
  const title = at === -1 ? filePath.split('/').pop()!.replace(/\.md$/, '') : lines[at].slice(2).trim()
  const para: string[] = []
  for (const l of lines.slice(at + 1)) {
    if (!l.trim()) { if (para.length) break; continue }
    if (/^[#|`>-]/.test(l)) { if (para.length) break; continue }
    para.push(l.trim())
  }
  const description = para.join(' ').replace(/[*`_\[\]]|\(([^)]*)\)/g, '').slice(0, 200)
  return { title, ...(description ? { description } : {}) }
}

// The home page's look (the text is docs/README.md).
const HOME = {
  template: 'splash',
  title: 'wagudesk',
  hero: {
    tagline: 'A team assistant that does the work (site, mail, accounting, DNS, code) and asks before anything leaves.',
    actions: [
      { text: 'User guide', link: '/user/', icon: 'right-arrow' },
      { text: 'Operations', link: '/operations/', variant: 'minimal' },
      { text: 'Developers', link: '/developers/', variant: 'minimal' },
    ],
  },
}

const base = glob({
  base: '../docs',
  // REPRISE.md and BACKLOG.md are working notes, not documentation.
  pattern: ['**/*.md', '!REPRISE.md', '!BACKLOG.md'],
  generateId: ({ entry }) => (entry.replace(/\.md$/, '').replace(/\/?README$/, '') || 'index').toLowerCase(),
})

const plainMarkdown = {
  name: 'docs-folder',
  load: (context: any) =>
    base.load({
      ...context,
      parseData: (props: any) =>
        context.parseData({ ...props, data: { ...meta(props.filePath), ...(props.id === 'index' ? HOME : {}), ...props.data } }),
    }),
}

export const collections = {
  docs: defineCollection({ loader: plainMarkdown, schema: docsSchema() }),
}

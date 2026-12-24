// The docs are plain Markdown written for GitHub; this plugin adapts them to
// the site at build time, without touching the files:
// - the file's own `# Title` is dropped (Starlight shows the page title);
// - links between docs (`deploy.md`, `../PROJECT.md#8-…`) point to the
//   pages (/<path without .md, lowercased>/, a folder's README is its index);
// - links to files outside docs/ (code) or to the unpublished working notes
//   keep their words but lose the link (nothing public to point to);
// - ```mermaid blocks become diagrams (rendered in the browser, see
//   astro.config.mjs).
import path from 'node:path'
import { visit, SKIP } from 'unist-util-visit'

const DOCS = path.resolve(import.meta.dirname, '../../docs')
const UNPUBLISHED = new Set(['REPRISE.md', 'BACKLOG.md'])

const slug = (p) => ('/' + p.replace(/\.md$/, '').replace(/(^|\/)README$/, '$1').toLowerCase() + '/').replace(/\/+/g, '/')
const escape = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

export default function mdLinks() {
  return (tree, file) => {
    const h1 = tree.children.findIndex((n) => n.type === 'heading' && n.depth === 1)
    if (h1 !== -1 && tree.children.slice(0, h1).every((n) => n.type !== 'heading')) tree.children.splice(h1, 1)

    const from = file.history?.[0] ? path.dirname(file.history[0]) : DOCS
    visit(tree, 'link', (node, index, parent) => {
      const url = node.url
      if (/^[a-z]+:|^#|^\//i.test(url)) return
      const [target, hash] = url.split('#')
      const rel = path.relative(DOCS, path.resolve(from, target))
      if (rel.startsWith('..') || UNPUBLISHED.has(rel)) {
        if (parent && index != null) parent.children.splice(index, 1, ...node.children)
        return [SKIP, index]
      }
      if (/\.md$/.test(rel)) node.url = slug(rel) + (hash ? '#' + hash : '')
    })

    visit(tree, 'code', (node, index, parent) => {
      if (node.lang !== 'mermaid' || !parent || index == null) return
      parent.children[index] = { type: 'html', value: `<pre class="mermaid not-content">${escape(node.value)}</pre>` }
    })
  }
}

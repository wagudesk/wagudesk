// The assistant's Markdown as HTML. The pipeline follows Hugging Face's
// chat-ui (Apache-2.0, src/lib/utils/marked.ts and parseIncompleteMarkdown.ts):
// remend closes what a stream leaves open (**bold, [links](…), fences) so it
// does not flash as raw text, marked renders (GFM), highlight.js colours
// code. Stricter than theirs: raw HTML is shown as text, links only http(s)
// and mailto, no remote images (privacy; the page's CSP), and DOMPurify
// goes over the result last.

import { Marked } from 'marked'
import remend from 'remend'
import DOMPurify from 'dompurify'
import hljs from 'highlight.js/lib/core'
import bash from 'highlight.js/lib/languages/bash'
import css from 'highlight.js/lib/languages/css'
import javascript from 'highlight.js/lib/languages/javascript'
import json from 'highlight.js/lib/languages/json'
import markdownLang from 'highlight.js/lib/languages/markdown'
import python from 'highlight.js/lib/languages/python'
import rust from 'highlight.js/lib/languages/rust'
import shell from 'highlight.js/lib/languages/shell'
import sql from 'highlight.js/lib/languages/sql'
import typescript from 'highlight.js/lib/languages/typescript'
import xml from 'highlight.js/lib/languages/xml'
import yaml from 'highlight.js/lib/languages/yaml'
import plaintext from 'highlight.js/lib/languages/plaintext'

for (const [name, lang] of Object.entries({ bash, css, javascript, json, markdown: markdownLang, python, rust, shell, sql, typescript, xml, yaml, plaintext })) hljs.registerLanguage(name, lang)
for (const [alias, name] of [['sh', 'bash'], ['js', 'javascript'], ['ts', 'typescript'], ['html', 'xml'], ['svg', 'xml'], ['yml', 'yaml'], ['md', 'markdown'], ['py', 'python'], ['rs', 'rust'], ['toml', 'yaml'], ['text', 'plaintext'], ['txt', 'plaintext']]) hljs.registerAliases(alias, { languageName: name })

const esc = (s) => String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/'/g, '&#39;')
const safeHref = (h) => (h && /^(https?:\/\/|mailto:)/i.test(h.trim()) ? h.trim() : null)

/** Large blocks are not coloured (the event loop), nor guessed when long. */
function highlight(text, lang) {
  if (text.length > 60000) return esc(text)
  if (lang && hljs.getLanguage(lang)) {
    try { return hljs.highlight(text, { language: lang, ignoreIllegals: true }).value } catch {}
  }
  if (text.length > 8000) return esc(text)
  return hljs.highlightAuto(text).value
}

const marked = new Marked({
  gfm: true,
  breaks: true,
  renderer: {
    // marked 12: positional arguments.
    link(href, title, text) {
      if (href === 'streamdown:incomplete-link') return `<a data-incomplete>${text}</a>`
      const h = safeHref(href)
      return h ? `<a href="${esc(h)}"${title ? ` title="${esc(title)}"` : ''} target="_blank" rel="noopener noreferrer">${text}</a>` : `<span>${text}</span>`
    },
    image(href, title, text) {
      const h = safeHref(href)
      return h ? `<a href="${esc(h)}" target="_blank" rel="noopener noreferrer">${esc(text || h)}</a>` : esc(text)
    },
    html(html) {
      return esc(html)
    },
    code(code, lang) {
      const l = (lang || '').trim().split(/\s/)[0]
      return `<div class="code"><div class="code-bar"><span>${esc(l)}</span><button type="button" class="copy" data-copy>Copier</button></div><pre><code class="hljs">${highlight(code.replace(/\n$/, ''), l)}</code></pre></div>`
    },
    table(header, body) {
      return `<div class="table"><table><thead>${header}</thead>${body ? `<tbody>${body}</tbody>` : ''}</table></div>`
    },
  },
})

/** HTML for `src`; `streaming`: the text is still coming (close what is open). */
export function markdown(src, streaming = false) {
  const text = streaming ? remend(src ?? '') : src ?? ''
  const html = marked.parse(text, { async: false })
  return DOMPurify.sanitize(html, { ADD_ATTR: ['target', 'data-copy', 'data-incomplete'], FORBID_TAGS: ['style', 'img', 'form', 'input'] })
}

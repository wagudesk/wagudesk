// CodeMirror in Nord (nordtheme.com), as the rest of the page (app.css) and
// the terminal (agent/vm-web/frame.js).
import { EditorView } from '@codemirror/view'
import { HighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { tags as t } from '@lezer/highlight'

const n = {
  bg: '#262b35', gutter: '#2b303b', line: '#2e3440', sel: 'rgba(136, 192, 208, 0.25)', fg: '#d8dee9', dim: '#616e88',
  frost0: '#8fbcbb', frost1: '#88c0d0', frost2: '#81a1c1', frost3: '#5e81ac',
  red: '#bf616a', orange: '#d08770', yellow: '#ebcb8b', green: '#a3be8c', purple: '#b48ead',
}

const view = EditorView.theme({
  '&': { color: n.fg, backgroundColor: n.bg },
  '.cm-content': { caretColor: n.fg },
  '.cm-cursor, .cm-dropCursor': { borderLeftColor: n.fg },
  '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection': { backgroundColor: n.sel },
  '.cm-activeLine': { backgroundColor: n.line },
  '.cm-gutters': { backgroundColor: n.gutter, color: n.dim, border: 'none' },
  '.cm-activeLineGutter': { backgroundColor: n.line, color: n.fg },
  '.cm-matchingBracket': { backgroundColor: 'rgba(136, 192, 208, 0.2)', outline: `1px solid ${n.frost1}` },
  '.cm-searchMatch': { backgroundColor: 'rgba(235, 203, 139, 0.25)' },
  '.cm-panels': { backgroundColor: n.gutter, color: n.fg },
  '.cm-tooltip': { backgroundColor: '#3b4252', color: n.fg, border: '1px solid #4c566a' },
  '.cm-foldPlaceholder': { backgroundColor: '#3b4252', color: n.fg, border: 'none' },
}, { dark: true })

const style = HighlightStyle.define([
  { tag: [t.keyword, t.operatorKeyword, t.modifier, t.controlKeyword], color: n.frost2 },
  { tag: [t.name, t.deleted, t.character, t.macroName], color: n.fg },
  { tag: [t.propertyName, t.attributeName], color: n.frost0 },
  { tag: [t.function(t.variableName), t.function(t.propertyName), t.labelName], color: n.frost1 },
  { tag: [t.typeName, t.className, t.namespace, t.tagName], color: n.frost0 },
  { tag: [t.number, t.bool, t.null, t.atom, t.changed, t.annotation, t.self], color: n.purple },
  { tag: [t.string, t.special(t.string), t.inserted], color: n.green },
  { tag: [t.regexp, t.escape, t.url], color: n.yellow },
  { tag: [t.operator, t.punctuation, t.separator, t.bracket], color: n.frost2 },
  { tag: [t.comment, t.meta], color: n.dim, fontStyle: 'italic' },
  { tag: t.heading, color: n.frost1, fontWeight: 'bold' },
  { tag: t.link, color: n.frost1, textDecoration: 'underline' },
  { tag: t.strong, fontWeight: 'bold' },
  { tag: t.emphasis, fontStyle: 'italic' },
  { tag: t.invalid, color: n.red },
])

export const nord = [view, syntaxHighlighting(style)]

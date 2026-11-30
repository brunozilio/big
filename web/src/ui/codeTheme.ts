import { HighlightStyle } from '@codemirror/language'
import { tags } from '@lezer/highlight'

export const color = (token: string) => `rgb(var(--${token}))`

const MONO = '"Geist Mono", "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, monospace'

export const palette = HighlightStyle.define([
  { tag: tags.heading1, fontWeight: '600', fontSize: '1.35em', color: color('text') },
  { tag: tags.heading2, fontWeight: '600', fontSize: '1.15em', color: color('text') },
  { tag: [tags.heading3, tags.heading4, tags.heading], fontWeight: '600', color: color('text') },
  { tag: tags.strong, fontWeight: '600' },
  { tag: tags.emphasis, fontStyle: 'italic' },
  { tag: tags.strikethrough, textDecoration: 'line-through', color: color('text-muted') },
  { tag: [tags.link, tags.url], color: color('info-fg') },
  { tag: tags.monospace, color: color('teal-fg'), fontFamily: MONO, fontSize: '0.9em' },
  { tag: [tags.processingInstruction, tags.meta, tags.contentSeparator], color: color('text-faint') },
  { tag: tags.quote, color: color('text-muted'), fontStyle: 'italic' },
  { tag: [tags.keyword, tags.modifier, tags.operatorKeyword], color: color('cat-2') },
  { tag: [tags.string, tags.special(tags.string), tags.regexp], color: color('teal-fg') },
  { tag: [tags.number, tags.bool, tags.null, tags.atom], color: color('warning-fg') },
  { tag: [tags.comment, tags.lineComment, tags.blockComment], color: color('text-faint'), fontStyle: 'italic' },
  { tag: [tags.function(tags.variableName), tags.function(tags.propertyName)], color: color('cat-1') },
  { tag: [tags.typeName, tags.className, tags.namespace], color: color('accent-fg') },
  { tag: [tags.propertyName, tags.definition(tags.propertyName)], color: color('text-2') },
  { tag: [tags.punctuation, tags.bracket, tags.operator], color: color('text-muted') },
])

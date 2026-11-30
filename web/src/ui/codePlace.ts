interface Frame {
  open: string
  call: string | null
  code: boolean
  key: string | null
  valued: boolean
  keys: { name: string; from: number; to: number }[]
  texts: string[]
  commas: number
  word: { name: string; from: number; to: number } | null
}

export interface Place {
  call: string | null
  props: string[]
  inside: '(' | '{' | '[' | null
  key: boolean
  argument: number
  first: string | null
  text: { from: number; to: number; closed: boolean } | null
  had: string[]
  missing: boolean
  importing: boolean
  off: boolean
}

interface Token {
  kind: 'word' | 'text' | 'mark' | 'skip' | 'other'
  from: number
  to: number
  closed: boolean
}

const WORD = /[A-Za-z_$][\w$]*/y
const NUMBER = /\d[\w.]*/y
const REGEX_AFTER = /[(,=:[!&|?{};+\-*<>]/
const CLOSERS: Record<string, string> = { '(': ')', '[': ']', '{': '}' }
const ENDS = new Set([')', ']', '}'])

function quoted(doc: string, from: number): Token {
  let at = from + 1
  while (at < doc.length && doc[at] !== doc[from] && (doc[from] === '`' || doc[at] !== '\n')) at += doc[at] === '\\' ? 2 : 1
  const closed = doc[at] === doc[from]
  return { kind: 'text', from, to: Math.min(doc.length, closed ? at + 1 : at), closed }
}

function upTo(doc: string, from: number, end: string, kind: Token['kind'], past: number): Token {
  const found = doc.indexOf(end, from + 1)
  return { kind, from, to: found < 0 ? doc.length : found + past, closed: found >= 0 }
}

function matched(pattern: RegExp, doc: string, from: number): number {
  pattern.lastIndex = from
  return pattern.exec(doc)?.[0].length ?? 0
}

function tokenAt(doc: string, from: number, before: string): Token {
  const char = doc[from]
  if (doc.startsWith('//', from)) return upTo(doc, from, '\n', 'skip', 0)
  if (doc.startsWith('/*', from)) return upTo(doc, from + 1, '*/', 'skip', 2)
  if (char === '"' || char === "'" || char === '`') return quoted(doc, from)
  if (char === '/' && (before === '' || REGEX_AFTER.test(before))) {
    const end = quoted(doc, from)
    if (end.closed) return { ...end, kind: 'other' }
  }
  if (doc.startsWith('=>', from)) return { kind: 'mark', from, to: from + 2, closed: true }
  const word = matched(WORD, doc, from)
  if (word > 0) return { kind: 'word', from, to: from + word, closed: true }
  const number = matched(NUMBER, doc, from)
  return { kind: number > 0 ? 'other' : 'mark', from, to: from + Math.max(1, number), closed: true }
}

const frame = (open: string, call: string | null, code: boolean): Frame => ({ open, call, code, key: null, valued: false, keys: [], texts: [], commas: 0, word: null })

class Reader {
  stack: Frame[] = [frame('', null, false)]
  before = ''
  words: string[] = []
  importing = false
  broke = false

  get top(): Frame {
    return this.stack[this.stack.length - 1]
  }

  take(doc: string, token: Token) {
    const text = doc.slice(token.from, token.to)
    if (token.kind === 'word') this.word(text, token)
    else if (token.kind === 'mark') this.mark(text)
    else this.value()
    if (token.kind === 'text') this.top.texts.push(text.slice(1, token.closed ? -1 : undefined))
    if (token.kind === 'text' && this.top.open === '') this.importing = false
    if (token.kind === 'text' || token.kind === 'other') this.words = []
    this.before = token.kind === 'word' || token.kind === 'text' || token.kind === 'other' ? 'a' : text
    this.broke = false
  }

  get fresh(): boolean {
    const { top } = this
    return top.open === '{' && !top.code && (top.key === null || (top.valued && this.broke && !/[=.+\-*/%&|?<>!]$/.test(this.before)))
  }

  private word(name: string, token: Token) {
    if (this.fresh && this.before !== '.') {
      this.named()
      this.top.word = { name, from: token.from, to: token.to }
    } else this.value()
    this.words = this.before === '.' ? [...this.words, name] : [name]
    if (this.top.open === '' && name === 'import') this.importing = true
    if (this.top.open === '' && ['export', 'const', 'function', 'let', 'type'].includes(name)) this.importing = false
  }

  private named() {
    const { top } = this
    if (top.word) top.keys.push(top.word)
    top.word = null
    top.key = null
    top.valued = false
  }

  private value() {
    if (this.top.key !== null) this.top.valued = true
  }

  private mark(text: string) {
    const { top } = this
    if (text in CLOSERS) return this.open(text)
    if (ENDS.has(text)) return this.close(text)
    if (text === ':' && top.open === '{' && top.word) {
      top.keys.push(top.word)
      top.key = top.word.name
      top.word = null
      top.valued = false
    } else if (text === ',') {
      this.named()
      top.commas += 1
    } else if (text === ';' && top.open === '') this.importing = false
  }

  private open(text: string) {
    const call = text === '(' && this.before === 'a' && this.words.length > 0 ? this.words.join('.') : null
    const code = text === '{' && (this.before === '=>' || this.before === ')')
    this.value()
    if (text === '(') this.importing = false
    this.stack.push(frame(text, call, code))
  }

  private close(text: string) {
    const at = this.stack.findLastIndex((one) => CLOSERS[one.open] === text)
    if (at > 0) this.stack.length = at
    this.words = []
  }
}

function keysAfter(doc: string, from: number, reader: Reader): void {
  const depth = reader.stack.length
  const { top } = reader
  for (let at = from; at < doc.length; ) {
    if (doc[at].trim() === '') {
      reader.broke ||= doc[at] === '\n'
      at += 1
      continue
    }
    const token = tokenAt(doc, at, reader.before)
    if (token.kind !== 'skip') reader.take(doc, token)
    at = token.to
    if (reader.stack.length < depth || reader.stack[depth - 1] !== top) return
  }
}

const named = (frames: Frame[]) => frames.filter((one) => one.open === '{' && one.key !== null).map((one) => one.key as string)

function placed(reader: Reader, text: Place['text'], off: boolean): Place {
  const { stack, top } = reader
  const at = stack.findLastIndex((one) => one.call !== null)
  const call = at < 0 ? null : stack[at]
  const within = at < 0 ? [] : stack.slice(at + 1)
  const fresh = reader.fresh && !text
  const props = named(within)
  if (fresh && top.key !== null) props.pop()
  return {
    call: call?.call ?? null,
    props,
    inside: top.open === '' ? null : (top.open as Place['inside']),
    key: fresh && call !== null,
    argument: call?.commas ?? 0,
    first: call?.texts[0] ?? null,
    text,
    had: [],
    missing: fresh ? (top.key !== null && top.valued) || (top.word !== null && reader.broke) : false,
    importing: reader.importing,
    off: off || within.some((one) => one.code) || reader.before === '.' || reader.before === '=>',
  }
}

export function placeAt(doc: string, pos: number): Place {
  const reader = new Reader()
  let at = 0
  while (at < pos) {
    if (doc[at].trim() === '') {
      reader.broke ||= doc[at] === '\n'
      at += 1
      continue
    }
    const token = tokenAt(doc, at, reader.before)
    const open = token.to > pos || (token.to === pos && !token.closed)
    if (token.kind === 'skip') {
      if (open || (token.to === pos && doc[at + 1] === '/')) return placed(reader, null, true)
    } else if (token.kind === 'text' && open) {
      const inside = { from: token.from + 1, to: token.closed ? token.to - 1 : pos, closed: token.closed }
      const found = placed(reader, doc[token.from] === '`' ? null : inside, doc[token.from] === '`')
      found.had = [...reader.top.texts]
      return found
    } else if (token.kind === 'word' && token.to >= pos) break
    else reader.take(doc, token)
    at = token.to
  }
  const found = placed(reader, null, false)
  const { top } = reader
  if (reader.fresh || top.open === '[') {
    keysAfter(doc, at, reader)
    if (top.word) top.keys.push(top.word)
    found.had = top.open === '[' ? top.texts : top.keys.filter((one) => at >= pos || one.from !== at).map((one) => one.name)
  }
  return found
}

import { acceptCompletion, autocompletion, type Completion, type CompletionContext, type CompletionResult, snippet, startCompletion } from '@codemirror/autocomplete'
import { javascriptLanguage } from '@codemirror/lang-javascript'
import { ensureSyntaxTree, syntaxTree } from '@codemirror/language'
import { type ChangeSet, type EditorState, type Extension, Prec } from '@codemirror/state'
import { EditorView, hoverTooltip, keymap } from '@codemirror/view'
import { highlightCode } from '@lezer/highlight'
import { type Place, placeAt } from './codePlace'
import { color, palette } from './codeTheme'

type SyntaxNode = ReturnType<ReturnType<typeof syntaxTree>['resolveInner']>

export interface CodeHintValue {
  value: string
  info?: string
  example?: string
  more?: CodeHintField
}

export interface CodeHintField {
  name: string
  type?: string
  info?: string
  example?: string
  values?: CodeHintValue[]
  fields?: CodeHintField[]
}

export interface CodeHint extends CodeHintField {
  from?: string
  within?: string
}

const PARSE_MS = 500

const treeOf = (state: EditorState) => ensureSyntaxTree(state, state.doc.length, PARSE_MS) ?? syntaxTree(state)

const textOf = (state: EditorState, node: SyntaxNode) => state.sliceDoc(node.from, node.to)

const callAt = (hints: CodeHint[], place: Place): CodeHint | undefined => hints.find((hint) => hint.name === place.call)

function holderAt(hints: CodeHint[], place: Place): CodeHintField | undefined {
  const call = callAt(hints, place)
  return place.argument === 0 ? call : call?.values?.find((one) => one.value === place.first)?.more
}

function fieldAt(hints: CodeHint[], place: Place): CodeHintField | undefined {
  return place.props.reduce<CodeHintField | undefined>((found, name) => found?.fields?.find((field) => field.name === name), holderAt(hints, place))
}

const valuesAt = (hints: CodeHint[], place: Place): CodeHintValue[] => (place.argument > 0 && place.props.length === 0 ? [] : (fieldAt(hints, place)?.values ?? []))

function imported(state: EditorState) {
  const names = new Set<string>()
  const lists: { from: string; end: number; named: boolean }[] = []
  let last = 0
  treeOf(state).cursor().iterate((ref) => {
    if (ref.name !== 'ImportDeclaration') return
    const node = ref.node
    const group = node.getChild('ImportGroup')
    const source = node.getChild('String')
    for (const one of group?.getChildren('VariableDefinition') ?? []) names.add(textOf(state, one))
    if (group && source) lists.push({ from: textOf(state, source).slice(1, -1), end: group.to - 1, named: group.getChildren('VariableDefinition').length > 0 })
    last = node.to
  })
  return { names, lists, last }
}

export function importChange(state: EditorState, hint: CodeHint): { from: number; insert: string } | null {
  if (!hint.from) return null
  const { names, lists, last } = imported(state)
  if (names.has(hint.name)) return null
  const list = lists.find((one) => one.from === hint.from)
  if (!list) return { from: last, insert: last === 0 ? `import { ${hint.name} } from "${hint.from}";\n` : `\nimport { ${hint.name} } from "${hint.from}";` }
  const spaced = state.sliceDoc(list.end - 1, list.end) === ' ' ? list.end - 1 : list.end
  return { from: spaced, insert: list.named ? `, ${hint.name}` : ` ${hint.name}` }
}

interface Around {
  before: string
  after: string
}

type Shape = { text: string; asks: boolean }

const opens = (field: CodeHintField) => !!field.values?.length || !!field.fields?.length

function bodyOf(hints: CodeHint[], field: CodeHintField): Shape {
  const holds = hints.some((hint) => hint.within === field.name)
  const type = field.type ?? ''
  if (type.includes('[]')) return { text: field.values?.length ? '["${}"]' : '[${}]', asks: holds || opens(field) }
  if (field.fields) return { text: '{ ${} }', asks: true }
  if (type.startsWith('string')) return { text: '"${}"', asks: opens(field) }
  return { text: '${}', asks: opens(field) || type === 'boolean' }
}

function callShape(hint: CodeHint): Shape {
  if (hint.values?.length) return { text: `${hint.name}("\${}")`, asks: true }
  if (hint.fields?.length) return { text: `${hint.name}({ \${} })`, asks: true }
  return { text: `${hint.name}(\${})`, asks: false }
}

function inserted(shape: Shape, around: Around, change?: (state: EditorState) => { from: number; insert: string } | null): Completion['apply'] {
  return (view, completion, from, to) => {
    const extra = change?.(view.state)
    const end = shape.text.includes('${}') ? '' : '${}'
    snippet(`${around.before}${shape.text}${around.after}${end}`)(view, completion, from, to)
    if (extra) view.dispatch({ changes: extra })
    if (shape.asks) startCompletion(view)
  }
}

function callOption(hint: CodeHint, around: Around): Completion {
  return { label: hint.name, type: 'function', detail: hint.from, info: panelOf(hint), apply: inserted(callShape(hint), around, (state) => importChange(state, hint)) }
}

function keyOption(hints: CodeHint[], field: CodeHintField, around: Around, named: boolean): Completion {
  const body = bodyOf(hints, field)
  const shape = named ? { text: field.name, asks: false } : { text: `${field.name}: ${body.text}`, asks: body.asks }
  return { label: field.name, type: 'property', detail: field.type, info: panelOf(field), apply: inserted(shape, around) }
}

function valueOption(value: CodeHintValue, around: Around): Completion {
  return { label: value.value, type: 'enum', detail: value.info, info: value.example ? panelOf({ name: value.value, example: value.example }) : undefined, apply: inserted({ text: escaped(value.value), asks: false }, around) }
}

const escaped = (text: string) => text.replace(/[{}]/g, '\\$&')

const quoting = (around: Around): Around => ({ before: `${around.before}"`, after: `"${around.after}` })

function aroundOf(doc: string, to: number, place: Place): Around {
  const next = /^\s*(\S?)/.exec(doc.slice(to))?.[1] ?? ''
  const listed = place.key || place.inside === '['
  return { before: '', after: listed && next !== '' && !',}]):'.includes(next) ? ',' : '' }
}

function reaching(option: Completion, beyond: number): Completion {
  const { apply } = option
  return typeof apply === 'function' && beyond > 0 ? { ...option, apply: (view, completion, from, to) => apply(view, completion, from, to + beyond) } : option
}

function textOptions(hints: CodeHint[], place: Place, doc: string, pos: number): CompletionResult | null {
  if (!place.text) return null
  if (place.importing) {
    const sources = [...new Set(hints.map((hint) => hint.from).filter((from) => from !== undefined))]
    return { from: place.text.from, options: sources.map((from) => ({ label: from, type: 'namespace' })) }
  }
  const { text } = place
  const values = valuesAt(hints, place).filter((one) => place.inside !== '[' || one.value === doc.slice(text.from, text.to) || !place.had.includes(one.value))
  const around = { before: '', after: '"' }
  return values.length > 0 ? { from: text.from, options: values.map((one) => reaching(valueOption(one, around), text.closed ? text.to + 1 - pos : text.to - pos)) } : null
}

function valueOptions(hints: CodeHint[], place: Place, around: Around): Completion[] {
  const field = fieldAt(hints, place)
  const inner = place.props[place.props.length - 1]
  const listing = place.inside !== '[' && field?.type?.includes('[]')
  const wrap = listing ? { before: `${around.before}[`, after: `]${around.after}` } : around
  const calls = hints.filter((hint) => hint.within === inner).map((hint) => callOption(hint, wrap))
  const values = valuesAt(hints, place).filter((one) => !place.had.includes(one.value)).map((one) => valueOption(one, quoting(wrap)))
  const flags = field?.type === 'boolean' ? ['true', 'false'].map((label): Completion => ({ label, type: 'keyword', apply: inserted({ text: label, asks: false }, around) })) : []
  const object: Completion[] = field?.fields && place.inside === '{' ? field.fields.map((one) => keyOption(hints, one, { before: `${around.before}{ `, after: ` }${around.after}` }, false)) : []
  return [...calls, ...values, ...flags, ...object]
}

function argumentOptions(hints: CodeHint[], place: Place, around: Around): Completion[] {
  const fields = holderAt(hints, place)?.fields ?? []
  const values = place.argument === 0 ? (callAt(hints, place)?.values ?? []) : []
  return [...values.map((one) => valueOption(one, quoting(around))), ...fields.map((one) => keyOption(hints, one, { before: `${around.before}{ `, after: ` }${around.after}` }, false))]
}

function codeOptions(hints: CodeHint[], place: Place, doc: string, to: number): Completion[] {
  const around = aroundOf(doc, to, place)
  if (place.importing) {
    const from = /^[^;"'\n]*\bfrom\s+["']([^"']*)["']/.exec(doc.slice(to).replace(/^[^}]*\}/, '}'))?.[1]
    return hints.filter((hint) => place.inside === '{' && hint.from === from).map((hint) => ({ label: hint.name, type: 'function', info: panelOf(hint) }))
  }
  if (!callAt(hints, place)) return place.call === null && place.inside === null ? hints.filter((hint) => !hint.within).map((hint) => callOption(hint, around)) : []
  if (place.key) {
    const named = /^\s*:/.test(doc.slice(to))
    const fields = place.props.length === 0 ? holderAt(hints, place)?.fields : fieldAt(hints, place)?.fields
    return (fields ?? []).filter((one) => !place.had.includes(one.name)).map((one) => keyOption(hints, one, around, named))
  }
  if (place.props.length > 0) return valueOptions(hints, place, around)
  return place.inside === '(' ? argumentOptions(hints, place, around) : []
}

export function completionsAt(hints: CodeHint[], context: CompletionContext): CompletionResult | null {
  const doc = context.state.doc.toString()
  const { pos } = context
  const place = placeAt(doc, pos)
  if (place.off) return null
  if (place.text) return textOptions(hints, place, doc, pos)
  const word = context.matchBefore(/[A-Za-z_$][\w$]*/)
  if (!word && !context.explicit && !/[{[(:,]\s*$/.test(doc.slice(Math.max(0, pos - 24), pos))) return null
  if (!word && !context.explicit && place.call === null) return null
  const to = word ? pos + (/^[\w$]*/.exec(doc.slice(pos))?.[0].length ?? 0) : pos
  const options = codeOptions(hints, place, doc, to)
  if (options.length === 0) return null
  const from = word?.from ?? pos
  const reached = options.map((one) => reaching(one, to - pos))
  return { from, options: place.key && place.missing ? reached.map((one) => ({ ...one, apply: separated(one.apply, doc, from) })) : reached }
}

function separated(apply: Completion['apply'], doc: string, from: number): Completion['apply'] {
  const end = doc.slice(0, from).trimEnd().length
  return (view, completion, start, to) => {
    if (typeof apply !== 'function') return
    view.dispatch({ changes: { from: end, insert: ',' } })
    apply(view, completion, start + 1, to + 1)
  }
}

interface Listed {
  name: string
  type?: string
  info?: string
}

export interface Explained {
  from: number
  to: number
  title: string
  type?: string
  info?: string
  example?: string
  list?: Listed[]
}

export function explainedAt(hints: CodeHint[], state: EditorState, pos: number, side: -1 | 1): Explained | null {
  const node = treeOf(state).resolveInner(pos, side)
  const name = textOf(state, node)
  const listed = (found: CodeHintField): Listed[] => [
    ...(found.fields ?? []),
    ...hints.filter((hint) => hint.within === found.name),
    ...(found.values ?? []).map(({ value, info }) => ({ name: value, info })),
  ]
  const at = (found: CodeHintField | undefined): Explained | null => {
    if (!found) return null
    const list = listed(found)
    return found.info || found.type || found.example || list.length > 0 ? { from: node.from, to: node.to, title: found.name, type: found.type, info: found.info, example: found.example, list } : null
  }
  if (node.name === 'VariableName' || node.name === 'VariableDefinition') return at(hints.find((hint) => hint.name === name))
  const doc = state.doc.toString()
  if (node.name === 'PropertyDefinition') {
    const place = placeAt(doc, node.from)
    return place.off ? null : at(fieldAt(hints, place)?.fields?.find((field) => field.name === name))
  }
  if (node.name !== 'String') return null
  const value = valuesAt(hints, placeAt(doc, node.from + 1)).find((one) => one.value === name.slice(1, -1))
  return value?.info || value?.example ? { from: node.from, to: node.to, title: value.value, info: value.info, example: value.example } : null
}

function add(parent: HTMLElement, cls: string, text: string): HTMLElement {
  const el = document.createElement('div')
  el.className = cls
  el.textContent = text
  parent.append(el)
  return el
}

const grammar = javascriptLanguage.parser.configure({ dialect: 'ts' })

function sample(parent: HTMLElement, code: string) {
  const el = document.createElement('pre')
  el.className = 'cm-hint-example'
  const put = (text: string, cls: string) => {
    const span = document.createElement('span')
    if (cls) span.className = cls
    span.textContent = text
    el.append(span)
  }
  highlightCode(code, grammar.parse(code), { style: (tags) => palette.style(tags) }, put, () => el.append('\n'))
  parent.append(el)
}

function drawn(found: Omit<Explained, 'from' | 'to'>): HTMLElement {
  const dom = document.createElement('div')
  dom.className = 'cm-hint'
  add(dom, 'cm-hint-title', found.type ? `${found.title}: ${found.type}` : found.title)
  if (found.info) add(dom, 'cm-hint-info', found.info)
  if (found.example) sample(dom, found.example)
  if (found.list?.length) {
    const list = add(dom, 'cm-hint-list', '')
    for (const one of found.list) {
      const row = add(list, 'cm-hint-row', '')
      add(row, 'cm-hint-name', one.type ? `${one.name}: ${one.type}` : one.name)
      if (one.info) add(row, 'cm-hint-info', one.info)
    }
  }
  return dom
}

function panelOf(field: CodeHintField): Completion['info'] {
  if (!field.info && !field.example) return undefined
  return () => drawn({ title: field.name, type: field.type, info: field.info, example: field.example })
}

const look = EditorView.theme({
  '.cm-tooltip': { backgroundColor: color('surface'), color: color('text'), border: `1px solid ${color('border')}`, borderRadius: '10px', overflow: 'hidden', boxShadow: '0 8px 24px rgb(0 0 0 / 0.18)' },
  '.cm-tooltip.cm-tooltip-autocomplete': { overflow: 'visible' },
  '.cm-tooltip.cm-tooltip-autocomplete > ul': { fontFamily: 'inherit', maxHeight: '260px', padding: '4px' },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li': { padding: '5px 10px', borderRadius: '6px', lineHeight: '1.4' },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]': { backgroundColor: color('hover'), color: color('text') },
  '.cm-completionDetail': { color: color('text-muted'), fontStyle: 'normal', marginLeft: '12px' },
  '.cm-completionMatchedText': { textDecoration: 'none', color: color('info-fg') },
  '.cm-completionIcon': { opacity: '0.5' },
  '.cm-tooltip.cm-completionInfo': { padding: '0', maxWidth: '460px', fontFamily: 'Inter, ui-sans-serif, system-ui, sans-serif' },
  '.cm-hint': { padding: '8px 12px', maxWidth: '520px', fontSize: '12.5px', lineHeight: '1.5' },
  '.cm-hint-title': { fontFamily: '"Geist Mono", ui-monospace, Menlo, monospace', color: color('text') },
  '.cm-hint-info': { color: color('text-muted'), marginTop: '2px' },
  '.cm-hint-example': { margin: '8px 0 0', padding: '8px 10px', borderRadius: '6px', backgroundColor: color('inset'), fontFamily: '"Geist Mono", ui-monospace, Menlo, monospace', fontSize: '12px', lineHeight: '1.55', whiteSpace: 'pre-wrap', overflowWrap: 'anywhere' },
  '.cm-hint-list': { display: 'flex', flexDirection: 'column', gap: '6px', marginTop: '8px', paddingTop: '8px', borderTop: `1px solid ${color('border')}`, maxHeight: '280px', overflowY: 'auto' },
  '.cm-hint-name': { fontFamily: '"Geist Mono", ui-monospace, Menlo, monospace', fontSize: '12px', color: color('text-2') },
  '.cm-hint-row .cm-hint-info': { marginTop: '0' },
})

const opensOn = (hints: CodeHint[], view: EditorView) => {
  const place = placeAt(view.state.doc.toString(), view.state.selection.main.head)
  return !place.text && !place.off && (place.key || place.props.length > 0) && !!callAt(hints, place)
}

const onNewLine = (hints: () => CodeHint[]) =>
  EditorView.updateListener.of(({ docChanged, transactions, view }) => {
    if (!docChanged || !transactions.some((one) => one.isUserEvent('input') && brokeLine(one.changes))) return
    setTimeout(() => {
      if (view.dom.isConnected && view.hasFocus && opensOn(hints(), view)) startCompletion(view)
    })
  })

function brokeLine(changes: ChangeSet): boolean {
  let broke = false
  changes.iterChanges((_fromA, _toA, _fromB, _toB, inserted) => {
    broke ||= inserted.lines > 1 && inserted.toString().trim() === ''
  })
  return broke
}

export function codeHints(hints: () => CodeHint[]): Extension {
  return [
    look,
    onNewLine(hints),
    Prec.highest(keymap.of([{ key: 'Tab', run: acceptCompletion }])),
    autocompletion({ compareCompletions: () => 0, override: [(context) => (hints().length > 0 ? completionsAt(hints(), context) : null)] }),
    hoverTooltip((view, pos, side) => {
      const found = explainedAt(hints(), view.state, pos, side)
      return found && { pos: found.from, end: found.to, above: true, create: () => ({ dom: drawn(found) }) }
    }),
  ]
}

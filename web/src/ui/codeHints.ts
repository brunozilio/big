import { autocompletion, type Completion, type CompletionContext, type CompletionResult, snippet, startCompletion } from '@codemirror/autocomplete'
import { ensureSyntaxTree, syntaxTree } from '@codemirror/language'
import type { ChangeSet, EditorState, Extension } from '@codemirror/state'
import { EditorView, hoverTooltip } from '@codemirror/view'

type SyntaxNode = ReturnType<ReturnType<typeof syntaxTree>['resolveInner']>

export interface CodeHintValue {
  value: string
  info?: string
}

export interface CodeHintField {
  name: string
  type?: string
  info?: string
  values?: CodeHintValue[]
  fields?: CodeHintField[]
}

export interface CodeHint extends CodeHintField {
  from?: string
  within?: string
}

interface Place {
  call: string | null
  props: string[]
  direct: boolean
  key: boolean
  text: { from: number; to: number } | null
}

const PARSE_MS = 500

const treeOf = (state: EditorState) => ensureSyntaxTree(state, state.doc.length, PARSE_MS) ?? syntaxTree(state)

const textOf = (state: EditorState, node: SyntaxNode) => state.sliceDoc(node.from, node.to)

function insideOf(state: EditorState, node: SyntaxNode): { from: number; to: number } {
  const closed = node.to - node.from > 1 && textOf(state, node).endsWith(state.sliceDoc(node.from, node.from + 1))
  return { from: node.from + 1, to: closed ? node.to - 1 : node.to }
}

export function placeAt(state: EditorState, pos: number, side: -1 | 1 = -1): Place {
  const start = treeOf(state).resolveInner(pos, side)
  const place: Place = { call: null, props: [], direct: true, key: false, text: start.name === 'String' ? insideOf(state, start) : null }
  for (let node: SyntaxNode | null = start; node; node = node.parent) {
    if (node.name === 'Property') {
      const key = node.getChild('PropertyDefinition')
      const colon = node.getChild(':')
      if (key && colon && pos > colon.from) place.props.unshift(textOf(state, key))
    }
    if (node.name === 'ObjectExpression') {
      if (place.props.length === 0 && place.direct && !place.text) place.key = true
      place.direct = false
    }
    if (node.name === 'CallExpression' && node.firstChild && pos > node.firstChild.to) {
      place.call = textOf(state, node.firstChild)
      return place
    }
  }
  return place
}

function fieldAt(hints: CodeHint[], place: Place): CodeHintField | null {
  const call = hints.find((hint) => hint.name === place.call)
  return place.props.reduce<CodeHintField | null>((found, name) => found?.fields?.find((field) => field.name === name) ?? null, call ?? null)
}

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

function callOption(hint: CodeHint): Completion {
  return {
    label: hint.name,
    type: 'function',
    detail: hint.from,
    info: hint.info,
    apply: (view, completion, from, to) => {
      const change = importChange(view.state, hint)
      snippet(`${hint.name}(\${})`)(view, completion, from, to)
      if (change) view.dispatch({ changes: change })
    },
  }
}

function keyOption(field: CodeHintField): Completion {
  return {
    label: field.name,
    type: 'property',
    detail: field.type,
    info: field.info,
    apply: (view, completion, from, to) => {
      const quoted = field.type?.startsWith('string') && !field.type.startsWith('string[]')
      const body = field.fields ? '{ ${} }' : field.type?.includes('[]') ? '[${}]' : quoted ? '"${}"' : '${}'
      snippet(`${field.name}: ${body}`)(view, completion, from, to)
      if (field.values?.length || field.fields?.length || field.name === 'steps' || field.name === 'triggers') startCompletion(view)
    },
  }
}

const valueOption = (quoted: boolean) => (value: CodeHintValue): Completion => ({ label: value.value, type: 'enum', detail: value.info, apply: quoted ? value.value : JSON.stringify(value.value) })

function keysAround(state: EditorState, pos: number): Set<string> {
  const names = new Set<string>()
  let node: SyntaxNode | null = treeOf(state).resolveInner(pos, -1)
  while (node && node.name !== 'ObjectExpression') node = node.parent
  for (const property of node?.getChildren('Property') ?? []) {
    const key = property.getChild('PropertyDefinition')
    if (key && (pos < key.from || pos > key.to)) names.add(textOf(state, key))
  }
  return names
}

export function completionsAt(hints: CodeHint[], context: CompletionContext): CompletionResult | null {
  const { state, pos } = context
  const place = placeAt(state, pos)
  const call = hints.find((hint) => hint.name === place.call)
  if (place.text) {
    const values = place.direct && place.props.length === 0 ? call?.values : fieldAt(hints, place)?.values
    return values?.length ? { from: place.text.from, to: place.text.to, options: values.map(valueOption(true)) } : null
  }
  const word = context.matchBefore(/[A-Za-z_]\w*/)
  const from = word?.from ?? pos
  if (!word && !context.explicit && !/[{[(:,]\s*$/.test(state.sliceDoc(Math.max(0, pos - 24), pos))) return null
  const field = fieldAt(hints, place)
  if (place.key) {
    const had = keysAround(state, pos)
    const options = (field?.fields ?? []).filter((one) => !had.has(one.name)).map(keyOption)
    return options.length > 0 ? { from, options } : null
  }
  if (place.props.length > 0) {
    const inner = place.props[place.props.length - 1]
    const calls = hints.filter((hint) => hint.within === inner).map(callOption)
    const options = [...calls, ...(field?.values ?? []).map(valueOption(false))]
    return options.length > 0 ? { from, options } : null
  }
  if (call) return call.values?.length ? { from, options: call.values.map(valueOption(false)) } : null
  if (!word && !context.explicit) return null
  return hints.length > 0 ? { from, options: hints.map(callOption) } : null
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
  const at = (found: CodeHintField | null | undefined): Explained | null => {
    if (!found) return null
    const list = listed(found)
    return found.info || found.type || list.length > 0 ? { from: node.from, to: node.to, title: found.name, type: found.type, info: found.info, list } : null
  }
  if (node.name === 'VariableName' || node.name === 'VariableDefinition') return at(hints.find((hint) => hint.name === name))
  if (node.name === 'PropertyDefinition') return at(fieldAt(hints, placeAt(state, pos, side))?.fields?.find((field) => field.name === name))
  if (node.name !== 'String') return null
  const place = placeAt(state, pos, side)
  const values = place.direct && place.props.length === 0 ? hints.find((hint) => hint.name === place.call)?.values : fieldAt(hints, place)?.values
  const value = values?.find((one) => one.value === name.slice(1, -1))
  return value?.info ? { from: node.from, to: node.to, title: value.value, info: value.info } : null
}

function drawn(found: Explained): HTMLElement {
  const dom = document.createElement('div')
  dom.className = 'cm-hint'
  const add = (cls: string, text: string, parent: HTMLElement = dom) => {
    const el = document.createElement('div')
    el.className = cls
    el.textContent = text
    parent.append(el)
    return el
  }
  add('cm-hint-title', found.type ? `${found.title}: ${found.type}` : found.title)
  if (found.info) add('cm-hint-info', found.info)
  if (found.list?.length) {
    const list = add('cm-hint-list', '')
    for (const one of found.list) {
      const row = add('cm-hint-row', '', list)
      add('cm-hint-name', one.type ? `${one.name}: ${one.type}` : one.name, row)
      if (one.info) add('cm-hint-info', one.info, row)
    }
  }
  return dom
}

const color = (token: string) => `rgb(var(--${token}))`

const look = EditorView.theme({
  '.cm-tooltip': { backgroundColor: color('surface'), color: color('text'), border: `1px solid ${color('border')}`, borderRadius: '10px', overflow: 'hidden', boxShadow: '0 8px 24px rgb(0 0 0 / 0.18)' },
  '.cm-tooltip.cm-tooltip-autocomplete > ul': { fontFamily: 'inherit', maxHeight: '260px', padding: '4px' },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li': { padding: '5px 10px', borderRadius: '6px', lineHeight: '1.4' },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]': { backgroundColor: color('hover'), color: color('text') },
  '.cm-completionDetail': { color: color('text-muted'), fontStyle: 'normal', marginLeft: '12px' },
  '.cm-completionMatchedText': { textDecoration: 'none', color: color('info-fg') },
  '.cm-completionIcon': { opacity: '0.5' },
  '.cm-tooltip.cm-completionInfo': { padding: '8px 12px', maxWidth: '320px', fontFamily: 'Inter, ui-sans-serif, system-ui, sans-serif' },
  '.cm-hint': { padding: '8px 12px', maxWidth: '460px', fontSize: '12.5px', lineHeight: '1.5' },
  '.cm-hint-title': { fontFamily: '"Geist Mono", ui-monospace, Menlo, monospace', color: color('text') },
  '.cm-hint-info': { color: color('text-muted'), marginTop: '2px' },
  '.cm-hint-list': { display: 'flex', flexDirection: 'column', gap: '6px', marginTop: '8px', paddingTop: '8px', borderTop: `1px solid ${color('border')}`, maxHeight: '280px', overflowY: 'auto' },
  '.cm-hint-name': { fontFamily: '"Geist Mono", ui-monospace, Menlo, monospace', fontSize: '12px', color: color('text-2') },
  '.cm-hint-row .cm-hint-info': { marginTop: '0' },
})

const opensOn = (hints: CodeHint[], view: EditorView) => {
  const place = placeAt(view.state, view.state.selection.main.head)
  return !place.text && (place.key || place.props.length > 0) && hints.some((hint) => hint.name === place.call)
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
    autocompletion({ override: [(context) => (hints().length > 0 ? completionsAt(hints(), context) : null)] }),
    hoverTooltip((view, pos, side) => {
      const found = explainedAt(hints(), view.state, pos, side)
      return found && { pos: found.from, end: found.to, above: true, create: () => ({ dom: drawn(found) }) }
    }),
  ]
}

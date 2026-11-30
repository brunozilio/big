import { afterEach, describe, expect, test } from 'bun:test'
import { CompletionContext, currentCompletions } from '@codemirror/autocomplete'
import { javascript } from '@codemirror/lang-javascript'
import { ensureSyntaxTree, syntaxTree } from '@codemirror/language'
import { EditorState } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import type { LibraryAsk } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { mockLibrary } from '../src/api/mock/library'
import { setItems } from '../src/api/store'
import { LibraryView } from '../src/screens/settings/Library'
import { draftOf, mentioned, withMentions } from '../src/screens/settings/libraryData'
import { codeHints, completionsAt, explainedAt, importChange } from '../src/ui/codeHints'
import { TooltipProvider } from '../src/ui/overlay'

afterEach(() => {
  cleanup()
  setApi(null)
  localStorage.clear()
  document.body.innerHTML = ''
})

const show = (at: string) => render(<MemoryRouter initialEntries={[at]}><TooltipProvider><LibraryView /></TooltipProvider></MemoryRouter>)

const opened = async (name: string) => within(await within(document.body).findByRole('dialog', { name }))

function serve() {
  const asks: LibraryAsk[] = []
  const api = mockApi({ delayMs: 0 })
  const { assistLibrary } = api
  setApi({ ...api, assistLibrary: (path, draft, messages, ask) => (asks.push(ask ?? {}), assistLibrary(path, draft, messages, ask)) })
  return { asks, api }
}

describe('editor de agentes', () => {
  test('a busca diz só o que faz, o ícone vem antes do nome e o chat fica sempre aberto', async () => {
    serve()
    localStorage.setItem('library.chat', 'closed')
    const view = show('/settings/library?item=agents/editor.ts')
    const panel = await opened('Editor')
    expect((view.container.querySelector('input') as HTMLInputElement).placeholder).toBe('Pesquisar')
    expect(panel.getByRole('region', { name: 'Assistente' })).toBeTruthy()
    const icon = panel.getByRole('combobox', { name: 'Ícone' })
    expect(icon.querySelector('svg path')?.getAttribute('fill')).toBe('#e94b9b')
    expect(icon.compareDocumentPosition(panel.getByRole('textbox', { name: 'Nome' })) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    fireEvent.click(panel.getByRole('radio', { name: '#3b82f6' }))
    expect(panel.getByRole('combobox', { name: 'Ícone' }).querySelector('svg path')?.getAttribute('fill')).toBe('#3b82f6')
  })

  test('as ferramentas dos conectores entram na lista e cada nome pode ser copiado', async () => {
    serve()
    const copied: string[] = []
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (text: string) => void copied.push(text) } })
    show('/settings/library?item=agents/editor.ts')
    const panel = await opened('Editor')
    fireEvent.click(panel.getByRole('combobox', { name: 'Ferramentas' }))
    const list = within(await within(document.body).findByRole('listbox', { name: 'Ferramentas' }))
    expect(list.getByText('create_page')).toBeTruthy()
    fireEvent.click(list.getByRole('button', { name: 'Copiar mcp__notes__create_page' }))
    expect(copied).toEqual(['mcp__notes__create_page'])
    expect(panel.getByRole('button', { name: /Salvar/ })).toHaveProperty('disabled', true)
  })

  test('criar uma skill pelo campo já a escolhe', async () => {
    serve()
    show('/settings/library?item=agents/editor.ts')
    const panel = await opened('Editor')
    fireEvent.click(panel.getByRole('combobox', { name: 'Skills' }))
    fireEvent.click(await within(document.body).findByRole('option', { name: 'Criar skill' }))
    const name = within(await within(document.body).findByRole('dialog', { name: 'Criar skill' })).getByRole('textbox', { name: 'Nome' })
    fireEvent.change(name, { target: { value: 'Ler código' } })
    fireEvent.submit(name)
    await waitFor(() => expect(panel.getByRole('combobox', { name: 'Skills' }).textContent).toContain('ler-c-digo'))
  })

  test('um agente que se declara observador aparece nos observadores dos outros', () => {
    const library = mockLibrary()
    library.save('agents/reviewer.ts', { values: { invocation: ['observer'] }, body: null })
    const field = library.shown('agents/editor.ts').fields?.find((one) => one.key === 'observer')
    expect(field?.options).toEqual(['observer', 'reviewer'])
  })

  test('citar no prompt escolhe a ferramenta, sem confundir palavra comum com ferramenta', () => {
    const names = ['Read', 'WebFetch', 'mcp__notes__create_page', 'proofread']
    expect(mentioned(names, 'Read the code before changing.')).toEqual([])
    expect(mentioned(names, 'Use `Read`, WebFetch and mcp__notes__create_page, then /proofread')).toEqual(names)
    expect(mentioned(names, 'mcp__notes__create_pages')).toEqual([])
    const item = mockLibrary().shown('agents/editor.ts')
    const before = { ...draftOf(item), body: 'a' }
    const next = withMentions(item.fields ?? [], before, { ...before, body: 'a `Bash` mcp__notes__create_page `verify`' }, { tools: ['mcp__notes__create_page'] })
    expect(next.values.tools).toEqual(['Read', 'Grep', 'Glob', 'Bash', 'mcp__notes__create_page'])
    const unpicked = { ...next, values: { ...next.values, tools: ['Read'] } }
    expect(withMentions(item.fields ?? [], unpicked, { ...unpicked, body: `${unpicked.body} b` }, {}).values.tools).toEqual(['Read'])
  })
})

describe('contexto no chat', () => {
  test('um item do sistema e um arquivo vão com o pedido e seguem na conversa', async () => {
    const { asks, api } = serve()
    const [item] = await api.items()
    setItems(() => [item])
    show('/settings/library?item=agents/editor.ts')
    const panel = await opened('Editor')
    const chat = within(panel.getByRole('region', { name: 'Assistente' }))
    const file = new File(['x'], 'nota.md', { type: 'text/markdown' })
    fireEvent.change(panel.getByRole('region', { name: 'Assistente' }).querySelector('input[type=file]') as HTMLInputElement, { target: { files: [file] } })
    await chat.findByRole('button', { name: /nota.md/ })
    fireEvent.keyDown(chat.getByRole('button', { name: 'Adicionar' }), { key: 'Enter' })
    fireEvent.click(await within(document.body).findByRole('menuitem', { name: 'Referenciar item' }))
    fireEvent.click(await within(document.body).findByRole('button', { name: item.title }))
    const box = chat.getByRole('textbox', { name: 'Mensagem' })
    fireEvent.change(box, { target: { value: 'como ele foi?' } })
    fireEvent.keyDown(box, { key: 'Enter' })
    await chat.findByText(/Olhei as 2 referências/)
    expect(asks[0].items).toEqual([item.id])
    expect(asks[0].attachments).toHaveLength(1)
    fireEvent.change(box, { target: { value: 'e agora?' } })
    fireEvent.keyDown(box, { key: 'Enter' })
    await waitFor(() => expect(asks).toHaveLength(2))
    expect(asks[1].items).toEqual([item.id])
  })
})

describe('arquivos da skill', () => {
  test('trocar de arquivo mantém o painel e guarda o que não foi salvo', async () => {
    serve()
    show('/settings/library?section=skills&item=skills/verify/SKILL.md')
    const panel = await opened('verify')
    const chat = panel.getByRole('region', { name: 'Assistente' })
    fireEvent.change(panel.getByRole('textbox', { name: 'Quando usar' }), { target: { value: 'Sempre' } })
    fireEvent.click(panel.getByRole('button', { name: 'examples/cli.md' }))
    await waitFor(() => expect(panel.getByRole('button', { name: 'examples/cli.md' }).getAttribute('aria-current')).toBe('true'))
    expect(panel.getByRole('region', { name: 'Assistente' })).toBe(chat)
    expect(panel.getByRole('textbox', { name: 'Quando usar' })).toHaveProperty('value', 'Sempre')
    expect(panel.getByRole('button', { name: /Salvar/ })).toHaveProperty('disabled', false)
    fireEvent.click(panel.getByRole('button', { name: /Salvar/ }))
    await waitFor(() => expect(panel.getByRole('button', { name: /Salvar/ })).toHaveProperty('disabled', true))
    expect(panel.getByRole('button', { name: 'examples/cli.md' }).getAttribute('aria-current')).toBe('true')
  })
})

describe('ajuda no código do workflow', () => {
  const hints = mockLibrary().hints('workflows/default.ts', 'steps: [\n    outline(),\n  ],')
  const at = (marked: string) => {
    const pos = marked.indexOf('|')
    const state = EditorState.create({ doc: marked.replace('|', ''), extensions: [javascript({ typescript: true })] })
    ensureSyntaxTree(state, state.doc.length, 5000)
    return { state, pos }
  }
  const labels = (marked: string) => {
    const { state, pos } = at(marked)
    return completionsAt(hints, new CompletionContext(state, pos, true))?.options.map((option) => option.label) ?? []
  }

  test('completa campos, gatilhos, etapas, agentes e categorias no lugar certo', () => {
    expect(labels('workflow({ | })')).toContain('accepts')
    expect(labels('workflow({ na| })')).toContain('name')
    expect(labels('workflow({ accepts: ["|"] })')).toEqual(['record', 'text'])
    expect(labels('workflow({ triggers: [on("|")] })')).toContain('desk.record.created')
    expect(labels('workflow({ triggers: [|] })')).toEqual(['on'])
    expect(labels('workflow({ steps: [ ou| ] })')).toEqual(['outline', 'write', 'check', 'present', 'approve', 'deliver'])
    expect(labels('workflow({ steps: [outline({ agent: "|" })] })')).toEqual(['editor', 'writer', 'reviewer'])
    expect(labels('workflow({ steps: [outline({ status: { category: "|" } })] })')).toEqual(['todo', 'doing', 'done'])
    expect(labels('workflow({ steps: [outline({ | })] })')).toContain('agent')
  })

  test('a ajuda vale no fim de um código que ainda não foi lido inteiro', () => {
    const before = Array.from({ length: 300 }, (_, n) => `const v${n} = { a: ${n} };`).join('\n')
    const doc = `${before}\nworkflow({ accepts: [""] })`
    const { now } = Date
    let late = now()
    Date.now = () => (late += 1000)
    const state = EditorState.create({ doc, extensions: [javascript({ typescript: true })] })
    Date.now = now
    expect(syntaxTree(state).length).toBeLessThan(doc.length)
    expect(completionsAt(hints, new CompletionContext(state, doc.length - 5, true))?.options.map((option) => option.label)).toEqual(['record', 'text'])
  })

  test('passar o mouse explica o campo, a chamada e o valor', () => {
    const info = (marked: string) => {
      const { state, pos } = at(marked)
      return explainedAt(hints, state, pos, 1)?.info
    }
    expect(info('workflow({ |name: "a" })')).toBe('Nome do workflow, único')
    expect(info('work|flow({})')).toBe('Declara o workflow')
    expect(info('on("de|sk.record.created")')).toBe('Sample · Registro criado · { type, status }')
    expect(info('workflow({ steps: [outline({ ag|ent: "x" })] })')).toBe('Agente que faz o trabalho')
  })

  test('o campo já declarado sai da lista, e passar o mouse na chamada mostra tudo o que ela aceita', () => {
    expect(labels('workflow({\n  name: "a",\n  |\n})')).not.toContain('name')
    expect(labels('workflow({\n  name: "a",\n  |\n})')).toContain('accepts')
    expect(labels('workflow({ na| })')).toContain('name')
    const listed = (marked: string) => {
      const { state, pos } = at(marked)
      return explainedAt(hints, state, pos, 1)?.list?.map((one) => one.name) ?? []
    }
    expect(listed('work|flow({})')).toEqual(hints.find((hint) => hint.name === 'workflow')!.fields!.map((field) => field.name))
    expect(listed('workflow({ triggers: [o|n("schedule")] })')).toHaveLength(14)
    expect(listed('workflow({ st|eps: [] })')).toEqual(['outline', 'write', 'check', 'present', 'approve', 'deliver'])
  })

  test('quebrar a linha abre as opções do lugar', async () => {
    const host = document.body.appendChild(document.createElement('div'))
    const opened = async (before: string, after: string) => {
      const view = new EditorView({ parent: host, doc: `${before}${after}`, extensions: [javascript({ typescript: true }), codeHints(() => hints)] })
      ensureSyntaxTree(view.state, view.state.doc.length, 5000)
      view.focus()
      view.dispatch({ changes: { from: before.length, insert: '\n  ' }, selection: { anchor: before.length + 3 }, userEvent: 'input' })
      ensureSyntaxTree(view.state, view.state.doc.length, 5000)
      await waitFor(() => expect(currentCompletions(view.state).length).toBeGreaterThan(0))
      const found = currentCompletions(view.state).map((option) => option.label)
      view.destroy()
      return found
    }
    expect(await opened('workflow({', '\n})')).toContain('triggers')
    expect(await opened('workflow({ steps: [', '\n] })')).toContain('deliver')
    expect(await opened('workflow({ triggers: [', '\n] })')).toEqual(['on'])
  })

  test('a lista aparece com o código pela metade e some onde não há o que completar', () => {
    expect(labels('workflow({\n  tri|\n  steps: [],\n})')).toContain('triggers')
    expect(labels('workflow({\n  tri|\n  steps: [],\n})')).not.toContain('steps')
    expect(labels('workflow({ name: "a"\n  |\n})')).toContain('accepts')
    expect(labels('workflow(|)')).toContain('steps')
    expect(labels('workflow({ steps: [outline(|)] })')).toContain('agent')
    expect(labels('workflow({ default: | })')).toEqual(['true', 'false'])
    expect(labels('workflow({ accepts: ["record", |] })')).toEqual(['text'])
    expect(labels('workflow({ triggers: [on("desk.record.created", { | })] })')).toEqual(['type', 'status'])
    expect(labels('import { | } from "workflows/steps";')).toContain('outline')
    expect(labels('import { workflow } from "|";')).toEqual(['sdk', 'workflows/steps'])
    expect(labels('|')).toEqual(['workflow'])
    for (const quiet of ['// wor|', '/* wor| */', 'workflow({ run: (ctx) => ctx.| })', 'workflow({ run(ctx) { st| } })', 'const x = `wor|`']) expect(labels(quiet)).toEqual([])
  })

  const chosen = (marked: string, label: string) => {
    const pos = marked.indexOf('|')
    const view = new EditorView({ parent: document.body, doc: marked.replace('|', ''), selection: { anchor: pos }, extensions: [javascript({ typescript: true }), codeHints(() => hints)] })
    const found = completionsAt(hints, new CompletionContext(view.state, pos, true))!
    const option = found.options.find((one) => one.label === label)!
    if (typeof option.apply === 'function') option.apply(view, option, found.from, pos)
    expect(found.to).toBeUndefined()
    const { head } = view.state.selection.main
    const doc = view.state.doc.toString()
    view.destroy()
    return `${doc.slice(0, head)}|${doc.slice(head)}`
  }

  test('aceitar a opção deixa o código certo e o cursor onde se continua a escrever', () => {
    expect(chosen('workflow({ steps: [check({ agent: "|" })] })', 'editor')).toBe('workflow({ steps: [check({ agent: "editor"| })] })')
    expect(chosen('workflow({ steps: [check({ agent: "|', 'editor')).toBe('workflow({ steps: [check({ agent: "editor"|')
    expect(chosen('workflow({ steps: [check({ agent: | })] })', 'editor')).toBe('workflow({ steps: [check({ agent: "editor"| })] })')
    expect(chosen('workflow({\n  tri|\n  steps: [],\n})', 'triggers')).toBe('workflow({\n  triggers: [|],\n  steps: [],\n})')
    expect(chosen('workflow({\n  name: "a"\n  de|\n})', 'default')).toBe('workflow({\n  name: "a",\n  default: |\n})')
    expect(chosen('workflow({ nam|e: "a" })', 'accepts')).toBe('workflow({ accepts|: "a" })')
    expect(chosen('workflow(|)', 'name')).toBe('workflow({ name: "|" })')
    expect(chosen('import { on } from "sdk";\nworkflow({ triggers: [|] })', 'on')).toBe('import { on } from "sdk";\nworkflow({ triggers: [on("|")] })')
    expect(chosen('workflow({ accepts: | })', 'text')).toBe('workflow({ accepts: ["text"]| })')
    expect(chosen('import { check } from "workflows/steps";\nworkflow({ steps: [che|] })', 'check')).toBe('import { check } from "workflows/steps";\nworkflow({ steps: [check({ | })] })')
  })

  test('o hover e a lista trazem um exemplo', () => {
    const { state, pos } = at('workflow({ acc|epts: [] })')
    expect(explainedAt(hints, state, pos, 1)?.example).toBe('accepts: ["record", "text"]')
    const named = at('on("desk.re|cord.created")')
    expect(explainedAt(hints, named.state, named.pos, 1)?.example).toContain('{ type: "…" }')
    const inside = at('workflow({ | })')
    const option = completionsAt(hints, new CompletionContext(inside.state, inside.pos, true))!.options.find((one) => one.label === 'default')!
    const panel = typeof option.info === 'function' ? (option.info(option) as HTMLElement) : null
    expect(panel?.querySelector('.cm-hint-example')?.textContent).toBe('default: true')
  })

  test('escolher uma etapa que não foi importada acrescenta o import', () => {
    const deliver = hints.find((hint) => hint.name === 'deliver')!
    const added = (doc: string) => {
      const { state } = at(`${doc}|`)
      const change = importChange(state, deliver)
      return change && `${doc.slice(0, change.from)}${change.insert}${doc.slice(change.from)}`
    }
    expect(added('import { outline } from "workflows/steps";')).toBe('import { outline, deliver } from "workflows/steps";')
    expect(added('import { workflow } from "sdk";')).toBe('import { workflow } from "sdk";\nimport { deliver } from "workflows/steps";')
    expect(added('import { deliver } from "workflows/steps";')).toBeNull()
  })
})

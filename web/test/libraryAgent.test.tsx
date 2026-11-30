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
    const view = show('/settings/library?item=agents/planner.ts')
    const panel = await opened('Planner')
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
    show('/settings/library?item=agents/planner.ts')
    const panel = await opened('Planner')
    fireEvent.click(panel.getByRole('combobox', { name: 'Ferramentas' }))
    const list = within(await within(document.body).findByRole('listbox', { name: 'Ferramentas' }))
    expect(list.getByText('create_issue')).toBeTruthy()
    fireEvent.click(list.getByRole('button', { name: 'Copiar mcp__linear__create_issue' }))
    expect(copied).toEqual(['mcp__linear__create_issue'])
    expect(panel.getByRole('button', { name: /Salvar/ })).toHaveProperty('disabled', true)
  })

  test('criar uma skill pelo campo já a escolhe', async () => {
    serve()
    show('/settings/library?item=agents/planner.ts')
    const panel = await opened('Planner')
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
    const field = library.shown('agents/planner.ts').fields?.find((one) => one.key === 'observer')
    expect(field?.options).toEqual(['observer', 'reviewer'])
  })

  test('citar no prompt escolhe a ferramenta, sem confundir palavra comum com ferramenta', () => {
    const names = ['Read', 'WebFetch', 'mcp__linear__create_issue', 'code-review']
    expect(mentioned(names, 'Read the code before changing.')).toEqual([])
    expect(mentioned(names, 'Use `Read`, WebFetch and mcp__linear__create_issue, then /code-review')).toEqual(names)
    expect(mentioned(names, 'mcp__linear__create_issues')).toEqual([])
    const item = mockLibrary().shown('agents/planner.ts')
    const before = { ...draftOf(item), body: 'a' }
    const next = withMentions(item.fields ?? [], before, { ...before, body: 'a `Bash` mcp__linear__create_issue `verify`' }, { tools: ['mcp__linear__create_issue'] })
    expect(next.values.tools).toEqual(['Read', 'Grep', 'Glob', 'Bash', 'mcp__linear__create_issue'])
    const unpicked = { ...next, values: { ...next.values, tools: ['Read'] } }
    expect(withMentions(item.fields ?? [], unpicked, { ...unpicked, body: `${unpicked.body} b` }, {}).values.tools).toEqual(['Read'])
  })
})

describe('contexto no chat', () => {
  test('um item do sistema e um arquivo vão com o pedido e seguem na conversa', async () => {
    const { asks, api } = serve()
    const [item] = await api.items()
    setItems(() => [item])
    show('/settings/library?item=agents/planner.ts')
    const panel = await opened('Planner')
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
  const hints = mockLibrary().hints('workflows/default.ts', 'steps: [\n    plan(),\n  ],')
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
    expect(labels('workflow({ accepts: ["|"] })')).toEqual(['issue', 'text', 'pull_request'])
    expect(labels('workflow({ triggers: [on("|")] })')).toContain('tracker.issue.created')
    expect(labels('workflow({ triggers: [|] })')).toEqual(['on'])
    expect(labels('workflow({ steps: [ pl| ] })')).toEqual(['plan', 'develop', 'checks', 'pr', 'review', 'merge'])
    expect(labels('workflow({ steps: [plan({ agent: "|" })] })')).toEqual(['planner', 'developer', 'reviewer'])
    expect(labels('workflow({ steps: [plan({ status: { category: "|" } })] })')).toEqual(['todo', 'doing', 'done'])
    expect(labels('workflow({ steps: [plan({ | })] })')).toContain('agent')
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
    expect(completionsAt(hints, new CompletionContext(state, doc.length - 5, true))?.options.map((option) => option.label)).toEqual(['issue', 'text', 'pull_request'])
  })

  test('passar o mouse explica o campo, a chamada e o valor', () => {
    const info = (marked: string) => {
      const { state, pos } = at(marked)
      return explainedAt(hints, state, pos, 1)?.info
    }
    expect(info('workflow({ |name: "a" })')).toBe('Nome do workflow, único')
    expect(info('work|flow({})')).toBe('Declara o workflow')
    expect(info('on("trac|ker.issue.created")')).toBe('Jira · Issue criada · { type, status }')
    expect(info('workflow({ steps: [plan({ ag|ent: "x" })] })')).toBe('Agente que faz o trabalho')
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
    expect(listed('workflow({ triggers: [o|n("schedule")] })')).toHaveLength(24)
    expect(listed('workflow({ st|eps: [] })')).toEqual(['plan', 'develop', 'checks', 'pr', 'review', 'merge'])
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
    expect(await opened('workflow({ steps: [', '\n] })')).toContain('merge')
    expect(await opened('workflow({ triggers: [', '\n] })')).toEqual(['on'])
  })

  test('escolher uma etapa que não foi importada acrescenta o import', () => {
    const merge = hints.find((hint) => hint.name === 'merge')!
    const added = (doc: string) => {
      const { state } = at(`${doc}|`)
      const change = importChange(state, merge)
      return change && `${doc.slice(0, change.from)}${change.insert}${doc.slice(change.from)}`
    }
    expect(added('import { plan } from "sdk/steps";')).toBe('import { plan, merge } from "sdk/steps";')
    expect(added('import { workflow } from "sdk";')).toBe('import { workflow } from "sdk";\nimport { merge } from "sdk/steps";')
    expect(added('import { merge } from "sdk/steps";')).toBeNull()
  })
})

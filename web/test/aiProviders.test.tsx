import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import { boot, stop } from '../src/api/store'
import { connectTab, tabShown } from '../src/app/settingsNav'
import { AiProvidersView } from '../src/screens/settings/AiProviders'
import { SettingsView } from '../src/screens/settings/Settings'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch
const reached: string[] = []
const wait = { timeout: 4000 }

beforeEach(() => {
  reached.length = 0
  globalThis.fetch = (async (path: string) => {
    reached.push(String(path))
    return new Response('{}', { status: 500 })
  }) as typeof fetch
})

afterEach(() => {
  cleanup()
  stop()
  setApi(null)
  globalThis.fetch = realFetch
})

async function started() {
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  setApi(api)
  await act(() => boot(api))
  return api
}

function shown(screen: JSX.Element) {
  return render(
    <MemoryRouter>
      <TooltipProvider>{screen}</TooltipProvider>
    </MemoryRouter>,
  )
}

type View = ReturnType<typeof shown>

async function opened() {
  const api = await started()
  const view = shown(<AiProvidersView onConnect={() => undefined} />)
  await waitFor(() => expect(view.getByText('Loja planeja com Opus')).toBeTruthy(), wait)
  return { api, view }
}

async function pick(view: View, scope: HTMLElement, name: string, option: RegExp | string) {
  await waitFor(() => expect(view.queryByRole('listbox')).toBeNull(), wait)
  fireEvent.keyDown(within(scope).getByRole('combobox', { name }), { key: 'Enter' })
  fireEvent.keyDown(await view.findByRole('option', { name: option }, wait), { key: 'Enter' })
}

function rules(view: View): HTMLElement {
  return view.getByRole('list', { name: 'Regras' })
}

function rule(view: View, id: string): HTMLElement {
  return rules(view).querySelector(`[data-rule="${id}"]`) as HTMLElement
}

async function saved(view: View) {
  fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
  await waitFor(() => expect(view.queryByRole('alert')?.textContent ?? (view.queryByText('Alterações não salvas') ? 'unsaved' : 'saved')).toBe('saved'), wait)
}

const OLD_HINTS = [
  /Decidem qual conta/,
  /Arraste ou use as setas/,
  /As contas de IA que os agentes podem usar/,
  /Só vale para contas de assinatura/,
  /A primeira é a principal/,
  /Só aparecem modelos/,
  /A regra vale para qualquer um/,
  /Alterna entre as contas/,
  /regra da organização/,
]

describe('provedores de IA no modo mock', () => {
  test('as contas de IA ficam na aba nova, cada uma com o uso, sem parágrafos de explicação', async () => {
    await started()
    const ai = shown(<SettingsView tab="ai" onTab={() => undefined} onConnect={() => undefined} />)
    await waitFor(() => expect(ai.getByText('Loja planeja com Opus')).toBeTruthy(), wait)
    expect(ai.container.querySelector('[data-ai-provider="github"]')).toBeNull()
    const claude = ai.getByRole('list', { name: 'Contas de Claude' })
    expect(within(claude).getAllByRole('listitem')).toHaveLength(3)
    expect(within(claude).getByText('62% usado')).toBeTruthy()
    expect(within(claude).queryByRole('spinbutton')).toBeNull()
    expect(ai.getByRole('img', { name: /as execuções não usam esta assinatura pessoal/ })).toBeTruthy()
    expect(ai.queryByText(/as execuções não usam esta assinatura pessoal/)).toBeNull()
    const copilot = ai.container.querySelector('[data-account="acct-copilot"]') as HTMLElement
    expect(within(copilot).getByRole('img', { name: 'Com erro de conexão' })).toBeTruthy()
    expect(within(copilot).getByRole('button', { name: 'Reconectar Copilot Business' })).toBeTruthy()
    expect(within(copilot).queryByText('Com erro de conexão')).toBeNull()
    expect(ai.getByText('Sempre')).toBeTruthy()
    expect(ai.getByLabelText('Nome do pool')).toBeTruthy()
    for (const hint of OLD_HINTS) expect(ai.queryByText(hint)).toBeNull()
    cleanup()
    const connections = shown(<SettingsView tab="connections" onTab={() => undefined} onConnect={() => undefined} />)
    await waitFor(() => expect(connections.container.querySelector('[data-provider="github"]')).toBeTruthy(), wait)
    expect(connections.container.querySelector('[data-provider="claude"]')).toBeNull()
    expect(reached).toEqual([])
  })

  test('salvar por cima do que outra pessoa mudou é recusado e descartar mostra o de agora', async () => {
    const { api, view } = await opened()
    const now = await api.aiRouting()
    await api.saveAiRouting({ rules: now.rules.map((r) => ({ ...r, name: `${r.name}!` })), pools: now.pools })
    fireEvent.change(view.getByLabelText('Nome do pool'), { target: { value: 'Outro nome' } })
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    expect((await view.findByRole('alert', {}, wait)).textContent).toContain('Outra pessoa mudou')
    expect((await api.aiRouting()).pools.map((p) => p.name)).toEqual(now.pools.map((p) => p.name))
    fireEvent.click(view.getByRole('button', { name: 'Descartar' }))
    await waitFor(() => expect(view.getByText('Loja planeja com Opus!')).toBeTruthy(), wait)
  })

  test('sem provedor de IA ligado a aba diz que não há nenhum e não quebra', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    const none = new Proxy(api, {
      get(target, key) {
        if (key === 'connections') {
          return async () => {
            const listed = await target.connections()
            const ai = new Set(listed.providers.filter((p) => p.ai).map((p) => p.key))
            return { ...listed, providers: listed.providers.filter((p) => !ai.has(p.key)), connections: listed.connections.filter((c) => !ai.has(c.provider)) }
          }
        }
        const value = Reflect.get(target, key)
        return typeof value === 'function' ? value.bind(target) : value
      },
    })
    setApi(none)
    await act(() => boot(none))
    const view = shown(<AiProvidersView onConnect={() => undefined} />)
    await waitFor(() => expect(view.getByText('Nenhum provedor de IA disponível.')).toBeTruthy(), wait)
    expect(view.container.querySelector('[data-ai-provider]')).toBeNull()
    expect(reached).toEqual([])
  })

  test('o uso das contas é lido ao abrir a tela e entra sem mexer no que foi editado', async () => {
    const api = await started()
    const base = api.aiRouting
    let read = false
    setApi({
      ...api,
      usageLimits: async () => {
        read = true
        return api.usageLimits()
      },
      aiRouting: async () => {
        const routing = await base()
        return read ? routing : { ...routing, accounts: routing.accounts.map((a) => ({ ...a, usage: null, windows: [] })) }
      },
    })
    const view = shown(<AiProvidersView onConnect={() => undefined} />)
    await waitFor(() => expect(view.getByText('91% usado')).toBeTruthy(), wait)
    expect(read).toBe(true)
  })

  test('o menu da conta desconecta, depois de confirmar', async () => {
    const { api, view } = await opened()
    const row = () => view.container.querySelector('[data-account="acct-claude-dev"]') as HTMLElement
    fireEvent.keyDown(within(row()).getByRole('button', { name: 'Mais de Claude Max · dev' }), { key: 'Enter' })
    fireEvent.click(await view.findByRole('menuitem', { name: 'Desconectar' }, wait))
    const dialog = within(await view.findByRole('dialog', { name: 'Desconectar Claude Max · dev' }, wait))
    expect((await api.connections()).connections.some((c) => c.id === 'c-claude-dev')).toBe(true)
    fireEvent.click(dialog.getByRole('button', { name: 'Desconectar' }))
    await waitFor(() => expect(row() === null).toBe(true), wait)
    expect((await api.connections()).connections.some((c) => c.id === 'c-claude-dev')).toBe(false)
  })

  test('sem pool e sem regra as duas seções dizem isso do mesmo jeito', async () => {
    const api = await started()
    const base = api.aiRouting
    setApi({ ...api, aiRouting: async () => ({ ...(await base()), rules: [], pools: [] }) })
    const view = shown(<AiProvidersView onConnect={() => undefined} />)
    const rulesText = await view.findByText('Nenhuma regra.', {}, wait)
    const poolsText = view.getByText('Nenhum pool.')
    expect([rulesText.tagName, rulesText.className]).toEqual([poolsText.tagName, poolsText.className])
    expect(rulesText.parentElement?.tagName).toBe(poolsText.parentElement?.tagName as string)
  })

  test('a aba é só de administrador e o provedor de IA abre nela', () => {
    expect(tabShown('ai', false)).toBe(false)
    expect(tabShown('ai', true)).toBe(true)
    expect(connectTab('claude', [{ key: 'claude', ai: true }, { key: 'jira' }])).toBe('ai')
    expect(connectTab('jira', [{ key: 'claude', ai: true }, { key: 'jira' }])).toBe('connections')
  })

  test('uma regra só com uma conta salva', async () => {
    const { api, view } = await opened()
    fireEvent.click(view.getByRole('button', { name: 'Nova regra' }))
    const editor = rules(view).querySelector('li') as HTMLElement
    await pick(view, editor, 'Adicionar conta ou pool', /xAI API/)
    await saved(view)
    const first = (await api.aiRouting()).rules[0]
    expect(first).toMatchObject({ name: '', when: [], use: [{ account: 'acct-grok-api' }], model: null, spread: 'order' })
    expect(reached).toEqual([])
  })

  test.each([
    ['Títulos', 'title'],
    ['Agente travado', 'stuck'],
  ])('uma regra escolhe a conta da finalidade %s', async (label, id) => {
    const { api, view } = await opened()
    fireEvent.click(view.getByRole('button', { name: /^Loja planeja com Opus/ }))
    const editor = rule(view, 'r-store-plans')
    fireEvent.click(within(editor).getByRole('button', { name: 'Condição' }))
    fireEvent.keyDown(within(editor).getAllByRole('combobox', { name: 'Campo' })[2] as HTMLElement, { key: 'Enter' })
    fireEvent.keyDown(await view.findByRole('option', { name: 'Finalidade' }, wait), { key: 'Enter' })
    await pick(view, editor, 'Finalidade', label)
    const still = view.queryAllByRole('option')[0]
    if (still) fireEvent.keyDown(still, { key: 'Escape' })
    await saved(view)
    const when = (await api.aiRouting()).rules[0]?.when
    expect(when).toContainEqual({ field: 'purpose', values: [id] })
  })

  test('cria um pool e o usa numa regra com uma condição a mais', async () => {
    const { api, view } = await opened()
    fireEvent.click(view.getByRole('button', { name: 'Novo pool' }))
    const card = view.container.querySelectorAll('[data-pool]')[1] as HTMLElement
    fireEvent.change(within(card).getByLabelText('Nome do pool'), { target: { value: 'Reserva' } })
    await pick(view, card, 'Adicionar conta', /Claude Max · dev/)
    fireEvent.click(view.getByRole('button', { name: /^Loja planeja com Opus/ }))
    const editor = rule(view, 'r-store-plans')
    fireEvent.click(within(editor).getByRole('button', { name: 'Condição' }))
    await pick(view, editor, 'Pessoa', 'Ana Souza')
    const still = view.queryAllByRole('option')[0]
    if (still) fireEvent.keyDown(still, { key: 'Escape' })
    await pick(view, editor, 'Adicionar conta ou pool', 'Reserva')
    fireEvent.click(within(editor).getByRole('tab', { name: 'Mais folga' }))
    await saved(view)
    const routing = await api.aiRouting()
    const pool = routing.pools.find((p) => p.name === 'Reserva')
    expect(pool?.accounts).toEqual(['acct-claude-dev'])
    expect(routing.rules[0]).toMatchObject({
      id: 'r-store-plans',
      when: [{ field: 'group', values: ['g-loja'] }, { field: 'role', values: ['plan'] }, { field: 'person', values: ['u-ana'] }],
      use: [{ account: 'acct-claude', cap: 80, window: null }, { pool: pool?.id }],
      spread: 'headroom',
    })
  })

  test('a pessoa fora da primeira página é buscada no servidor e mantém o nome antes e depois de salvar', async () => {
    const { api, view } = await opened()
    expect((await api.aiRouting()).fields.find((f) => f.key === 'person')?.values).toHaveLength(50)
    fireEvent.click(view.getByRole('button', { name: /^Loja planeja com Opus/ }))
    const editor = rule(view, 'r-store-plans')
    fireEvent.click(within(editor).getByRole('button', { name: 'Condição' }))
    fireEvent.keyDown(within(editor).getByRole('combobox', { name: 'Pessoa' }), { key: 'Enter' })
    fireEvent.change(await view.findByRole('textbox', { name: /^Pessoa/ }, wait), { target: { value: 'yara teixeira' } })
    fireEvent.keyDown(await view.findByRole('option', { name: 'Yara Teixeira' }, wait), { key: 'Enter' })
    await waitFor(() => expect(within(editor).getByRole('combobox', { name: 'Pessoa', hidden: true }).textContent).toContain('Yara Teixeira'), wait)
    const option = view.queryAllByRole('option')[0]
    if (option) fireEvent.keyDown(option, { key: 'Escape' })
    await saved(view)
    const person = (await api.aiRouting()).fields.find((f) => f.key === 'person')
    expect(person?.values).toHaveLength(51)
    expect(person?.values[50]?.label).toBe('Yara Teixeira')
  })

  test('o limite fica na regra, por conta usada, e sai com o mesmo salvar', async () => {
    const { api, view } = await opened()
    fireEvent.click(view.getByRole('button', { name: /^Loja planeja com Opus/ }))
    const editor = rule(view, 'r-store-plans')
    const chip = within(editor).getByRole('button', { name: 'Limite de Claude · Claude Team' })
    expect(chip.textContent).toBe('até 80%')
    fireEvent.click(chip)
    fireEvent.change(await view.findByLabelText('Valor do limite de Claude · Claude Team', {}, wait), { target: { value: '70' } })
    await pick(view, document.body, 'Janela de Claude · Claude Team', 'Semana')
    fireEvent.keyDown(view.getByLabelText('Valor do limite de Claude · Claude Team'), { key: 'Escape' })
    expect(within(editor).getByRole('button', { name: 'Limite de Claude · Claude Team', hidden: true }).textContent).toBe('até 70% · Semana')
    await saved(view)
    expect((await api.aiRouting()).rules[0]?.use).toEqual([{ account: 'acct-claude', cap: 70, window: 'week' }])
  })

  test('reordena regras e contas do pool, e descarta', async () => {
    const { api, view } = await opened()
    fireEvent.click(view.getByRole('button', { name: 'Descer Loja planeja com Opus' }))
    expect(rules(view).children[1]?.getAttribute('data-rule')).toBe('r-store-plans')
    const pool = view.getByRole('list', { name: 'Contas de Claude produção' })
    fireEvent.click(within(pool).getByRole('button', { name: 'Subir Claude · Claude Max · ops' }))
    fireEvent.click(view.getByRole('button', { name: 'Descartar' }))
    expect(rules(view).children[0]?.getAttribute('data-rule')).toBe('r-store-plans')
    fireEvent.click(view.getByRole('button', { name: 'Descer Loja planeja com Opus' }))
    fireEvent.click(within(pool).getByRole('button', { name: 'Subir Claude · Claude Max · ops' }))
    await saved(view)
    const routing = await api.aiRouting()
    expect(routing.rules.map((r) => r.id)).toEqual(['r-caio', 'r-store-plans', 'r-always'])
    expect(routing.pools[0]?.accounts).toEqual(['acct-claude', 'acct-claude-ops', 'acct-claude-dev'])
  })

  test('o erro de validação do servidor aparece', async () => {
    const { view } = await opened()
    fireEvent.click(view.getByRole('button', { name: 'Nova regra' }))
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    expect((await view.findByRole('alert', {}, wait)).textContent).toContain('precisa usar pelo menos uma conta ou pool')
    expect(view.getByText('Alterações não salvas')).toBeTruthy()
  })

  test('cada provedor é um card só, com nome e uso de cada conta, e clicar abre a conexão', async () => {
    await started()
    const asked: string[] = []
    const view = shown(<AiProvidersView onConnect={(provider) => asked.push(provider)} />)
    await waitFor(() => expect(view.getByText('Loja planeja com Opus')).toBeTruthy(), wait)
    expect(view.container.querySelectorAll('[data-ai-provider="claude"]')).toHaveLength(1)
    const claude = view.container.querySelector('[data-ai-provider="claude"]') as HTMLElement
    expect(claude.querySelectorAll('[data-account]')).toHaveLength(3)
    expect(within(claude).getByText('91% usado')).toBeTruthy()
    expect(within(claude).queryByRole('spinbutton')).toBeNull()
    fireEvent.click(within(claude).getByRole('button', { name: /^Claude Max · ops/ }))
    expect(asked).toEqual(['claude'])
    const grok = view.container.querySelector('[data-account="acct-grok-api"]') as HTMLElement
    expect(within(grok).queryByText(/usado/)).toBeNull()
  })

  test('os modelos de uma regra são os que as contas dela declaram', async () => {
    const { view } = await opened()
    fireEvent.click(view.getByRole('button', { name: 'Nova regra' }))
    const editor = rules(view).querySelector('li') as HTMLElement
    await pick(view, editor, 'Adicionar conta ou pool', /xAI API/)
    fireEvent.keyDown(within(editor).getByRole('combobox', { name: 'Modelo' }), { key: 'Enter' })
    expect(view.queryByRole('option', { name: 'Claude Opus' })).toBeNull()
    fireEvent.keyDown(await view.findByRole('option', { name: 'Padrão' }), { key: 'Escape' })
    await pick(view, editor, 'Adicionar conta ou pool', 'Claude produção')
    await pick(view, editor, 'Modelo', 'Claude Opus')
    expect(within(editor).getAllByRole('tab').map((tab) => tab.textContent)).toEqual(['Em ordem', 'Revezar', 'Mais folga'])
  })

  test('campos e distribuições vêm do servidor, sem lista fixa na tela', async () => {
    const api = await started()
    const base = api.aiRouting
    setApi({
      ...api,
      aiRouting: async () => {
        const routing = await base()
        return {
          ...routing,
          fields: [...routing.fields, { key: 'zone', label: 'Zona', values: [{ id: 'z1', label: 'Zona Um' }] }],
          spreads: [{ key: 'custom', label: 'Sob medida' }],
        }
      },
    })
    const view = shown(<AiProvidersView onConnect={() => undefined} />)
    await waitFor(() => expect(view.getByText('Loja planeja com Opus')).toBeTruthy(), wait)
    fireEvent.click(view.getByRole('button', { name: 'Nova regra' }))
    const editor = rules(view).querySelector('li') as HTMLElement
    expect(within(editor).getAllByRole('tab').map((tab) => tab.textContent)).toEqual(['Sob medida'])
    fireEvent.click(within(editor).getByRole('button', { name: 'Condição' }))
    await pick(view, editor, 'Campo', 'Zona')
    await pick(view, editor, 'Zona', 'Zona Um')
    expect(reached).toEqual([])
  })
})

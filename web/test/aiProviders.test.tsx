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
  fireEvent.keyDown(within(scope).getByRole('combobox', { name }), { key: 'Enter' })
  fireEvent.keyDown(await view.findByRole('option', { name: option }), { key: 'Enter' })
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
  test('as contas de IA ficam na aba nova, cada uma com uso e limite, sem parágrafos de explicação', async () => {
    await started()
    const ai = shown(<SettingsView tab="ai" onTab={() => undefined} onConnect={() => undefined} />)
    await waitFor(() => expect(ai.getByText('Loja planeja com Opus')).toBeTruthy(), wait)
    expect(ai.container.querySelector('[data-ai-provider="github"]')).toBeNull()
    const claude = ai.getByRole('list', { name: 'Contas de Claude' })
    expect(within(claude).getAllByRole('listitem')).toHaveLength(3)
    expect(within(claude).getByText('62% usado')).toBeTruthy()
    expect((ai.getByLabelText('Limite de Claude · Claude Team') as HTMLInputElement).value).toBe('80')
    expect((ai.getByLabelText('Limite de Claude · Claude Max · dev') as HTMLInputElement).value).toBe('')
    expect(ai.getByText(/as execuções não usam esta assinatura pessoal/)).toBeTruthy()
    expect(ai.getByText('Sempre')).toBeTruthy()
    expect(ai.getByLabelText('Nome do pool')).toBeTruthy()
    for (const hint of OLD_HINTS) expect(ai.queryByText(hint)).toBeNull()
    cleanup()
    const connections = shown(<SettingsView tab="connections" onTab={() => undefined} onConnect={() => undefined} />)
    await waitFor(() => expect(connections.container.querySelector('[data-provider="github"]')).toBeTruthy(), wait)
    expect(connections.container.querySelector('[data-provider="claude"]')).toBeNull()
    expect(reached).toEqual([])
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

  test('a aba é só de administrador e o provedor de IA abre nela', () => {
    expect(tabShown('ai', true, false)).toBe(false)
    expect(tabShown('ai', true, true)).toBe(true)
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
    expect(first).toMatchObject({ name: '', when: [], use: ['grok:c-grok-api'], model: null, spread: 'order' })
    expect(reached).toEqual([])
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
    expect(pool?.accounts).toEqual(['claude:c-claude-dev'])
    expect(routing.rules[0]).toMatchObject({
      id: 'r-store-plans',
      when: [{ field: 'team', values: ['loja'] }, { field: 'role', values: ['plan'] }, { field: 'person', values: ['u-ana'] }],
      use: ['claude:c-claude', `pool:${pool?.id}`],
      spread: 'headroom',
    })
  })

  test('o limite fica na conta e sai com o mesmo salvar', async () => {
    const { api, view } = await opened()
    fireEvent.change(view.getByLabelText('Limite de Claude · Claude Max · dev'), { target: { value: '70' } })
    fireEvent.change(view.getByLabelText('Limite de Claude · Claude Team'), { target: { value: '' } })
    expect(view.getByText('Alterações não salvas')).toBeTruthy()
    await saved(view)
    const caps = Object.fromEntries((await api.aiRouting()).accounts.map((a) => [a.ref, a.usageCap]))
    expect(caps['claude:c-claude-dev']).toBe(70)
    expect(caps['claude:c-claude']).toBeNull()
    expect(caps['claude:c-claude-ops']).toBe(90)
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
    expect(routing.pools[0]?.accounts).toEqual(['claude:c-claude', 'claude:c-claude-ops', 'claude:c-claude-dev'])
  })

  test('o erro de validação do servidor aparece', async () => {
    const { view } = await opened()
    fireEvent.click(view.getByRole('button', { name: 'Nova regra' }))
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    expect((await view.findByRole('alert', {}, wait)).textContent).toContain('precisa usar pelo menos uma conta ou pool')
    expect(view.getByText('Alterações não salvas')).toBeTruthy()
  })
})

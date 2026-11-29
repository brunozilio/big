import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import { previewOf } from '../src/api/mock/routing'
import type { AiAccount, AiRule } from '../src/api/settingsContract'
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

async function pick(view: View, scope: HTMLElement, name: string, option: RegExp | string) {
  fireEvent.keyDown(within(scope).getByRole('combobox', { name }), { key: 'Enter' })
  fireEvent.keyDown(await view.findByRole('option', { name: option }), { key: 'Enter' })
}

function rules(view: View): HTMLElement {
  return view.getByRole('list', { name: 'Regras' })
}

describe('provedores de IA no modo mock', () => {
  test('as contas de IA ficam na aba nova, com o motivo da conta bloqueada, e somem das conexões', async () => {
    await started()
    const ai = shown(<SettingsView tab="ai" onTab={() => undefined} onConnect={() => undefined} />)
    await waitFor(() => expect(ai.container.querySelector('[data-ai-provider="claude"]')).toBeTruthy(), wait)
    expect(ai.container.querySelector('[data-ai-provider="github"]')).toBeNull()
    expect(ai.getByText(/as execuções não usam esta assinatura pessoal/)).toBeTruthy()
    await waitFor(() => expect(ai.getByText('Loja planeja com Opus')).toBeTruthy(), wait)
    cleanup()
    const connections = shown(<SettingsView tab="connections" onTab={() => undefined} onConnect={() => undefined} />)
    await waitFor(() => expect(connections.container.querySelector('[data-provider="github"]')).toBeTruthy(), wait)
    expect(connections.container.querySelector('[data-provider="claude"]')).toBeNull()
    expect(connections.container.querySelector('[data-provider="kiro"]')).toBeNull()
    expect(reached).toEqual([])
  })

  test('a aba é só de administrador e o provedor de IA abre nela', () => {
    expect(tabShown('ai', true, false)).toBe(false)
    expect(tabShown('ai', true, true)).toBe(true)
    expect(connectTab('claude', [{ key: 'claude', ai: true }, { key: 'jira' }])).toBe('ai')
    expect(connectTab('jira', [{ key: 'claude', ai: true }, { key: 'jira' }])).toBe('connections')
  })

  test('cria, reordena e salva uma regra', async () => {
    const api = await started()
    const view = shown(<AiProvidersView onConnect={() => undefined} />)
    await waitFor(() => expect(view.getByText('Loja planeja com Opus')).toBeTruthy(), wait)
    fireEvent.click(view.getByRole('button', { name: 'Nova regra' }))
    const editor = rules(view).querySelector('li') as HTMLElement
    fireEvent.change(within(editor).getByLabelText('Nome'), { target: { value: 'Caio explora com Grok' } })
    await pick(view, editor, 'Para quem', 'Caio Prado')
    fireEvent.keyDown(view.getByRole('option', { name: 'Caio Prado' }), { key: 'Escape' })
    await pick(view, editor, 'Papel', 'Exploração')
    await pick(view, editor, 'Adicionar conta', /xAI API/)
    await pick(view, editor, 'Adicionar conta', /Claude Team/)
    const chain = within(editor).getByRole('list', { name: 'Contas de Caio explora com Grok' })
    expect(within(chain).getAllByRole('listitem').map((li) => li.textContent?.includes('Principal') && li.textContent.includes('xAI API'))[0]).toBe(true)
    fireEvent.click(within(chain).getByRole('button', { name: 'Subir Claude · Claude Team' }))
    expect(within(chain).getAllByRole('listitem')[0]?.textContent).toContain('Claude Team')
    fireEvent.click(view.getByRole('button', { name: 'Descer Caio explora com Grok' }))
    expect(rules(view).children[1]?.getAttribute('data-rule')).toMatch(/^rule-/)
    fireEvent.click(view.getByRole('button', { name: 'Salvar regras' }))
    await waitFor(() => expect(view.queryByText('Alterações não salvas') === null).toBe(true), wait)
    const saved = (await api.aiRouting()).rules
    expect(saved.map((r) => r.name)).toEqual(['Loja planeja com Opus', 'Caio explora com Grok', 'Padrão da organização'])
    expect(saved[1]).toMatchObject({ subjects: [{ kind: 'person', id: 'u-caio' }], role: 'explore', accounts: ['claude:c-claude', 'grok:c-grok-api'], model: null, spread: 'order', usageCap: 90, fallsBack: true })
    expect(reached).toEqual([])
  })

  test('o erro de validação do servidor aparece', async () => {
    await started()
    const view = shown(<AiProvidersView onConnect={() => undefined} />)
    await waitFor(() => expect(view.getByText('Loja planeja com Opus')).toBeTruthy(), wait)
    fireEvent.click(view.getByRole('button', { name: 'Nova regra' }))
    const editor = rules(view).querySelector('li') as HTMLElement
    await pick(view, editor, 'Para quem', 'Organização')
    fireEvent.keyDown(view.getByRole('option', { name: 'Organização' }), { key: 'Escape' })
    fireEvent.click(view.getByRole('button', { name: 'Salvar regras' }))
    expect((await view.findByRole('alert', {}, wait)).textContent).toContain('precisa de pelo menos uma conta')
    expect(view.getByText('Alterações não salvas')).toBeTruthy()
  })

  test('o teste mostra a regra que vale, as contas em ordem e as puladas', async () => {
    await started()
    const view = shown(<AiProvidersView onConnect={() => undefined} />)
    await waitFor(() => expect(view.getByText('Loja planeja com Opus')).toBeTruthy(), wait)
    const panel = view.getByRole('heading', { name: 'Testar regra' }).closest('section') as HTMLElement
    await pick(view, panel, 'Papel', 'Planejamento')
    fireEvent.click(within(panel).getByRole('button', { name: 'Testar' }))
    const outcome = await within(panel).findByRole('status', {}, wait)
    expect(outcome.textContent).toContain('Loja planeja com Opus')
    const used = within(outcome).getByRole('list', { name: 'Contas que seriam usadas' })
    expect(within(used).getAllByRole('listitem').map((li) => li.textContent)).toEqual(['PrincipalClaude · Claude Team', 'Reserva 1Grok · xAI API'])
    const skipped = within(outcome).getByRole('list', { name: 'Contas puladas' })
    expect(skipped.textContent).toContain('Kiro')
    expect(skipped.textContent).toContain('as execuções não usam esta assinatura pessoal')
  })
})

describe('precedência do teste no mock', () => {
  const accounts: AiAccount[] = [
    { ref: 'a:1', provider: 'a', providerName: 'A', label: 'um', way: 'subscription', status: 'ok' },
    { ref: 'b:2', provider: 'b', providerName: 'B', label: 'dois', way: 'api', status: 'blocked', reason: 'bloqueada' },
  ]
  const rule = (id: string, subjects: AiRule['subjects'], refs: string[], fallsBack = false, role: string | null = null): AiRule => ({ id, name: id, subjects, role, accounts: refs, model: null, spread: 'order', usageCap: 90, fallsBack })

  test('pessoa vence time, que vence organização; no mesmo nível vale a de cima', () => {
    const list = [rule('org', [{ kind: 'org' }], ['a:1']), rule('loja', [{ kind: 'team', id: 'loja' }], ['a:1']), rule('ana', [{ kind: 'person', id: 'u-ana' }], ['a:1']), rule('ana2', [{ kind: 'person', id: 'u-ana' }], ['a:1'])]
    expect(previewOf(list, accounts, { person: 'u-ana', role: null }).rule).toBe('ana')
    expect(previewOf(list, accounts, { person: 'u-bia', role: null }).rule).toBe('loja')
    expect(previewOf(list, accounts, { person: 'u-caio', role: null }).rule).toBe('org')
  })

  test('o papel filtra, a conta bloqueada é pulada e sem saída vem a recusa', () => {
    const list = [rule('plan', [{ kind: 'person', id: 'u-ana' }], ['b:2'], false, 'plan'), rule('org', [{ kind: 'org' }], ['a:1'])]
    expect(previewOf(list, accounts, { person: 'u-ana', role: 'main' }).rule).toBe('org')
    const refused = previewOf(list, accounts, { person: 'u-ana', role: 'plan' })
    expect(refused).toMatchObject({ rule: 'plan', accounts: [], skipped: [{ ref: 'b:2', reason: 'bloqueada' }] })
    expect(refused.refusal).toBeTruthy()
    list[0] = { ...list[0], fallsBack: true }
    expect(previewOf(list, accounts, { person: 'u-ana', role: 'plan' })).toEqual({ rule: 'plan', accounts: ['a:1'], skipped: [{ ref: 'b:2', reason: 'bloqueada' }] })
    expect(previewOf([list[0]], accounts, { person: 'u-bia', role: 'plan' }).rule).toBeNull()
  })
})

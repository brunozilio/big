import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import { mockRunner } from '../src/api/mock/runner'
import { AccountPanel } from '../src/screens/login/Account'
import { Run } from '../src/screens/run/Run'
import { BrowserView } from '../src/screens/settings/Browser'
import { MemoryView } from '../src/screens/settings/Memory'
import { accountName, PeopleView, ServiceAccounts } from '../src/screens/settings/People'
import { PermissionsView } from '../src/screens/settings/Permissions'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch
const reached: string[] = []

beforeEach(() => {
  reached.length = 0
  globalThis.fetch = (async (path: string) => {
    reached.push(String(path))
    return new Response('{}', { status: 500 })
  }) as typeof fetch
  setApi(mockApi({ tickMs: 0, delayMs: 0 }))
})

afterEach(() => {
  setApi(null)
  cleanup()
  globalThis.fetch = realFetch
})

const wait = { timeout: 4000 }

function shown(screen: JSX.Element) {
  return render(
    <MemoryRouter>
      <TooltipProvider>{screen}</TooltipProvider>
    </MemoryRouter>,
  )
}

describe('telas no modo mock', () => {
  test('pessoas e grupos aparecem com os dados do mock, sem ir ao servidor', async () => {
    const view = shown(<PeopleView />)
    await waitFor(() => expect(view.getByText('Ana Souza')).toBeTruthy(), wait)
    await waitFor(() => expect(view.getAllByText(/Financeiro/).length).toBeGreaterThan(0), wait)
    expect(reached).toEqual([])
  })

  test('a conta de serviço aparece pelo nome, sem a chave', () => {
    const t = ((key: string, vars?: { name?: string }) => `${key}:${vars?.name ?? ''}`) as never
    expect(accountName('service:workflow:nf-pedido', t)).toBe('directory.accountWorkflow:nf-pedido')
    expect(accountName('service:agent:developer', t)).toBe('directory.accountAgent:developer')
  })

  test('o dono da conta de serviço é buscado no servidor e o escolhido mantém o nome', async () => {
    const view = shown(<ServiceAccounts />)
    const owner = await view.findByRole('combobox', { name: 'Dono de Fluxo default' }, wait)
    expect(owner.textContent).toContain('Loja')
    fireEvent.keyDown(owner, { key: 'Enter' })
    fireEvent.change(await view.findByRole('textbox', { name: /^Dono de Fluxo default/ }), { target: { value: 'vendas sul' } })
    expect(owner.textContent).toContain('Loja')
    fireEvent.keyDown(await view.findByRole('option', { name: 'Vendas Sul' }, wait), { key: 'Enter' })
    await waitFor(() => expect(view.getByRole('combobox', { name: 'Dono de Fluxo default' }).textContent).toContain('Vendas Sul'), wait)
    expect(reached).toEqual([])
  })

  test('memória carrega do mock', async () => {
    const view = shown(<MemoryView />)
    await waitFor(() => expect(view.container.textContent).toMatch(/bun test/), wait)
    expect(reached).toEqual([])
  })

  test('permissões carregam do mock', async () => {
    const view = shown(<PermissionsView />)
    await waitFor(() => expect(view.container.textContent).toMatch(/git status/), wait)
    expect(reached).toEqual([])
  })

  test('o navegador confirma quando conecta, sem mostrar card de status', async () => {
    const view = shown(<BrowserView />)
    await waitFor(() => expect(view.getByText('Conectado')).toBeTruthy(), wait)
    expect(view.queryByText('Chrome')).toBeNull()
    expect(reached).toEqual([])
  })

  test('a conta abre no mock sem servidor', async () => {
    const view = shown(<AccountPanel />)
    await waitFor(() => expect(view.container.textContent?.length).toBeGreaterThan(0), wait)
    expect(reached).toEqual([])
  })

  test('o instalador roda as etapas simuladas', async () => {
    const view = shown(<Run runner={mockRunner()} />)
    await waitFor(() => expect(view.container.textContent).toMatch(/Criar a rede|Create the network|Crear la red/), wait)
    expect(reached).toEqual([])
  })
})

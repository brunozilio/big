import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import type { Connection, Provider } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { boot, getState, stop } from '../src/api/store'
import { accountDescription } from '../src/screens/settings/ConnectionCard'
import { ConnectDialog } from '../src/screens/settings/ConnectDialog'
import { SettingsView } from '../src/screens/settings/Settings'
import { TooltipProvider } from '../src/ui/overlay'

afterEach(() => {
  cleanup()
  stop()
})

async function ready() {
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  setApi(api)
  await act(() => boot(api))
}

function dialogOf(account: string | null, onClose: () => void = () => undefined) {
  const view = render(
    <TooltipProvider>
      <ConnectDialog provider="mcp" account={account} onClose={onClose} />
    </TooltipProvider>,
  )
  return within(view.baseElement.querySelector('[role="dialog"]') as HTMLElement)
}

describe('conexão customizada', () => {
  test('o cartão de conectar vem antes das conectadas e cada uma abre a sua', async () => {
    await ready()
    const asked: (string | undefined)[][] = []
    const view = render(
      <MemoryRouter>
        <TooltipProvider>
          <SettingsView tab="connections" onTab={() => undefined} onConnect={(provider, account) => asked.push([provider, account])} />
        </TooltipProvider>
      </MemoryRouter>,
    )
    const cards = Array.from(view.container.querySelectorAll<HTMLElement>('[data-provider="mcp"]'))
    expect(cards.map((c) => c.dataset.account)).toEqual([undefined, 'c-mcp', 'c-mcp-docs'])
    expect(cards[1]?.textContent).toBe('LinearCustomizado')
    cards.forEach((c) => fireEvent.click(c))
    expect(asked).toEqual([['mcp', undefined], ['mcp', 'c-mcp'], ['mcp', 'c-mcp-docs']])
  })

  test('a conectada mostra o nome dado a ela, sem campos nem ferramentas, e desconecta', async () => {
    await ready()
    let closed = false
    const dialog = dialogOf('c-mcp', () => {
      closed = true
    })
    expect(dialog.getByText('Linear')).toBeTruthy()
    expect(dialog.getByText('Customizado')).toBeTruthy()
    expect(dialog.queryByText('Servidor MCP')).toBeNull()
    expect(dialog.queryByRole('textbox')).toBeNull()
    expect(dialog.queryByText(/search|fetch/)).toBeNull()
    fireEvent.click(dialog.getByRole('button', { name: 'Desconectar' }))
    await waitFor(() => expect(closed).toBe(true))
  })

  test('o cartão de conectar abre só o formulário', async () => {
    await ready()
    const dialog = dialogOf(null)
    expect(dialog.getAllByText(/Servidor MCP/).length).toBeGreaterThan(0)
    expect(dialog.getAllByRole('textbox')).toHaveLength(5)
    expect(dialog.queryByText('Linear')).toBeNull()
    expect(dialog.getByRole('button', { name: /^Conectar/ })).toBeTruthy()
  })

  test('a identidade do cliente é opcional e fica na conexão', async () => {
    await ready()
    const dialog = dialogOf(null)
    const connect = dialog.getByRole('button', { name: /^Conectar/ }) as HTMLButtonElement
    fireEvent.change(dialog.getByLabelText(/^Endereço/), { target: { value: 'http://localhost:9/mcp' } })
    expect(connect.disabled).toBe(true)
    fireEvent.change(dialog.getByLabelText(/^Nome$/), { target: { value: 'Novo' } })
    expect(connect.disabled).toBe(false)
    fireEvent.change(dialog.getByLabelText(/^Nome do cliente/), { target: { value: 'Outro' } })
    fireEvent.change(dialog.getByLabelText(/^User-Agent/), { target: { value: 'Outro/2' } })
    fireEvent.click(connect)
    expect(await dialog.findByText('Conectado', {}, { timeout: 6000 })).toBeTruthy()
    const held = getState().connections?.connections.find((c) => c.label === 'Novo')
    expect(held?.fields).toMatchObject({ client_name: 'Outro', client_version: '', user_agent: 'Outro/2' })
  }, 10000)

  test('a que perdeu o acesso traz o que foi informado e reconecta a mesma', async () => {
    await ready()
    const dialog = dialogOf('c-mcp-docs')
    expect((dialog.getByLabelText(/^Nome$/) as HTMLInputElement).value).toBe('Docs')
    expect((dialog.getByLabelText(/^Endereço/) as HTMLInputElement).value).toBe('http://localhost:9/mcp')
    fireEvent.change(dialog.getByLabelText(/^Nome$/), { target: { value: 'Docs novos' } })
    fireEvent.click(dialog.getByRole('button', { name: /Reconectar/ }))
    expect(await dialog.findByText('Conectado', {}, { timeout: 6000 })).toBeTruthy()
    const held = getState().connections?.connections.filter((c) => c.provider === 'mcp')
    expect(held?.map((c) => [c.id, c.label, c.status])).toEqual([['c-mcp', 'Linear', 'ok'], ['c-mcp-docs', 'Docs novos', 'ok']])
  }, 10000)

  test('sem texto declarado, o cartão mostra a conta', () => {
    const provider = { key: 'x', name: 'X', group: 'g', description: 'd', logo: '', signIn: 'oauth', fields: [], multiple: true, custom: true } as Provider
    const account: Connection = { id: 'c', provider: 'x', label: 'L', account: 'conta', capabilities: [], status: 'ok' }
    expect(accountDescription(provider, account)).toBe('conta')
    expect(accountDescription({ ...provider, accountDescription: 'Meu' }, account)).toBe('Meu')
  })
})

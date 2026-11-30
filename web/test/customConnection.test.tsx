import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import { boot, stop } from '../src/api/store'
import { connect, disconnect } from '../src/api/mock/sim'
import { ConnectDialog } from '../src/screens/settings/ConnectDialog'
import { SettingsView } from '../src/screens/settings/Settings'
import { TooltipProvider } from '../src/ui/overlay'

const LINEAR = { id: 'c-linear', provider: 'mcp', label: 'Linear', account: 'Linear', capabilities: ['mcp'] }

afterEach(() => {
  cleanup()
  stop()
  disconnect(LINEAR.id)
})

async function ready(status: 'ok' | 'error' = 'ok') {
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  connect({ ...LINEAR, status })
  setApi(api)
  await act(() => boot(api))
  return api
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
    expect(cards.map((c) => c.dataset.account)).toEqual([undefined, 'c-linear'])
    expect(cards[1]?.textContent).toBe('LinearCustomizado')
    cards.forEach((c) => fireEvent.click(c))
    expect(asked).toEqual([['mcp', undefined], ['mcp', 'c-linear']])
  })

  test('a conectada mostra o nome dado a ela, sem campos nem ferramentas, e desconecta', async () => {
    await ready()
    let closed = false
    const dialog = dialogOf('c-linear', () => {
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
    expect(dialog.getAllByRole('textbox')).toHaveLength(2)
    expect(dialog.queryByText('Linear')).toBeNull()
    expect(dialog.getByRole('button', { name: /^Conectar/ })).toBeTruthy()
  })

  test('a que perdeu o acesso pede o endereço de novo e mantém o nome', async () => {
    await ready('error')
    const dialog = dialogOf('c-linear')
    expect((dialog.getByLabelText(/^Nome/) as HTMLInputElement).value).toBe('Linear')
    expect(dialog.getByRole('button', { name: /Reconectar/ })).toBeTruthy()
  })
})

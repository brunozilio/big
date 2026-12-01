import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { dropTerminalCode, heldTerminalCode, holdTerminalCode } from '../src/api/auth'
import { mockApi } from '../src/api/mock'
import { MOCK_DEVICE_CODE } from '../src/api/mock/settings'
import { AccountPanel } from '../src/screens/login/Account'
import { Terminal } from '../src/screens/login/Terminal'
import { TooltipProvider } from '../src/ui/overlay'

const wait = { timeout: 15000 }

afterEach(() => {
  cleanup()
  dropTerminalCode()
  setApi(null)
})

function shared() {
  const base = mockApi({ tickMs: 0, delayMs: 0 })
  const api = { ...base, me: async () => ({ mode: 'shared' as const, user: { user: 'u-ana', email: 'ana@example.com', name: '' }, admin: false }) }
  setApi(api)
  return api
}

async function opened(screen: 'terminal' | 'account') {
  return act(async () => render(<MemoryRouter><TooltipProvider>{screen === 'terminal' ? <Terminal /> : <AccountPanel />}</TooltipProvider></MemoryRouter>))
}

describe('a terminal asking to connect', () => {
  test('the code of the link is shown and the person connects it', async () => {
    const api = shared()
    holdTerminalCode(`#${MOCK_DEVICE_CODE}`)
    const view = await opened('terminal')
    expect(await view.findByText(MOCK_DEVICE_CODE, undefined, wait)).toBeTruthy()
    expect(view.getByText('MacBook-Air')).toBeTruthy()
    expect(view.getByText(/ana@example\.com/)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Conectar' }))
    expect(await view.findByText('MacBook-Air conectado', undefined, wait)).toBeTruthy()
    expect(heldTerminalCode()).toBe('')
    expect((await api.devices()).map((device) => device.name)).toContain('MacBook-Air')
  }, 20000)

  test('a typed code is found however it is written and can be refused', async () => {
    const api = shared()
    const view = await opened('terminal')
    fireEvent.change(await view.findByLabelText('Código do terminal', undefined, wait), { target: { value: 'bcdfghjk' } })
    fireEvent.click(view.getByRole('button', { name: 'Continuar' }))
    fireEvent.click(await view.findByRole('button', { name: 'Recusar' }, wait))
    expect(await view.findByText('Acesso recusado', undefined, wait)).toBeTruthy()
    expect((await api.devices()).map((device) => device.name)).not.toContain('MacBook-Air')
  }, 20000)

  test('an unknown code says so and asks for another', async () => {
    shared()
    holdTerminalCode('#ZZZZ-ZZZZ')
    const view = await opened('terminal')
    expect(await view.findByText('Este código venceu.', undefined, wait)).toBeTruthy()
    expect(view.getByLabelText('Código do terminal')).toBeTruthy()
  }, 20000)

  test('a connected device is disconnected from the account', async () => {
    shared()
    const view = await opened('account')
    fireEvent.click(await view.findByLabelText('Desconectar dev-01', undefined, wait))
    await waitFor(() => expect(view.queryByText('dev-01')).toBeNull(), wait)
    expect(view.getByText('MacBook-Pro')).toBeTruthy()
  }, 20000)
})

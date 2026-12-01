import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import type { DeviceInfo, DevicePairing } from '../src/api/settingsContract'
import { AccountPanel } from '../src/screens/login/Account'
import { TooltipProvider } from '../src/ui/overlay'

const wait = { timeout: 15000 }
const phone: DeviceInfo = { id: 'd-9', kind: 'mobile', name: 'Celular da Ana', created: 1, used: 1, expires: 9_999_999_999 }

afterEach(() => {
  cleanup()
  setApi(null)
})

async function opened(pairing: Partial<DevicePairing> = {}) {
  const base = mockApi({ tickMs: 0, delayMs: 0 })
  const seen = { issued: 0, dropped: 0, list: [] as DeviceInfo[] }
  setApi({
    ...base,
    me: async () => ({ mode: 'shared' as const, user: { user: 'u-ana', email: 'ana@example.com', name: '' }, admin: false }),
    devices: async () => seen.list,
    pairDevice: async () => ({ url: `https://app.example.com/connect#code-${++seen.issued}`, expiresIn: 120, secure: true, ...pairing }),
    unpairDevice: async () => void seen.dropped++,
  })
  const view = await act(async () => render(<MemoryRouter><TooltipProvider><AccountPanel /></TooltipProvider></MemoryRouter>))
  fireEvent.click(await view.findByRole('button', { name: 'Conectar celular' }, wait))
  return { view, seen }
}

describe('conectar o celular', () => {
  test('mostra o código, percebe o aparelho que entrou e o lista', async () => {
    const { view, seen } = await opened()
    expect(await view.findByRole('img', { name: 'Código para conectar o celular' }, wait)).toBeTruthy()
    seen.list = [phone]
    expect(await view.findByText('Celular da Ana conectado', undefined, wait)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Pronto' }))
    await waitFor(() => expect(view.getByText('Celular da Ana')).toBeTruthy(), wait)
    expect(seen.dropped).toBe(1)
  }, 30000)

  test('o código vencido é trocado por outro', async () => {
    const { seen } = await opened({ expiresIn: 0.2 })
    await waitFor(() => expect(seen.issued).toBeGreaterThan(1), wait)
  }, 30000)

  test('sem https diz o motivo em vez de mostrar um código que não funciona', async () => {
    const { view } = await opened({ secure: false })
    expect(await view.findByText('O celular só conecta a um endereço https.', undefined, wait)).toBeTruthy()
    expect(view.queryByRole('img', { name: 'Código para conectar o celular' })).toBeNull()
  }, 30000)
})

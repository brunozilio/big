import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import { boot, stop } from '../src/api/store'
import { AiProvidersView } from '../src/screens/settings/AiProviders'
import { percentOf, sizeText } from '../src/screens/settings/LocalModels'
import { TooltipProvider } from '../src/ui/overlay'

const wait = { timeout: 4000 }

afterEach(() => {
  cleanup()
  stop()
  setApi(null)
})

async function opened() {
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  setApi(api)
  await act(() => boot(api))
  const view = render(
    <MemoryRouter>
      <TooltipProvider>
        <AiProvidersView onConnect={() => undefined} />
      </TooltipProvider>
    </MemoryRouter>,
  )
  const list = await view.findByRole('list', { name: 'Modelos de Local' }, wait)
  const card = (key: string) => list.querySelector(`[data-local="${key}"]`) as HTMLElement
  return { api, view, card }
}

describe('local models', () => {
  test('each one is a row inside the provider card with its progress, whether it runs, or its reason', async () => {
    const { card } = await opened()
    const downloading = within(card('acme--Inkling-Mini--16GB'))
    expect(Number(downloading.getByRole('progressbar').getAttribute('aria-valuenow'))).toBeGreaterThan(0)
    expect(downloading.queryByRole('button', { name: /Continuar|Tentar/ })).toBeNull()
    expect(within(card('acme--Qwen3-8B')).getByText('Rodando')).toBeTruthy()
    expect(within(card('acme--Llama-3B')).getByText('Desligado')).toBeTruthy()
    expect(within(card('acme--Qwen3-8B')).queryByRole('progressbar')).toBeNull()
    const cut = within(card('acme--Gemma-12B'))
    expect(cut.getByRole('img', { name: /conexão caiu/ })).toBeTruthy()
    expect(cut.queryByText(/conexão caiu/)).toBeNull()
    expect(cut.getByRole('button', { name: 'Tentar Gemma-12B de novo' })).toBeTruthy()
    expect(within(card('acme--Phi-4')).getByRole('button', { name: 'Continuar Phi-4' })).toBeTruthy()
  })

  test('a stopped one continues and the reason goes away', async () => {
    const { card } = await opened()
    fireEvent.click(within(card('acme--Gemma-12B')).getByRole('button', { name: 'Tentar Gemma-12B de novo' }))
    await waitFor(() => expect(card('acme--Gemma-12B').querySelector('[data-trouble]') === null).toBe(true), wait)
    expect(card('acme--Gemma-12B').textContent).toContain('%')
  })

  test('removing asks first', async () => {
    const { view, card } = await opened()
    fireEvent.keyDown(within(card('acme--Phi-4')).getByRole('button', { name: 'Mais de Phi-4' }), { key: 'Enter' })
    fireEvent.click(await view.findByRole('menuitem', { name: 'Remover' }, wait))
    const dialog = within(await view.findByRole('dialog', { name: 'Remover Phi-4' }, wait))
    expect(card('acme--Phi-4')).toBeTruthy()
    fireEvent.click(dialog.getByRole('button', { name: 'Remover' }))
    await waitFor(() => expect(card('acme--Phi-4') === null).toBe(true), wait)
  })

  test('a provider that keeps models shows them instead of its account, or that there are none', async () => {
    const { view, card } = await opened()
    expect(card('acme--Phi-4')).toBeTruthy()
    expect(view.container.querySelector('[data-account="acct-local"]') === null).toBe(true)
    cleanup()
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi({ ...api, localModels: async () => ({ locals: [] }) })
    const bare = render(
      <MemoryRouter>
        <TooltipProvider>
          <AiProvidersView onConnect={() => undefined} />
        </TooltipProvider>
      </MemoryRouter>,
    )
    await waitFor(() => expect(bare.getByText('Nenhum modelo.')).toBeTruthy(), wait)
    expect(bare.container.querySelector('[data-account="acct-local"]') === null).toBe(true)
  })

  test('the numbers are read as people read them', () => {
    expect(percentOf({ received: 33, total: 158 } as never)).toBe(20)
    expect(percentOf({ received: 33, total: null } as never)).toBe(0)
    expect(sizeText(15_800_000_000, 'pt')).toContain('15,8')
    expect(sizeText(0, 'en')).toContain('0')
  })
})

import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import { setMe } from '../src/api/me'
import { boot, stop } from '../src/api/store'
import { tabLabel } from '../src/app/settingsNav'
import { SettingsView } from '../src/screens/settings/Settings'
import { idFor } from '../src/screens/settings/Teams'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch
const reached: string[] = []
const wait = { timeout: 8000 }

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
  setMe(null)
  setApi(null)
  globalThis.fetch = realFetch
})

async function opened() {
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  setApi(api)
  const me = await api.me()
  act(() => setMe(me))
  await act(() => boot(api))
  const view = render(
    <MemoryRouter>
      <TooltipProvider>
        <SettingsView tab="people" onTab={() => undefined} onConnect={() => undefined} />
      </TooltipProvider>
    </MemoryRouter>,
  )
  await waitFor(() => expect(view.getAllByText(/Loja/).length).toBeGreaterThan(0), wait)
  return { api, view }
}

function card(view: ReturnType<typeof render>, name: string): HTMLElement {
  const found = view.getAllByRole('listitem').find((item) => item.textContent?.startsWith(name))
  if (!found) throw new Error(`no card ${name}`)
  return found
}

describe('times rodando local', () => {
  test('o id do time sai do nome e não repete um que já existe', () => {
    expect(idFor('Pagamentos Ágeis', [])).toBe('pagamentos-ageis')
    expect(idFor('Loja', ['loja', 'loja-2'])).toBe('loja-3')
    expect(idFor('!!!', [])).toBe('time')
    expect(tabLabel('people', false)).toBe('teams')
    expect(tabLabel('people', true)).toBe('people')
  })

  test('a aba Times abre no mock, cria, entra, renomeia e exclui um time sem pessoas nem contas de serviço', async () => {
    const { api, view } = await opened()
    expect(view.getByRole('button', { name: 'Times' }).getAttribute('aria-current')).toBe('page')
    expect(view.queryByText('Ana Souza')).toBeNull()
    expect(view.queryByText('service:workflow:default')).toBeNull()
    expect(view.queryByLabelText('Login ou e-mail')).toBeNull()
    expect((within(card(view, 'Loja')).getByRole('switch') as HTMLElement).getAttribute('aria-checked')).toBe('true')
    fireEvent.change(view.getByLabelText('Nome do time'), { target: { value: 'Pagamentos' } })
    fireEvent.click(view.getByRole('button', { name: 'Criar time' }))
    await waitFor(() => expect(card(view, 'Pagamentos')).toBeTruthy(), wait)
    const joining = within(card(view, 'Pagamentos')).getByRole('switch')
    expect(joining.getAttribute('aria-checked')).toBe('false')
    fireEvent.click(joining)
    await waitFor(() => expect(within(card(view, 'Pagamentos')).getByRole('switch').getAttribute('aria-checked')).toBe('true'), wait)
    expect((await api.teams()).teams.find((team) => team.id === 'pagamentos')?.members).toEqual([{ user: 'local', role: 'member' }])
    fireEvent.click(within(card(view, 'Pagamentos')).getByRole('button', { name: 'Renomear' }))
    const renaming = view.getAllByLabelText('Nome do time')[1] as HTMLElement
    fireEvent.change(renaming, { target: { value: 'Cobrança' } })
    fireEvent.click(within(renaming.closest('form') as HTMLElement).getByRole('button', { name: 'Salvar' }))
    await waitFor(() => expect(card(view, 'Cobrança')).toBeTruthy(), wait)
    fireEvent.click(within(card(view, 'Cobrança')).getByRole('button', { name: 'Excluir' }))
    fireEvent.click(within(card(view, 'Cobrança')).getByRole('button', { name: 'Excluir o time' }))
    for (let i = 0; i < 40 && view.queryByText(/Cobrança/); i++) await act(() => new Promise((r) => setTimeout(r, 50)))
    expect(view.queryByText(/Cobrança/)).toBeNull()
    expect((await api.teams()).teams.some((team) => team.id === 'pagamentos')).toBe(false)
    expect(reached).toEqual([])
  }, 40000)
})

import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import { setMe } from '../src/api/me'
import { boot, stop } from '../src/api/store'
import { SettingsView } from '../src/screens/settings/Settings'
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
  await view.findByRole('list', { name: 'Grupos' }, wait)
  return { api, view }
}

async function pick(view: ReturnType<typeof render>, label: string, option: string) {
  fireEvent.keyDown(await view.findByRole('combobox', { name: label }, wait), { key: 'Enter' })
  fireEvent.change(await view.findByRole('textbox', { name: new RegExp(`^${label}…?$`) }, wait), { target: { value: option } })
  fireEvent.keyDown(await view.findByRole('option', { name: option }, wait), { key: 'Enter' })
}

describe('diretório', () => {
  test('no modo local cria pessoa e grupo, adiciona, troca o papel na hora e não mostra nenhum id', async () => {
    const { api, view } = await opened()
    fireEvent.click(view.getByRole('button', { name: 'Nova pessoa' }))
    fireEvent.change(view.getByLabelText('Nome'), { target: { value: 'Rita Gomes' } })
    fireEvent.click(view.getByRole('button', { name: 'Criar' }))
    expect(await view.findByRole('heading', { name: 'Rita Gomes' }, wait)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Novo grupo' }))
    fireEvent.change(view.getByRole('textbox', { name: 'Novo grupo' }), { target: { value: 'Pagamentos' } })
    fireEvent.click(view.getByRole('button', { name: 'Criar' }))
    expect(await view.findByRole('heading', { name: 'Pagamentos' }, wait)).toBeTruthy()
    expect(view.queryByText('Mover para')).toBeNull()
    await pick(view, 'Adicionar membro', 'Rita Gomes')
    await pick(view, 'Papel de Rita Gomes', 'Líder')
    await waitFor(() => expect(view.getByRole('combobox', { name: 'Papel de Rita Gomes' }).textContent).toContain('Líder'), wait)
    const directory = await api.directory()
    const made = directory.groups.find((group) => group.name === 'Pagamentos')
    expect(made?.people.map((member) => member.role)).toEqual(['lead'])
    const shown = view.container.textContent ?? ''
    for (const id of [...directory.people, ...directory.groups].map((entry) => entry.id)) expect(shown).not.toContain(id)
    expect(shown).not.toMatch(/área|time/i)
    expect(reached).toEqual([])
  }, 30000)

  test('a pessoa mostra os grupos, entra em outro e só define senha quem não vem de diretório externo', async () => {
    const { view } = await opened()
    fireEvent.click(view.getByRole('button', { name: 'Bia Lima' }))
    expect(await view.findByRole('heading', { name: 'Bia Lima' }, wait)).toBeTruthy()
    expect(view.queryByRole('button', { name: 'Definir senha' })).toBeNull()
    expect(view.getByRole('button', { name: 'Encerrar sessões' })).toBeTruthy()
    await pick(view, 'Adicionar grupo', 'Financeiro')
    await waitFor(() => expect(view.getAllByRole('list', { name: 'Grupos' })[1]?.textContent).toBe('FinanceiroLoja'), wait)
    fireEvent.click(view.getByRole('button', { name: 'Ana Souza' }))
    expect(await view.findByRole('button', { name: 'Definir senha' }, wait)).toBeTruthy()
    expect(view.queryByText('Entra com senha')).toBeNull()
  }, 30000)
})

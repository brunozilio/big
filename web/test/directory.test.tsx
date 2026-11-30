import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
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

type View = ReturnType<typeof render>

const list = (view: View, name: string) => view.getAllByRole('list', { name })[0]
const rows = (view: View, name: string) => within(list(view, name)).getAllByRole('listitem').map((row) => row.textContent ?? '')

function typed(view: View, text: string) {
  fireEvent.change(view.getByRole('searchbox', { name: 'Buscar' }), { target: { value: text } })
}

describe('diretório', () => {
  test('os formulários abrem à direita, o novo fica escolhido, cancelar volta, e o papel muda na hora, sem ids', async () => {
    const { api, view } = await opened()
    fireEvent.click(await view.findByRole('button', { name: 'Ana Souza' }, wait))
    expect(await view.findByRole('heading', { name: 'Ana Souza' }, wait)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Novo grupo' }))
    expect(view.getByRole('heading', { name: 'Novo grupo' })).toBeTruthy()
    expect(view.queryByRole('heading', { name: 'Ana Souza' })).toBeNull()
    expect(list(view, 'Grupos').parentElement?.parentElement?.querySelector('form')).toBeNull()
    fireEvent.click(view.getByRole('button', { name: 'Cancelar' }))
    expect(await view.findByRole('heading', { name: 'Ana Souza' }, wait)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Nova pessoa' }))
    fireEvent.change(view.getByLabelText('Nome'), { target: { value: 'Rita Gomes' } })
    fireEvent.click(view.getByRole('button', { name: 'Criar' }))
    expect(await view.findByRole('heading', { name: 'Rita Gomes' }, wait)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Novo grupo' }))
    fireEvent.change(view.getByLabelText('Nome'), { target: { value: 'Pagamentos' } })
    fireEvent.click(view.getByRole('button', { name: 'Criar' }))
    expect(await view.findByRole('heading', { name: 'Pagamentos' }, wait)).toBeTruthy()
    await pick(view, 'Adicionar membro', 'Rita Gomes')
    await pick(view, 'Papel de Rita Gomes', 'Líder')
    await waitFor(() => expect(view.getByRole('combobox', { name: 'Papel de Rita Gomes' }).textContent).toContain('Líder'), wait)
    const made = (await api.directoryGroups({ q: 'pagamentos' })).items[0]
    expect((await api.directoryPeople({ group: made.id })).items.map((person) => person.role)).toEqual(['lead'])
    const shown = view.container.textContent ?? ''
    expect(shown).not.toMatch(/\b[gu]-[a-z0-9]|área|\btimes?\b/i)
    expect(reached).toEqual([])
  }, 30000)

  test('uma busca só filtra grupos e pessoas, sem acento nem maiúscula, e mantém o escolhido', async () => {
    const { view } = await opened()
    fireEvent.click(await view.findByRole('button', { name: 'Ana Souza' }, wait))
    expect(await view.findByRole('heading', { name: 'Ana Souza' }, wait)).toBeTruthy()
    expect(view.getAllByRole('searchbox')).toHaveLength(1)
    typed(view, 'CONCEICAO')
    await waitFor(() => expect(rows(view, 'Pessoas')).toHaveLength(20), wait)
    expect(view.getAllByText('Nada encontrado')).toHaveLength(1)
    expect(view.getByRole('heading', { name: 'Ana Souza' })).toBeTruthy()
    typed(view, 'operacoes')
    await waitFor(() => expect(rows(view, 'Grupos')).toEqual(['Operações Centro', 'Operações Leste', 'Operações Norte', 'Operações Oeste', 'Operações Sul']), wait)
    typed(view, 'joao.leal@')
    await waitFor(() => expect(view.getAllByRole('button', { name: 'João Leal' })).toHaveLength(1), wait)
    typed(view, '')
    await waitFor(() => expect(rows(view, 'Pessoas')).toHaveLength(50), wait)
  }, 30000)

  test('cada lista carrega a próxima página ao rolar, sem repetir, e não mostra contagem', async () => {
    const { view } = await opened()
    await waitFor(() => expect(rows(view, 'Grupos')).toHaveLength(50), wait)
    expect(rows(view, 'Grupos')).toContain('Engenharia')
    expect(rows(view, 'Pessoas')).toHaveLength(50)
    fireEvent.scroll(list(view, 'Grupos'))
    await waitFor(() => expect(rows(view, 'Grupos')).toHaveLength(63), wait)
    expect(rows(view, 'Pessoas')).toHaveLength(50)
    fireEvent.scroll(list(view, 'Pessoas'))
    await waitFor(() => expect(rows(view, 'Pessoas')).toHaveLength(100), wait)
    expect(new Set(rows(view, 'Pessoas')).size).toBe(100)
    fireEvent.click(view.getByRole('button', { name: 'Engenharia' }))
    await waitFor(() => expect(rows(view, 'Membros')).toHaveLength(50), wait)
    fireEvent.scroll(list(view, 'Membros'))
    await waitFor(() => expect(rows(view, 'Membros')).toHaveLength(100), wait)
  }, 30000)

  test('uma resposta atrasada de uma busca antiga não aparece', async () => {
    const { api, view } = await opened()
    await waitFor(() => expect(rows(view, 'Pessoas')).toHaveLength(50), wait)
    const real = api.directoryPeople
    let release: () => void = () => undefined
    let held = 0
    api.directoryPeople = async (ask) => {
      const answer = await real(ask)
      if (ask.q === 'ana s') {
        held += 1
        await new Promise<void>((resolve) => (release = resolve))
      }
      return answer
    }
    typed(view, 'ana s')
    await waitFor(() => expect(held).toBe(1), wait)
    typed(view, 'bia lima')
    await waitFor(() => expect(rows(view, 'Pessoas')).toHaveLength(1), wait)
    await act(async () => {
      release()
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    expect(rows(view, 'Pessoas').join()).toContain('Bia Lima')
    expect(rows(view, 'Pessoas').join()).not.toContain('Ana Souza')
  }, 30000)

  test('as setas andam pela lista', async () => {
    const { view } = await opened()
    await waitFor(() => expect(rows(view, 'Grupos')).toHaveLength(50), wait)
    const first = within(list(view, 'Grupos')).getAllByRole('button')
    first[0].focus()
    fireEvent.keyDown(first[0], { key: 'ArrowDown' })
    expect(document.activeElement).toBe(first[1])
    fireEvent.keyDown(first[1], { key: 'Home' })
    expect(document.activeElement).toBe(first[0])
  }, 30000)

  test('a pessoa mostra os grupos em páginas, entra em outro e só define senha quem não vem de diretório externo', async () => {
    const { api, view } = await opened()
    fireEvent.click(await view.findByRole('button', { name: 'Bia Lima' }, wait))
    expect(await view.findByRole('button', { name: 'Encerrar sessões' }, wait)).toBeTruthy()
    expect(view.queryByRole('button', { name: 'Definir senha' })).toBeNull()
    await pick(view, 'Adicionar grupo', 'Financeiro')
    await waitFor(() => expect(view.getAllByRole('list', { name: 'Grupos' })[1]?.textContent).toBe('FinanceiroLoja'), wait)
    fireEvent.click(view.getByRole('button', { name: 'Ana Souza' }))
    expect(await view.findByRole('button', { name: 'Definir senha' }, wait)).toBeTruthy()
    const caio = await api.directoryGroups({ person: 'u-caio' })
    expect([caio.items.length, caio.next === null]).toEqual([50, false])
  }, 30000)
})

import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { above, areaPath, heldBy, wouldLoop } from '../src/api/directoryModel'
import { mockApi } from '../src/api/mock'
import { setMe } from '../src/api/me'
import type { DirectoryArea } from '../src/api/settingsContract'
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
  await view.findByRole('tree', { name: 'Áreas' }, wait)
  return { api, view }
}

async function pick(view: ReturnType<typeof render>, label: string, option: string) {
  fireEvent.keyDown(await view.findByRole('combobox', { name: label }, wait), { key: 'Enter' })
  fireEvent.change(await view.findByRole('textbox', { name: label }, wait), { target: { value: option } })
  fireEvent.keyDown(await view.findByRole('option', { name: option }, wait), { key: 'Enter' })
}

function area(id: string, parent: string | null, people: string[] = [], areas: string[] = []): DirectoryArea {
  return { id, name: id.toUpperCase(), parent, people: people.map((person) => ({ person, role: 'member' })), areas, grantsTo: [] }
}

describe('diretório', () => {
  test('quem está numa área de dentro conta nas de fora, e uma área não entra nela mesma', () => {
    const areas = [area('eng', null), area('pag', 'eng', ['rita']), area('plantao', null, [], ['pag'])]
    expect(above(areas, 'pag')).toEqual(['eng', 'plantao'])
    expect(heldBy(areas, 'rita')).toEqual([{ area: 'pag', via: null }, { area: 'eng', via: 'pag' }, { area: 'plantao', via: 'pag' }])
    expect(wouldLoop(areas, 'eng', 'pag')).toBe(true)
    expect(wouldLoop(areas, 'pag', 'pag')).toBe(true)
    expect(wouldLoop(areas, 'plantao', 'eng')).toBe(false)
    expect(areaPath(areas, 'pag')).toBe('ENG / PAG')
  })

  test('no modo local cria uma pessoa, aninha uma área, põe a pessoa nela e não mostra nenhum id', async () => {
    const { api, view } = await opened()
    fireEvent.click(view.getByRole('button', { name: 'Nova pessoa' }))
    fireEvent.change(view.getByLabelText('Nome'), { target: { value: 'Rita Gomes' } })
    fireEvent.click(view.getByRole('button', { name: 'Criar' }))
    expect(await view.findByRole('heading', { name: 'Rita Gomes' }, wait)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: /Engenharia/ }))
    fireEvent.click(await view.findByRole('button', { name: 'Nova área em Engenharia' }, wait))
    fireEvent.change(view.getByLabelText('Nova área em Engenharia'), { target: { value: 'Pagamentos' } })
    fireEvent.click(view.getByRole('button', { name: 'Criar' }))
    expect(await view.findByRole('heading', { name: 'Pagamentos' }, wait)).toBeTruthy()
    expect(view.getByText('Em Engenharia')).toBeTruthy()
    await pick(view, 'Adicionar membro a Pagamentos', 'Rita Gomes')
    await waitFor(() => expect(view.getByRole('list', { name: 'Membros' }).textContent).toContain('Rita Gomes'), wait)
    fireEvent.click(view.getAllByRole('button', { name: 'Rita Gomes' })[0])
    await waitFor(() => expect(view.getByRole('list', { name: 'Áreas' }).textContent).toContain('Engenharia / Pagamentos'), wait)
    expect(view.getByText('por Engenharia / Pagamentos')).toBeTruthy()
    const directory = await api.directory()
    const rita = directory.people.find((person) => person.name === 'Rita Gomes')
    const engineering = directory.areas.find((entry) => entry.name === 'Engenharia')
    expect(rita?.areas.map((held) => held.area)).toContain(engineering?.id ?? '-')
    const shown = view.container.textContent ?? ''
    for (const id of [...directory.people.map((person) => person.id), ...directory.areas.map((entry) => entry.id)]) expect(shown).not.toContain(id)
    expect(reached).toEqual([])
  }, 30000)

  test('mover uma área para dentro de uma área dela é recusado', async () => {
    const { api } = await opened()
    const directory = await api.directory()
    const engineering = directory.areas.find((entry) => entry.name === 'Engenharia')?.id ?? ''
    const store = directory.areas.find((entry) => entry.name === 'Loja')?.id ?? ''
    await expect(api.editArea(engineering, { parent: store })).rejects.toThrow()
    await expect(api.addAreaArea(store, engineering)).rejects.toThrow()
    const grouped = await api.addAreaArea(engineering, directory.areas.find((entry) => entry.name === 'Financeiro')?.id ?? '')
    expect(grouped.people.find((person) => person.name === 'Caio Prado')?.areas.map((held) => held.via)).toContain('a-financeiro')
  })
})

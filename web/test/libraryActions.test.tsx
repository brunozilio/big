import { afterEach, describe, expect, test } from 'bun:test'
import { cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import type { Api, LibraryItem } from '../src/api/contract'
import { httpApi } from '../src/api/http'
import { mockApi } from '../src/api/mock'
import { mockLibrary, stepsOf } from '../src/api/mock/library'
import { LibraryView } from '../src/screens/settings/Library'
import { TooltipProvider } from '../src/ui/overlay'

afterEach(() => {
  cleanup()
  setApi(null)
  localStorage.clear()
  document.body.innerHTML = ''
})

const PROPOSED = 'agents/editor.ts'
const APPROVED = 'agents/writer.ts'

function serve() {
  const library = mockLibrary()
  const acted: { path: string; action: string }[] = []
  const declared = (item: LibraryItem): LibraryItem => (item.path === PROPOSED ? { ...item, actions: [{ key: 'approve', label: 'Aprovar', hint: 'Entra no banco' }] } : item)
  const api = {
    library: async () => library.list(),
    libraryItem: async (path: string) => declared(library.shown(path)),
    saveLibraryItem: async (path: string, change: Parameters<typeof library.save>[1]) => declared(library.save(path, change)),
    outlineLibrary: async (_path: string, source: string) => stepsOf(source),
    actLibrary: async (path: string, action: string) => {
      acted.push({ path, action })
      return library.shown(APPROVED)
    },
  } as unknown as Api
  setApi(api)
  return { acted, library }
}

const show = (at: string) => render(<MemoryRouter initialEntries={[at]}><TooltipProvider><LibraryView /></TooltipProvider></MemoryRouter>)

describe('ações declaradas pelo conteúdo', () => {
  test('um item mostra as ações que o conteúdo declara e agir pode levar a outro caminho', async () => {
    const { acted } = serve()
    show(`/settings/library?item=${PROPOSED}`)
    const panel = await within(document.body).findByRole('dialog', { name: 'Editor' })
    const approve = within(panel).getByRole('button', { name: 'Aprovar' })
    expect(approve.getAttribute('title')).toBe('Entra no banco')
    fireEvent.click(approve)
    await waitFor(() => expect(acted).toEqual([{ path: PROPOSED, action: 'approve' }]))
    await within(document.body).findByRole('dialog', { name: 'Writer' })
    expect(within(document.body).queryByRole('button', { name: 'Aprovar' })).toBeNull()
  })

  test('com alterações por salvar, agir salva antes', async () => {
    const { acted, library } = serve()
    show(`/settings/library?item=${PROPOSED}`)
    const panel = await within(document.body).findByRole('dialog', { name: 'Editor' })
    fireEvent.change(within(panel).getByRole('textbox', { name: 'Nome' }), { target: { value: 'Planejador' } })
    fireEvent.click(within(panel).getByRole('button', { name: 'Aprovar' }))
    await waitFor(() => expect(acted).toHaveLength(1))
    expect(library.shown(PROPOSED).title).toBe('Planejador')
  })

  test('salvar o que outra pessoa já mudou mostra o aviso e não apaga a mudança dela', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi(api)
    show(`/settings/library?item=${PROPOSED}`)
    const panel = await within(document.body).findByRole('dialog', { name: 'Editor' })
    const opened = await api.libraryItem(PROPOSED)
    await api.saveLibraryItem(PROPOSED, { values: { label: 'De outra pessoa' }, body: null }, opened.revision)
    fireEvent.change(within(panel).getByRole('textbox', { name: 'Nome' }), { target: { value: 'Meu' } })
    fireEvent.click(within(panel).getByRole('button', { name: /Salvar/ }))
    await within(panel).findByText('Outra pessoa mudou isto. Confira e salve de novo.')
    expect((await api.libraryItem(PROPOSED)).title).toBe('De outra pessoa')
  })

  test('a revisão que a tela leu vai em cada gravação', async () => {
    const asked: { url: string; body: string | null }[] = []
    const fetcher = async (url: string, init?: RequestInit) => {
      asked.push({ url, body: typeof init?.body === 'string' ? init.body : null })
      return new Response('{}', { headers: { 'content-type': 'application/json' } })
    }
    const http = httpApi(fetcher as never)
    await http.saveLibraryItem(PROPOSED, { source: 'x' }, 7)
    await http.actLibrary(PROPOSED, 'approve', 8)
    await http.restoreLibraryItem(PROPOSED, 9)
    expect(JSON.parse(asked[0].body ?? '{}').revision).toBe(7)
    expect(JSON.parse(asked[1].body ?? '{}').revision).toBe(8)
    expect(asked[2].url).toContain('revision=9')
  })
})

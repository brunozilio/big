import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { httpApi } from '../src/api/http'
import { can, setMe } from '../src/api/me'
import { mockApi } from '../src/api/mock'
import { boot, stop } from '../src/api/store'
import { SETTINGS_ROUTES, type Me, type MemoryTree } from '../src/api/settingsContract'
import { tabShown, type SettingsTab } from '../src/app/settingsNav'
import { ItemPage } from '../src/screens/items/ItemModal'
import { MemoryView } from '../src/screens/settings/Memory'
import { SettingsView } from '../src/screens/settings/Settings'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch
const reached: string[] = []
const wait = { timeout: 8000 }
const shared: Me = { mode: 'shared', user: { user: 'local', email: 'voce@empresa.com', name: 'Você' }, admin: true, roles: ['admin'], grants: ['use', 'author', 'admin'] }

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
  document.body.innerHTML = ''
})

async function opened(tab: SettingsTab) {
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  setApi(api)
  act(() => setMe(shared))
  await act(() => boot(api))
  const view = render(
    <MemoryRouter>
      <TooltipProvider>
        <SettingsView tab={tab} onTab={() => undefined} onConnect={() => undefined} />
      </TooltipProvider>
    </MemoryRouter>,
  )
  return { api, view }
}

describe('auditoria', () => {
  test('lista, abre o detalhe e carrega mais no modo mock', async () => {
    const { view } = await opened('audit')
    expect(await view.findByText(/Cadeia íntegra/, {}, wait)).toBeTruthy()
    const rows = () => view.container.querySelectorAll('li > button[aria-expanded]')
    await waitFor(() => expect(rows().length).toBe(50), wait)
    fireEvent.click(rows()[0] as Element)
    expect(view.container.textContent).toContain('hash')
    fireEvent.click(view.getByRole('button', { name: 'Carregar mais' }))
    await waitFor(() => expect(rows().length).toBe(96), wait)
    expect(reached).toEqual([])
  }, 20000)

  test('uma falha aparece na tela em vez de lista vazia', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi({ ...api, audit: () => Promise.reject(new Error('sem acesso')) })
    const { AuditView } = await import('../src/screens/settings/Audit')
    const view = render(<TooltipProvider><AuditView /></TooltipProvider>)
    expect((await view.findByRole('alert', {}, wait)).textContent).toBeTruthy()
    expect(view.queryByText('Nenhum registro')).toBeNull()
  }, 20000)

  test('só o administrador vê a aba', () => {
    expect(tabShown('audit', false)).toBe(false)
    expect(tabShown('audit', true)).toBe(true)
  })

  test('a exportação pede texto e mostra o erro do servidor', async () => {
    const calls: string[] = []
    let status = 200
    const api = httpApi((path) => {
      calls.push(path)
      return Promise.resolve(new Response(status === 200 ? '{"seq":1}\n' : '{"error":{"code":"admin_only","message":"Só um administrador."}}', { status }))
    })
    expect(await api.auditExport({ agent: 'dev' })).toBe('{"seq":1}\n')
    expect(calls[0]).toBe('/api/admin/audit/export?agent=dev')
    status = 403
    await expect(api.auditExport({})).rejects.toThrow('Só um administrador.')
  })
})

describe('papéis', () => {
  test('quem só usa não vê a biblioteca, quem é autor vê', () => {
    const member: Me = { ...shared, admin: false, roles: ['member'], grants: ['use'] }
    expect(can(member, 'author')).toBe(false)
    expect(can({ ...member, grants: ['use', 'author'] }, 'author')).toBe(true)
    expect(tabShown('library', false, false)).toBe(false)
    expect(tabShown('library', false, true)).toBe(true)
    expect(tabShown('permissions', false, true)).toBe(false)
  })

  test('o admin troca o papel de uma pessoa no diretório', async () => {
    const { api, view } = await opened('people')
    fireEvent.click(await view.findByRole('button', { name: 'Caio Prado' }, wait))
    const role = await view.findByRole('combobox', { name: 'Papel' }, wait)
    expect(role.textContent).toContain('Padrão (member)')
    fireEvent.keyDown(role, { key: 'Enter' })
    const author = await view.findByRole('option', { name: /author/ }, wait)
    fireEvent.keyDown(author, { key: 'Enter' })
    await waitFor(async () => expect((await api.directoryPerson('u-caio')).standing?.assigned).toEqual(['author']), wait)
    await waitFor(() => expect(view.getByRole('combobox', { name: 'Papel' }).textContent).toContain('author'), wait)
    expect(reached).toEqual([])
  }, 20000)

  test('quem entra pelo SSO mostra o papel sem seletor nem senha', async () => {
    const { api, view } = await opened('people')
    fireEvent.click(await view.findByRole('button', { name: 'Bia Lima' }, wait))
    expect(await view.findByText('· SSO', {}, wait)).toBeTruthy()
    expect(view.getByText('author')).toBeTruthy()
    expect(view.queryByRole('combobox', { name: 'Papel' })).toBeNull()
    expect(view.queryByRole('button', { name: 'Definir senha' })).toBeNull()
    await expect(api.assignRoles('u-bia', ['admin'])).rejects.toThrow(/SSO/)
  }, 20000)

  test('o papel vai ao servidor pela rota da pessoa', async () => {
    const sent: { path: string; init?: RequestInit }[] = []
    const api = httpApi((path, init) => {
      sent.push({ path, init })
      return Promise.resolve(new Response('', { status: 204 }))
    })
    await api.assignRoles('p 1', ['author'])
    expect([sent[0]?.path, sent[0]?.init?.method, sent[0]?.init?.body]).toEqual([SETTINGS_ROUTES.personRoles('p 1'), 'PUT', '{"roles":["author"]}'])
  })
})

describe('memória de fora', () => {
  test('mostra a origem e expurga tudo que veio dela no modo mock', async () => {
    const { api, view } = await opened('memory')
    const [first] = await view.findAllByLabelText(/^Expurgar:/, {}, wait)
    expect(view.getAllByText('de Atendimento').length).toBeGreaterThan(0)
    expect(view.queryByLabelText('Expurgar: Responder sempre em português.')).toBeNull()
    fireEvent.keyDown(first as Element, { key: 'Enter' })
    expect(await view.findByText('Apaga de vez, sem restaurar', {}, wait)).toBeTruthy()
    const before = outside(await api.memories())
    fireEvent.click(await view.findByRole('menuitem', { name: 'Tudo que veio de Atendimento' }))
    await waitFor(async () => expect(outside(await api.memories())).toBeLessThan(before), wait)
    expect(reached).toEqual([])
  }, 20000)

  test('expurgar só uma memória manda o lugar e o id', async () => {
    const tree: MemoryTree = { global: { memories: [{ id: 3, kind: 'semantic', text: 'de fora', tags: [], lineage: { trust: 'external', sources: ['Painel'] } }], forgotten: [] }, applications: [] }
    const posts: unknown[] = []
    setApi(
      httpApi((_, init) => {
        if (init?.method === 'POST') posts.push(JSON.parse(String(init.body)))
        return Promise.resolve(new Response(JSON.stringify(tree), { status: 200 }))
      }),
    )
    const view = render(<TooltipProvider><MemoryView /></TooltipProvider>)
    const global = await view.findByRole('list', { name: 'Global' })
    fireEvent.keyDown(within(global).getByLabelText('Expurgar: de fora'), { key: 'Enter' })
    fireEvent.click(await view.findByRole('menuitem', { name: 'Só esta memória' }))
    await waitFor(() => expect(posts).toEqual([{ shelf: { scope: 'global' }, edit: { op: 'purge', id: 3 } }]))
  })
})

function outside(tree: MemoryTree): number {
  const shelves = [tree.global, ...tree.applications, ...tree.applications.flatMap((application) => application.repositories)]
  return shelves.flatMap((shelf) => shelf.memories).filter((memory) => memory.lineage?.trust === 'external').length
}

describe('parar agora', () => {
  test('aparece no item que tem agente rodando e para o item', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi(api)
    await act(() => boot(api))
    const items = await api.items()
    const running = items.find((it) => !it.doneAt && (it.running ?? []).length > 0)
    const idle = items.find((it) => !it.doneAt && (it.running ?? []).length === 0)
    if (!running || !idle) throw new Error('o mock precisa dos dois casos')
    const menu = async (it: typeof running) => {
      const view = render(<MemoryRouter><TooltipProvider><ItemPage it={it} step={it.current} onStep={() => undefined} onClose={() => undefined} onConnect={() => undefined} /></TooltipProvider></MemoryRouter>)
      fireEvent.keyDown(view.getByRole('button', { name: 'Mais ações' }), { key: 'Enter' })
      await view.findByRole('menuitem', { name: 'Cancelar item' }, wait)
      return view
    }
    const quiet = await menu(idle)
    expect(quiet.queryByRole('menuitem', { name: 'Parar agora' })).toBeNull()
    cleanup()
    const view = await menu(running)
    fireEvent.click(view.getByRole('menuitem', { name: 'Parar agora' }))
    await waitFor(async () => expect((await api.items()).some((it) => it.id === running.id)).toBe(false), wait)
  }, 20000)
})

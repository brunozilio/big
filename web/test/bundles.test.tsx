import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, render, renderHook, waitFor } from '@testing-library/react'
import { setApi } from '../src/api'
import type { Api, HumanInput, Item, NewItem } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { boot, stop } from '../src/api/store'
import { ItemsView } from '../src/screens/items/ItemsView'
import { grouping, movable, usePackageBoard } from '../src/screens/items/packages/board'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch
const reached: string[] = []
const wait = { timeout: 4000 }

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
  setApi(null)
  globalThis.fetch = realFetch
})

async function opened(api: Api) {
  setApi(api)
  await act(() => boot(api))
  return render(
    <TooltipProvider>
      <ItemsView onOpen={() => undefined} onConnect={() => undefined} fresh={null} />
    </TooltipProvider>,
  )
}

describe('pacotes declarados pelo workflow', () => {
  test('com um workflow que agrupa, a lista oferece montar pacote, sem ir ao servidor', async () => {
    const view = await opened(mockApi({ tickMs: 0, delayMs: 0 }))
    await waitFor(() => expect(view.queryAllByRole('button', { name: /Montar pacote/ })).toHaveLength(1), wait)
    expect(reached).toEqual([])
  })

  test('sem workflow que agrupa, montar pacote some e a lista abre normalmente', async () => {
    const api: Api = { ...mockApi({ tickMs: 0, delayMs: 0 }), groupingWorkflow: async () => ({ workflow: null, commands: null }) }
    const view = await opened(api)
    await waitFor(() => expect(view.queryAllByRole('button', { name: /Arquivadas/ })).toHaveLength(1), wait)
    await act(() => new Promise((resolve) => setTimeout(resolve, 20)))
    expect(view.queryByRole('button', { name: /Montar pacote/ })).toBeNull()
    expect(reached).toEqual([])
  })

  test('o item do workflow que agrupa vira grupo pelo que o servidor diz, não pelo nome', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    const { workflow } = await api.groupingWorkflow()
    expect(workflow).not.toBeNull()
    const base: NewItem = { text: 'Entrega', issue: null, model: 'auto', effort: 'medium', fast: false, attachments: [] }
    const bundle = await api.createItem({ ...base, workflow: workflow ?? undefined })
    const plain = await api.createItem(base)
    expect(bundle.groups).toEqual({ link: 'link', unlink: 'unlink' })
    expect(grouping(bundle)).toBe(true)
    expect(grouping(plain)).toBe(false)
    expect(grouping({ ...plain, workflow: workflow ?? '', groups: null })).toBe(false)
    expect(movable({ ...plain, group: 'delivered' }, true)).toBe(true)
    expect(movable({ ...bundle, group: 'delivered' }, true)).toBe(false)
  })

  test('mover um item entre pacotes usa os comandos que cada workflow declara', async () => {
    const sent: [string, HumanInput][] = []
    const base = mockApi({ tickMs: 0, delayMs: 0 })
    const api: Api = {
      ...base,
      groupingWorkflow: async () => ({ workflow: 'gathers', commands: { link: 'join', unlink: 'leave' } }),
      input: async (item, _step, input) => void sent.push([item, input]),
    }
    setApi(api)
    const pack = (id: string, link: string, unlink: string) => ({ id, workflow: 'gathers', current: 'release', groups: { link, unlink }, links: [] }) as unknown as Item
    const from = pack('p1', 'join', 'leave')
    const to = pack('p2', 'attach', 'detach')
    const { result } = renderHook(() => usePackageBoard([from, to]))
    await waitFor(() => expect(result.current.bundles).toBe(true))
    act(() => result.current.move(to, 'm1', 'p1'))
    await waitFor(() => expect(sent).toHaveLength(2))
    expect(sent).toEqual([['p1', { action: 'leave', payload: { item: 'm1' } }], ['p2', { action: 'attach', payload: { item: 'm1' } }]])
    expect(reached).toEqual([])
  })

  test('o workflow que agrupa e o pacote montado seguem a aplicação escolhida', async () => {
    const asked: (string | null | undefined)[] = []
    const created: NewItem[] = []
    const base = mockApi({ tickMs: 0, delayMs: 0 })
    const api: Api = {
      ...base,
      groupingWorkflow: async (application) => {
        asked.push(application)
        return application === 'loja' ? { workflow: 'own', commands: { link: 'add', unlink: 'drop' } } : { workflow: null, commands: null }
      },
      createItem: async (input) => {
        created.push(input)
        return base.createItem(input)
      },
    }
    setApi(api)
    const { result, rerender } = renderHook(({ application }) => usePackageBoard([], application), { initialProps: { application: null as string | null } })
    await waitFor(() => expect(asked).toEqual([null]))
    expect(result.current.bundles).toBe(false)
    rerender({ application: 'loja' })
    await waitFor(() => expect(result.current.bundles).toBe(true))
    expect(asked).toEqual([null, 'loja'])
    act(() => result.current.open())
    void result.current.build('Entrega', 'auto')
    await waitFor(() => expect(created).toHaveLength(1))
    expect(created[0]).toMatchObject({ application: 'loja', workflow: 'own' })
    expect(reached).toEqual([])
  })

  test('no modo mock, o workflow que agrupa segue a aplicação e o pacote dela só existe nela', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    const shared = await api.groupingWorkflow()
    const own = await api.groupingWorkflow('app-checkout')
    expect(await api.groupingWorkflow('app-sumida')).toEqual(shared)
    expect(own.workflow).not.toBe(shared.workflow)
    expect(own.commands).not.toEqual(shared.commands)
    const base: NewItem = { text: 'Entrega', issue: null, model: 'auto', effort: 'medium', fast: false, attachments: [] }
    const bundle = await api.createItem({ ...base, application: 'app-checkout', workflow: own.workflow ?? undefined })
    expect(bundle.groups).toEqual(own.commands)
    const elsewhere = await api.createItem({ ...base, application: 'app-checkout', workflow: shared.workflow ?? undefined })
    expect(elsewhere.groups).toEqual(shared.commands)
    await expect(api.createItem({ ...base, workflow: own.workflow ?? undefined })).rejects.toThrow()
    setApi(api)
    const { result } = renderHook(() => usePackageBoard([], 'app-checkout'))
    await waitFor(() => expect(result.current.bundles).toBe(true))
    expect(reached).toEqual([])
  })

  test('no modo mock, o workflow próprio vem da pasta dos repositórios da aplicação', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    const shared = await api.groupingWorkflow()
    const own = await api.groupingWorkflow('app-checkout')
    const checkout = (await api.applications()).find((application) => application.id === 'app-checkout')
    if (!checkout) throw new Error('a aplicação Checkout do mock')
    const folder = checkout.repositories[0]?.directory ?? ''
    const copy = await api.createApplication({ name: 'Outra loja', repositories: [{ id: 'r-outra', directory: folder, run: [], verify: [] }] })
    expect(await api.groupingWorkflow(copy.id)).toEqual(own)
    const base: NewItem = { text: 'Entrega', issue: null, model: 'auto', effort: 'medium', fast: false, attachments: [] }
    const made = await api.createItem({ ...base, application: copy.id, workflow: own.workflow ?? undefined })
    expect(made.groups).toEqual(own.commands)
    const trimmed = await api.saveApplication({ ...checkout, repositories: checkout.repositories.slice(1) })
    expect(trimmed.repositories.some((repository) => repository.directory === folder)).toBe(false)
    expect(await api.groupingWorkflow('app-checkout')).toEqual(shared)
    await expect(api.createItem({ ...base, application: 'app-checkout', workflow: own.workflow ?? undefined })).rejects.toThrow()
    setApi(api)
    const { result } = renderHook(() => usePackageBoard([], copy.id))
    await waitFor(() => expect(result.current.bundles).toBe(true))
    expect(reached).toEqual([])
  })
})

import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, render, waitFor } from '@testing-library/react'
import { setApi } from '../src/api'
import type { Api, NewItem } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { boot, stop } from '../src/api/store'
import { ItemsView } from '../src/screens/items/ItemsView'
import { grouping, movable } from '../src/screens/items/packages/board'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch
const reached: string[] = []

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
    await waitFor(() => expect(view.getByRole('button', { name: /Montar pacote/ })).toBeTruthy())
    expect(reached).toEqual([])
  })

  test('sem workflow que agrupa, montar pacote some e a lista abre normalmente', async () => {
    const api: Api = { ...mockApi({ tickMs: 0, delayMs: 0 }), groupingWorkflow: async () => ({ workflow: null }) }
    const view = await opened(api)
    await waitFor(() => expect(view.getByRole('button', { name: /Arquivadas/ })).toBeTruthy())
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
    expect(bundle.groups).toBe(true)
    expect(grouping(bundle)).toBe(true)
    expect(grouping(plain)).toBe(false)
    expect(grouping({ ...plain, workflow: workflow ?? '', groups: false })).toBe(false)
    expect(movable({ ...plain, group: 'delivered' }, true)).toBe(true)
    expect(movable({ ...bundle, group: 'delivered' }, true)).toBe(false)
  })
})

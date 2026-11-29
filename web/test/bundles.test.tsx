import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { cleanup } from '@testing-library/react'
import { setApi } from '../src/api'
import type { NewItem } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { stop } from '../src/api/store'
import { grouping } from '../src/screens/items/grouping'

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

describe('grupos declarados pelo workflow', () => {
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
    expect(reached).toEqual([])
  })
})

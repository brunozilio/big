import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { setApi } from '../src/api'
import { httpApi } from '../src/api/http'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { listingOf, TeamsView } from '../src/screens/settings/Teams'

const realFetch = globalThis.fetch

beforeEach(() => setApi(httpApi()))

afterEach(() => {
  setApi(null)
  cleanup()
  globalThis.fetch = realFetch
})

interface Call {
  method: string
  path: string
  body?: unknown
}

function serve(listing: unknown): Call[] {
  const calls: Call[] = []
  globalThis.fetch = (async (path: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET'
    calls.push({ method, path: String(path), body: init?.body ? JSON.parse(String(init.body)) : undefined })
    return new Response(JSON.stringify(method === 'GET' ? listing : {}), { status: 200, headers: { 'content-type': 'application/json' } })
  }) as typeof fetch
  return calls
}

const LISTING = {
  teams: [
    { id: 'a', name: 'Time A', members: [{ user: 'ana', role: 'lead' }], grantsTo: [] },
    { id: 'b', name: 'Time B', members: [], grantsTo: [] },
  ],
  serviceAccounts: [{ key: 'service:workflow:default', owner: 'org' }],
}

describe('times', () => {
  test('uma resposta sem times vira uma lista vazia', () => {
    expect(listingOf({} as never)).toEqual({ teams: [], serviceAccounts: [] })
    expect(listingOf(null).teams).toEqual([])
    expect(listingOf({ teams: [{ id: 'a', name: 'A' } as never] }).teams[0]).toEqual({ id: 'a', name: 'A', members: [], grantsTo: [] })
  })

  test('mostra membros, compartilha com outro time e troca o dono da conta', async () => {
    const calls = serve(LISTING)
    const view = render(<TeamsView />)
    expect((await view.findAllByText('Time A', { exact: false })).length).toBeGreaterThan(0)
    expect(view.getAllByText(/ana/).length).toBeGreaterThan(0)
    const share = view.getAllByRole('combobox').find((box) => box.textContent?.includes('Time B') && !box.textContent?.includes('Time A'))
    expect(share).toBeTruthy()
    await act(async () => {
      fireEvent.change(share as HTMLElement, { target: { value: 'b' } })
    })
    const form = (share as HTMLElement).closest('form') as HTMLFormElement
    await act(async () => {
      fireEvent.submit(form)
    })
    expect(calls.some((call) => call.method === 'PUT' && call.path.endsWith('/api/teams/a/grants/b'))).toBe(true)
    const owner = view.getAllByRole('combobox').find((box) => (box as HTMLSelectElement).value === 'org') as HTMLElement
    await act(async () => {
      fireEvent.change(owner, { target: { value: 'team:a' } })
    })
    const assigned = calls.find((call) => call.method === 'PUT' && call.path.endsWith('/api/admin/service-accounts'))
    expect(assigned?.body).toEqual({ key: 'service:workflow:default', owner: 'team:a' })
  })
})

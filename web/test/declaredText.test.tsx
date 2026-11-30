import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, render, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import type { SessionEvent } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { boot, stop } from '../src/api/store'
import { Transcript } from '../src/chat/ChatView'
import { groupName } from '../src/i18n/server'
import { forgetLoaded, loadPlugins } from '../src/plugins/load'
import { resetPlugins } from '../src/plugins/registry'
import { SettingsView } from '../src/screens/settings/Settings'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch
const reached: string[] = []
const wait = { timeout: 4000 }

beforeEach(async () => {
  reached.length = 0
  resetPlugins()
  forgetLoaded()
  globalThis.fetch = (async (path: string) => {
    reached.push(String(path))
    return new Response('{}', { status: 500 })
  }) as typeof fetch
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  setApi(api)
  await act(() => boot(api))
})

afterEach(() => {
  cleanup()
  stop()
  setApi(null)
  resetPlugins()
  forgetLoaded()
  globalThis.fetch = realFetch
})

const settings = (tab: 'connections' | 'appearance') =>
  render(
    <MemoryRouter>
      <TooltipProvider>
        <SettingsView tab={tab} onTab={() => undefined} onConnect={() => undefined} />
      </TooltipProvider>
    </MemoryRouter>,
  )

const plan = { type: 'plan', id: 'p', at: '2026-11-24T13:46:53Z', text: '# Troca\n\n## Passos\n1. Um\n2. Dois\n\n## Riscos\n- Fila parada\n- Conta errada', resolution: 'approved', agent: null } as unknown as SessionEvent

const transcript = () => render(<TooltipProvider><Transcript events={[plan]} running={false} respond={() => Promise.resolve()} /></TooltipProvider>)

describe('textos declarados pelo conteúdo', () => {
  test('o grupo mostra o nome que um conector dele declara; sem nome, mostra o próprio id', () => {
    const providers = [{ group: 'a' }, { group: 'a', groupLabel: 'Alfa' }, { group: 'b', groupLabel: null }]
    expect(groupName(providers, 'a')).toBe('Alfa')
    expect(groupName(providers, 'b')).toBe('b')
  })

  test('no modo mock, as conexões aparecem pelo nome do grupo, sem ir ao servidor', async () => {
    const view = settings('connections')
    await waitFor(() => expect(view.getByRole('heading', { name: 'Customização' })).toBeTruthy(), wait)
    expect(view.queryByRole('heading', { name: 'customization' })).toBeNull()
    expect(reached).toEqual([])
  })

  test('no modo mock, um módulo mostra do jeito dele a seção do plano que reconhece', async () => {
    await loadPlugins()
    const view = transcript()
    expect(view.getByText('Riscos vistos pelo módulo')).toBeTruthy()
    expect(view.getByText('Fila parada · Conta errada')).toBeTruthy()
    expect(view.getByText('Passos')).toBeTruthy()
    expect(reached).toEqual([])
  })

  test('sem módulo, o plano mostra cada seção pelo título dela', () => {
    const view = transcript()
    expect(view.getByText('Riscos')).toBeTruthy()
    expect(view.getByText('Fila parada')).toBeTruthy()
  })
})

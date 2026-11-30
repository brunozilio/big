import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { setApi } from '../src/api'
import type { Api } from '../src/api/contract'
import { uiModulesOf } from '../src/api/http'
import { mockApi } from '../src/api/mock'
import { EXAMPLE_BLOCK, EXAMPLE_MODULE, EXAMPLE_SCREEN } from '../src/api/mock/uiModules'
import { MemoryRouter, Route, Routes } from 'react-router-dom'
import { App } from '../src/screens/App'
import { boot, stop } from '../src/api/store'
import { BlockView } from '../src/blocks/registry'
import { forgetLoaded, loadPlugins } from '../src/plugins/load'
import { plugins, resetPlugins } from '../src/plugins/registry'
import { ItemsView } from '../src/screens/items/ItemsView'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch
const reached: string[] = []
const wait = { timeout: 4000 }

beforeEach(() => {
  reached.length = 0
  resetPlugins()
  forgetLoaded()
  globalThis.fetch = (async (path: string) => {
    reached.push(String(path))
    return new Response('{}', { status: 500 })
  }) as typeof fetch
})

afterEach(() => {
  cleanup()
  stop()
  setApi(null)
  resetPlugins()
  forgetLoaded()
  globalThis.fetch = realFetch
})

describe('módulos de página das pastas ligadas', () => {
  test('no modo mock, o módulo carregado põe a ação dele na lista e mostra o bloco que declara, sem ir ao servidor', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi(api)
    await act(() => boot(api))
    await loadPlugins()
    expect(plugins().failed).toEqual([])
    const view = render(
      <TooltipProvider>
        <ItemsView onOpen={() => undefined} onConnect={() => undefined} fresh={null} />
        <BlockView block={{ type: EXAMPLE_BLOCK, count: 3 }} />
      </TooltipProvider>,
    )
    await waitFor(() => expect(view.queryAllByRole('button', { name: 'Módulo de exemplo' })).toHaveLength(1), wait)
    expect(view.getByText('3 itens contados pelo módulo')).toBeTruthy()
    expect(reached).toEqual([])
  })

  test('sem módulos, a lista abre só com o que o núcleo tem', async () => {
    const api: Api = { ...mockApi({ tickMs: 0, delayMs: 0 }), uiModules: async () => [] }
    setApi(api)
    await act(() => boot(api))
    await loadPlugins()
    const view = render(
      <TooltipProvider>
        <ItemsView onOpen={() => undefined} onConnect={() => undefined} fresh={null} />
      </TooltipProvider>,
    )
    await waitFor(() => expect(view.queryAllByRole('button', { name: /Arquivadas/ })).toHaveLength(1), wait)
    expect(view.queryByRole('button', { name: 'Módulo de exemplo' })).toBeNull()
    expect(reached).toEqual([])
  })

  test('um módulo que falha ao carregar fica de fora e os outros entram', async () => {
    const base = mockApi({ tickMs: 0, delayMs: 0 })
    const examples = await base.uiModules()
    const api: Api = { ...base, uiModules: async () => [{ id: 'broken', load: () => Promise.reject(new Error('no')) }, { id: 'empty', load: async () => ({}) }, ...examples] }
    setApi(api)
    await loadPlugins()
    expect(plugins().failed).toEqual(['broken', 'empty'])
    expect(plugins().boards).toHaveLength(1)
    expect(plugins().blocks.has(EXAMPLE_BLOCK)).toBe(true)
    expect(examples.map((module) => module.id)).toEqual([EXAMPLE_MODULE])
  })

  test('no modo mock, a tela que o módulo registra ganha botão no topo, rota própria e entrada na paleta', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi(api)
    await act(() => boot(api))
    await loadPlugins()
    expect(plugins().screens.map((screen) => screen.id)).toEqual([EXAMPLE_SCREEN])
    const view = render(
      <MemoryRouter initialEntries={[`/screens/${EXAMPLE_SCREEN}`]}>
        <TooltipProvider>
          <Routes>
            <Route path="/" element={<App />} />
            <Route path="/screens/:screen" element={<App />} />
          </Routes>
        </TooltipProvider>
      </MemoryRouter>,
    )
    await waitFor(() => expect(view.getByText('Tela registrada pelo módulo de exemplo')).toBeTruthy(), wait)
    expect(view.getByRole('heading', { name: 'Relatórios do módulo' })).toBeTruthy()
    await act(async () => void fireEvent.click(view.getByRole('button', { name: 'Relatórios do módulo' })))
    await waitFor(() => expect(view.queryByText('Tela registrada pelo módulo de exemplo')).toBeNull(), wait)
    expect(reached).toEqual([])
  })

  test('só carrega módulos servidos pela rota de módulos do próprio servidor', () => {
    const found = uiModulesOf([
      { id: 'flow/ui/a.tsx', url: '/api/ui/modules/flow/ui/a.tsx' },
      { id: 'elsewhere', url: 'https://example.test/evil.js' },
      { id: 'escape', url: '/api/ui/modules/../items' },
      { id: 'other', url: '/api/items' },
    ])
    expect(found.map((module) => module.id)).toEqual(['flow/ui/a.tsx'])
  })
})

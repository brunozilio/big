import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, render, screen } from '@testing-library/react'
import { MemoryRouter, Route, Routes } from 'react-router-dom'
import { setApi } from '@/api'
import type { Sensitivity } from '@/api/contract'
import { mockApi } from '@/api/mock'
import { boot, stop } from '@/api/store'
import { App } from '@/screens/App'
import { SensitivityBand } from '@/screens/items/SensitivityBand'
import { TooltipProvider } from '@/ui/overlay'

afterEach(cleanup)

const LEVELS = ['public', 'internal', 'confidential', 'restricted']

describe('faixa de sensibilidade do item', () => {
  test('mostra o maior rótulo lido, de onde veio e o conteúdo externo', () => {
    const band: Sensitivity = { label: 'confidential', from: 'Guarda · achados', rank: 2, levels: LEVELS, external: ['Mesa · registro'], mode: 'shadow' }
    const { container } = render(<SensitivityBand band={band} />)
    expect(screen.getByLabelText('Sensibilidade')).toBeTruthy()
    expect(screen.getByText('confidential')).toBeTruthy()
    expect(screen.getByText('de Guarda · achados')).toBeTruthy()
    expect(screen.getByText('Externo: Mesa · registro')).toBeTruthy()
    expect(screen.getByText('Sombra')).toBeTruthy()
    expect(container.querySelectorAll('.bg-warning')).toHaveLength(3)
    expect(container.querySelectorAll('.bg-line')).toHaveLength(1)
  })

  test('aplicado e sem conteúdo externo, só o rótulo e a origem', () => {
    const band: Sensitivity = { label: 'restricted', from: 'Cofre · arquivo', rank: 3, levels: LEVELS, external: [], mode: 'enforce' }
    const { container } = render(<SensitivityBand band={band} />)
    expect(screen.queryByText('Sombra')).toBeNull()
    expect(screen.queryByText(/Externo/)).toBeNull()
    expect(container.querySelectorAll('.bg-danger')).toHaveLength(4)
  })

  test('o item do mock traz a faixa que o servidor manda', async () => {
    const items = await mockApi({ tickMs: 0, delayMs: 0 }).items()
    const bands = items.flatMap((it) => (it.sensitivity ? [it.sensitivity] : []))
    expect(bands.length).toBeGreaterThan(0)
    for (const band of bands) {
      expect(band.levels[band.rank ?? -1]).toBe(band.label ?? '')
      expect(band.external.length).toBeGreaterThan(0)
    }
  })

  test('a página do item mostra a faixa no modo mock', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi(api)
    await act(async () => {
      await boot(api)
    })
    const items = await api.items()
    const it = items.find((one) => one.sensitivity && one.doneAt)
    if (!it) throw new Error('no item with a band')
    render(
      <MemoryRouter initialEntries={[`/items/${it.id}`]}>
        <TooltipProvider>
          <Routes>
            <Route path="/items/:id" element={<App />} />
          </Routes>
        </TooltipProvider>
      </MemoryRouter>,
    )
    expect(await screen.findByLabelText('Sensibilidade')).toBeTruthy()
    cleanup()
    stop()
    setApi(null)
  })
})

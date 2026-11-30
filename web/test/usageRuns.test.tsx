import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import type { Api, UsageRun } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { usageRunsFixture } from '../src/api/mock/usageRuns'
import { boot, stop } from '../src/api/store'
import { UsageView } from '../src/screens/settings/Usage'
import { hitRate, runDetail, runName } from '../src/screens/settings/usageRuns'
import { TooltipProvider } from '../src/ui/overlay'

async function started(api: Api) {
  setApi(api)
  await act(async () => {
    await boot(api)
  })
  return render(
    <MemoryRouter>
      <TooltipProvider>
        <UsageView />
      </TooltipProvider>
    </MemoryRouter>,
  )
}

beforeEach(() => localStorage.clear())
afterEach(() => {
  cleanup()
  stop()
  setApi(null)
})

describe('uso por execução', () => {
  test('mostra o acerto de cache e abre o custo do principal e de cada parte', async () => {
    const view = await started(mockApi({ tickMs: 0, delayMs: 0 }))
    const card = (await view.findByText('Por execução')).closest('div') as HTMLElement
    expect(view.getByText(/ de cache · \d+% de acerto$/)).toBeTruthy()
    const run = within(card).getByRole('button', { name: /PAY-1423/ })
    expect(run.getAttribute('aria-expanded')).toBe('false')
    expect(within(card).queryByText(/subagente/)).toBeNull()
    expect(within(card).queryByText('Principal')).toBeNull()
    fireEvent.click(run)
    expect(run.getAttribute('aria-expanded')).toBe('true')
    expect(within(card).getByText('Principal')).toBeTruthy()
    expect(within(card).getByText('Conferir os pagamentos')).toBeTruthy()
    expect(within(card).getAllByText('cache 34%').length).toBe(1)
    const solo = within(card).getByRole('button', { name: /Plano da migração/ })
    expect(solo.hasAttribute('disabled')).toBe(true)
  })

  test('um servidor sem os campos novos mostra a tela de antes', async () => {
    const base = mockApi({ tickMs: 0, delayMs: 0 })
    const old = async (d: Parameters<Api['usage']>[0]) => {
      const { byRun: _, ...found } = await base.usage(d)
      return { ...found, totals: { ...found.totals, cacheHitRate: undefined } }
    }
    const view = await started({ ...base, usage: old })
    await waitFor(() => expect(view.getByText('Custo equivalente')).toBeTruthy())
    expect(view.queryByText('Por execução')).toBeNull()
    expect(view.getByText(/ de cache$/)).toBeTruthy()
  })

  test('o mock fecha a conta entre o principal e os subagentes', () => {
    const runs = usageRunsFixture()
    expect(runs.map((r) => r.costUsd)).toEqual([...runs.map((r) => r.costUsd)].sort((a, b) => b - a))
    for (const run of runs) {
      const parts = run.lead.costUsd + run.subagents.reduce((n, s) => n + s.costUsd, 0)
      expect(Math.abs(parts - run.costUsd)).toBeLessThan(0.01)
      expect(run.subagents.length).toBeLessThanOrEqual(4)
    }
  })

  test('nome, detalhe e taxa de uma execução', () => {
    const run: UsageRun = { ...usageRunsFixture()[0], title: null, item: null, agent: 'dev', step: 'develop' }
    expect(runName(run)).toBe('dev')
    expect(runDetail(run)).toBe('develop')
    expect(runName({ ...run, agent: null })).toBe(run.id)
    expect([hitRate(0.914), hitRate(null), hitRate(undefined)]).toEqual(['91%', null, null])
  })
})

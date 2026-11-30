import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, render, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import type { Api } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { mockEvents } from '../src/api/mock/events'
import { schedulesOf, triggersOf } from '../src/api/mock/library'
import { LibraryEditor } from '../src/screens/settings/LibraryEditor'
import { LibraryEvents, groupsOf } from '../src/screens/settings/LibraryEvents'
import { TooltipProvider } from '../src/ui/overlay'

afterEach(() => {
  cleanup()
  setApi(null)
})

const serve = () => setApi({ events: async () => mockEvents() } as unknown as Api)

describe('gatilhos do workflow', () => {
  test('só o que o workflow declara, pelo nome novo ou pelo antigo', async () => {
    serve()
    const view = render(<LibraryEvents declared={['desk.record.created']} />)
    const desk = await view.findByRole('region', { name: 'Balcão' })
    expect(within(desk).getAllByRole('listitem').map((row) => row.textContent)).toEqual(['Registro criado'])
    expect(view.queryByRole('region', { name: 'Cobrança' })).toBeNull()
    expect(view.container.textContent).not.toContain('Em uso')
    expect(view.container.textContent).not.toContain('desk.record.created')
  })

  test('o que nenhum conector oferece aparece pelo nome declarado', () => {
    expect(groupsOf(['gone.thing.happened', 'acme.status.changed'], mockEvents())).toEqual([
      { key: 'desk', name: 'Balcão', labels: ['Registro movido'] },
      { key: '', name: null, labels: ['gone.thing.happened'] },
    ])
    expect(groupsOf(['schedule'], null)).toEqual([{ key: '', name: null, labels: ['schedule'] }])
  })

  test('o agendamento aparece pelo título ou pelo cron e fuso, ao lado dos eventos', async () => {
    serve()
    const view = render(<LibraryEvents declared={['desk.record.created', 'schedule']} schedules={['Manhã', '0 18 * * 5 · UTC']} />)
    const timed = await view.findByRole('region', { name: 'Horários' })
    expect(within(timed).getAllByRole('listitem').map((row) => row.textContent)).toEqual(['Manhã', '0 18 * * 5 · UTC'])
    expect(view.getByRole('region', { name: 'Balcão' })).toBeTruthy()
    expect(view.queryByText('schedule')).toBeNull()
    expect(schedulesOf('workflow({ triggers: [on("schedule", { cron: "0 9 * * *", zone: "UTC" }), on("a.b")] })')).toEqual(['0 9 * * * · UTC'])
  })

  test('o catálogo que falha não esconde o que foi declarado', async () => {
    setApi({ events: async () => Promise.reject(new Error('down')) } as unknown as Api)
    const view = render(<LibraryEvents declared={['desk.record.created']} />)
    expect(await view.findByText('desk.record.created')).toBeTruthy()
  })

  test("gatilho importado de arquivo vale pelo evento dele", () => {
    const source = `import urgent from "./triggers/urgent.ts"\nworkflow({ triggers: [urgent], steps: [] })`
    expect(triggersOf(source, (file) => (file === "workflows/triggers/urgent.ts" ? `export default on("desk.record.moved")` : null))).toEqual(["desk.record.moved"])
    expect(triggersOf(source)).toEqual([])
  })

  test('sem gatilho declarado não há seção', async () => {
    serve()
    const view = render(<LibraryEvents declared={[]} />)
    await act(async () => await new Promise((done) => setTimeout(done, 0)))
    expect(view.container.textContent).toBe('')
    expect(triggersOf('export default workflow({ triggers: [], steps: [] })')).toEqual([])
  })

  test('o editor no modo mock mostra o gatilho do workflow aberto', async () => {
    setApi(mockApi({ tickMs: 0, delayMs: 0 }))
    const view = render(<MemoryRouter><TooltipProvider><LibraryEditor path="workflows/default.ts" onPath={() => undefined} onClose={() => undefined} onChanged={() => undefined} /></TooltipProvider></MemoryRouter>)
    expect(await view.findByText('Registro criado')).toBeTruthy()
    expect(view.queryByText('Registro movido')).toBeNull()
    const timed = view.getByRole('region', { name: 'Horários' })
    expect(within(timed).getAllByRole('listitem').map((row) => row.textContent)).toEqual(['Manhã', '0 18 * * 5 · America/Sao_Paulo'])
  })
})

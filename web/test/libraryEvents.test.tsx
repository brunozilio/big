import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import type { Api, LibraryTrigger } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { mockEvents } from '../src/api/mock/events'
import { triggersOf } from '../src/api/mock/library'
import { boot, stop } from '../src/api/store'
import { translate, type MessageKey, type Vars } from '../src/i18n'
import { LibraryEditor } from '../src/screens/settings/LibraryEditor'
import { LibraryEvents, rowsOf } from '../src/screens/settings/LibraryEvents'
import { TooltipProvider } from '../src/ui/overlay'

afterEach(() => {
  cleanup()
  setApi(null)
})

const serve = () => setApi({ events: async () => mockEvents() } as unknown as Api)

const told = { t: (key: MessageKey, vars?: Vars) => translate('pt-BR', key, vars), language: 'pt-BR' as const, locale: 'pt-BR' }
const event = (name: string, line: number | null = null): LibraryTrigger => ({ name, line })
const shown = (view: { getAllByRole: (role: string) => HTMLElement[] }) => view.getAllByRole('listitem').map((row) => row.textContent)

describe('gatilhos do workflow', () => {
  test('só o que o workflow declara, pelo nome novo ou pelo antigo, com o conector embaixo', async () => {
    serve()
    const view = render(<LibraryEvents declared={[event('desk.record.created')]} />)
    expect(await view.findByText('Registro criado')).toBeTruthy()
    expect(shown(view)).toEqual(['Registro criadoBalcão'])
    expect(view.queryByText('Cobrança')).toBeNull()
    expect(view.container.textContent).not.toContain('desk.record.created')
  })

  test('o que nenhum conector oferece aparece pelo nome declarado e o mesmo evento não se repete', () => {
    const rows = rowsOf([event('gone.thing.happened'), event('acme.status.changed'), event('desk.status.changed')], mockEvents(), told)
    expect(rows.map((row) => [row.title, row.detail, row.code])).toEqual([['gone.thing.happened', '', true], ['Registro movido', 'Balcão', false]])
  })

  test('o horário aparece pelo título ou por extenso, e o cron que não dá para dizer fica como está', () => {
    const rows = rowsOf([
      { name: 'schedule', line: 1, title: 'Manhã', cron: '0 9 * * 1-5', businessDays: true },
      { name: 'schedule', line: 2, cron: '0 18 * * 5', businessDays: true, until: '2026-12-31' },
      { name: 'schedule', line: 3, cron: '0 9 1 * 1' },
      { name: 'schedule', line: 4 },
    ], null, told)
    expect(rows.map((row) => [row.title, row.detail, row.code])).toEqual([
      ['Manhã', 'Dias úteis às 09:00', false],
      ['Sexta às 18:00', 'só dias úteis · até 31 de dez. de 2026', false],
      ['0 9 1 * 1', '', true],
      ['Horário definido no código', '', false],
    ])
  })

  test('o fuso só aparece quando não é o de quem vê', () => {
    const own = new Intl.DateTimeFormat().resolvedOptions().timeZone
    const other = own === 'Asia/Tokyo' ? 'Europe/London' : 'Asia/Tokyo'
    const detail = (zone: string) => rowsOf([{ name: 'schedule', line: 1, cron: '0 9 * * *', zone }], null, told)[0]?.detail
    expect(detail(own)).toBe('')
    expect(detail(other)).not.toBe('')
    expect(detail('Not/Azone')).toBe('Not/Azone')
  })

  test('o conector com logo mostra o logo', async () => {
    const mock = mockApi({ tickMs: 0, delayMs: 0 })
    const provider = (await mock.connections()).providers.find((one) => one.logo)
    if (!provider) throw new Error('no provider with a logo')
    const catalog = mockEvents()
    const served = { ...mock, events: async () => ({ ...catalog, connectors: catalog.connectors.map((one) => (one.connector === 'desk' ? { ...one, connector: provider.key } : one)) }) }
    setApi(served)
    await act(async () => {
      await boot(served)
    })
    const view = render(<LibraryEvents declared={[event('desk.record.created')]} />)
    expect(await view.findByText('Registro criado')).toBeTruthy()
    expect(view.container.querySelector('img, svg[aria-label], [role="img"]') ?? view.container.querySelector('.rounded-card')).toBeTruthy()
    stop()
  })

  test('clicar leva à linha, e o gatilho importado de arquivo não tem clique', async () => {
    serve()
    const lines: number[] = []
    const view = render(<LibraryEvents declared={[event('desk.record.created'), { name: 'schedule', line: 8, title: 'Manhã', cron: '0 9 * * *' }]} onJump={(line) => lines.push(line)} />)
    await view.findByText('Registro criado')
    expect(view.getAllByRole('button')).toHaveLength(1)
    fireEvent.click(view.getByRole('button', { name: /Manhã/ }))
    expect(lines).toEqual([8])
  })

  test('o catálogo que falha não esconde o que foi declarado', async () => {
    setApi({ events: async () => Promise.reject(new Error('down')) } as unknown as Api)
    const view = render(<LibraryEvents declared={[event('desk.record.created')]} />)
    expect(await view.findByText('desk.record.created')).toBeTruthy()
  })

  test('o mock lê o gatilho da lista, com a linha, e o importado de arquivo, sem ela', () => {
    const source = `import urgent from "./triggers/urgent.ts"\nworkflow({ triggers: [urgent,\n  on("schedule", { cron: "0 9 * * *", zone: "UTC", businessDays: true })], steps: [] })`
    const timed = { name: 'schedule', line: 3, cron: '0 9 * * *', zone: 'UTC', businessDays: true }
    expect(triggersOf(source, (file) => (file === 'workflows/triggers/urgent.ts' ? `export default on("desk.record.moved")` : null))).toEqual([{ name: 'desk.record.moved', line: null }, timed])
    expect(triggersOf(source)).toEqual([timed])
  })

  test('sem gatilho declarado não há seção', async () => {
    serve()
    const view = render(<LibraryEvents declared={[]} />)
    await act(async () => await new Promise((done) => setTimeout(done, 0)))
    expect(view.container.textContent).toBe('')
    expect(triggersOf('export default workflow({ triggers: [], steps: [] })')).toEqual([])
  })

  test('o editor no modo mock mostra os gatilhos do workflow aberto, antes das etapas', async () => {
    setApi(mockApi({ tickMs: 0, delayMs: 0 }))
    const view = render(<MemoryRouter><TooltipProvider><LibraryEditor path="workflows/default.ts" onPath={() => undefined} onClose={() => undefined} onChanged={() => undefined} /></TooltipProvider></MemoryRouter>)
    expect(await view.findByText('Registro criado')).toBeTruthy()
    const panel = view.getByRole('region', { name: 'Gatilhos' })
    const rows = within(panel).getAllByRole('listitem').map((row) => row.textContent ?? '')
    expect(rows).toHaveLength(3)
    expect(rows[0]).toBe('Registro criadoBalcão')
    expect(rows[1]).toStartWith('ManhãDias úteis às 09:00')
    expect(rows[2]).toStartWith('Sexta às 18:00')
    expect(panel.compareDocumentPosition(view.getByText('Etapas')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })
})

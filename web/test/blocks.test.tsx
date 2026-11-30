import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render } from '@testing-library/react'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import type { BlockType } from '../src/api/contract'
import { BlockContext } from '../src/blocks/context'
import { BlockView, registry } from '../src/blocks/registry'
import { useSend } from '../src/blocks/shared'
import { addBlock, fillsHeight, resetPlugins } from '../src/plugins/registry'
import { TooltipProvider } from '../src/ui/overlay'

afterEach(cleanup)

const TYPES: BlockType[] = ['chat', 'markdown', 'logs', 'calls', 'form', 'actions']

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((f) => {
    const p = join(dir, f)
    return statSync(p).isDirectory() ? files(p) : [p]
  })
}

describe('registro de blocos', () => {
  test('todo tipo de bloco do contrato tem componente', () => {
    expect(Object.keys(registry).sort()).toEqual([...TYPES].sort())
  })

  test('blocos simples renderizam a partir dos dados', () => {
    const view = render(
      <div>
        <BlockView block={{ type: 'markdown', text: 'Ainda não começou.', muted: true }} />
        <BlockView block={{ type: 'logs', commands: [{ name: 'bun test', state: 'failed', seconds: 12, log: '$ bun test\n1 fail' }] }} />
        <BlockView block={{ type: 'actions', buttons: [{ action: 'deploy.approve', label: 'Aprovar' }] }} />
      </div>,
    )
    expect(view.getByText('Ainda não começou.')).toBeTruthy()
    expect(view.getByText('bun test')).toBeTruthy()
    expect(view.getByText('Aprovar')).toBeTruthy()
  })

  test('as chamadas a conectores da etapa aparecem como tool calls, as em andamento e as prontas', () => {
    const calls = [
      { id: '1', kind: 'call' as const, title: 'create_case · Lista vazia', tag: 'tests', state: 'ok' as const, input: { title: 'Lista vazia' }, output: '{"ref":"T-1"}', durationMs: 5200 },
      { id: '2', kind: 'call' as const, title: 'create_case · Cria produto', tag: 'tests', state: 'running' as const, input: { title: 'Cria produto' }, durationMs: 800 },
    ]
    const view = render(<BlockView block={{ type: 'calls', calls }} />)
    expect(view.getByText('create_case · Lista vazia')).toBeTruthy()
    expect(view.getByText('create_case · Cria produto')).toBeTruthy()
    expect(view.getAllByText('tests')).toHaveLength(2)
  })

  test('um bloco que o núcleo não conhece aparece pelo módulo que o registrou e, sem módulo, como dados', async () => {
    resetPlugins()
    const sent: [string, unknown][] = []
    const send = (action: string, payload: unknown) => {
      sent.push([action, payload])
      return Promise.resolve()
    }
    addBlock('gathered', ({ block }) => {
      const { send: told } = useSend()
      return <button onClick={() => void told(String(block.remove), { item: 'm1' })}>{String(block.label)}</button>
    })
    const view = render(
      <TooltipProvider>
        <BlockContext.Provider value={{ item: 'p1', step: 'release', version: '', send }}>
          <BlockView block={{ type: 'gathered', label: 'Tirar', remove: 'leave', waiting: true }} />
          <BlockView block={{ type: 'nobody', rows: [1, 2] }} />
        </BlockContext.Provider>
      </TooltipProvider>,
    )
    await act(async () => void fireEvent.click(view.getByRole('button', { name: 'Tirar' })))
    expect(sent).toEqual([['leave', { item: 'm1' }]])
    expect(view.getByText('Bloco desconhecido: nobody')).toBeTruthy()
    expect(view.container.textContent).toContain('"rows"')
    resetPlugins()
  })

  test('um módulo pode pedir que o bloco ocupe a altura do painel', () => {
    resetPlugins()
    addBlock('tall', () => <p>alto</p>, { fills: true })
    addBlock('short', () => <p>baixo</p>)
    expect(fillsHeight('tall')).toBe(true)
    expect(fillsHeight('short')).toBe(false)
    resetPlugins()
  })

  test('blocos não citam provedor pelo nome', () => {
    const names = /jira|github|atlassian|aws|gitlab|linear/i
    const offenders = files(join(import.meta.dir, '../src/blocks')).filter((f) => names.test(readFileSync(f, 'utf8')))
    expect(offenders).toEqual([])
  })
})

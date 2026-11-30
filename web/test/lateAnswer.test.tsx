import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { api, setApi } from '../src/api'
import type { Item } from '../src/api/contract'
import { ApiError } from '../src/api/http'
import { mockApi } from '../src/api/mock'
import { StepContent } from '../src/screens/items/ItemModal'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch

beforeEach(() => {
  globalThis.fetch = (async () => new Response('{}', { status: 500 })) as unknown as typeof fetch
  setApi(mockApi({ tickMs: 0, delayMs: 0 }))
})

afterEach(() => {
  setApi(null)
  cleanup()
  globalThis.fetch = realFetch
})

async function asking(): Promise<{ it: Item; step: string; asked: string; action: string; label: string }> {
  for (const it of await api().items()) {
    for (const { id: step } of it.steps) {
      const view = await api().step(it.id, step, null)
      const block = view.blocks.find((b) => b.type === 'actions') as { buttons: { action: string; label: string; payload: unknown }[] } | undefined
      const button = block?.buttons.at(-1)
      if (view.asked && button) return { it, step, asked: view.asked, action: button.action, label: button.label }
    }
  }
  throw new Error('nothing waits in the mock')
}

const shown = (it: Item, step: string) =>
  render(<MemoryRouter><TooltipProvider><StepContent it={it} step={step} /></TooltipProvider></MemoryRouter>)

describe('resposta depois que a pergunta parou de esperar', () => {
  test('a tela diz que a resposta não vale mais e continua na pergunta de agora', async () => {
    const { it, step, label, action } = await asking()
    const view = shown(it, step)
    const button = await view.findByRole('button', { name: label }, { timeout: 4000 })
    await api().input(it.id, step, { action, payload: (await payloadOf(it, step)) })
    fireEvent.click(button)
    await waitFor(() => expect(view.getByRole('alert').textContent).toContain('não espera mais resposta'), { timeout: 4000 })
    await waitFor(() => expect(view.queryByRole('button', { name: label })).toBeNull(), { timeout: 4000 })
    expect(view.getByRole('alert').textContent).toContain('não espera mais resposta')
  })

  test('a resposta leva a pergunta que a pessoa viu, e a de outra é recusada', async () => {
    const { it, step, action, asked } = await asking()
    const refused = await api().input(it.id, step, { action, payload: null, asked: `${asked}-antes` }).catch((e: unknown) => e)
    expect(refused instanceof ApiError && refused.code).toBe('late')
    expect((await api().step(it.id, step, null)).asked).toBe(asked)
  })
})

async function payloadOf(it: Item, step: string): Promise<unknown> {
  const view = await api().step(it.id, step, null)
  const block = view.blocks.find((b) => b.type === 'actions') as { buttons: { payload: unknown }[] } | undefined
  return block?.buttons.at(-1)?.payload ?? null
}

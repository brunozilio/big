import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { setApi } from '@/api'
import type { Session, SessionEvent } from '@/api/contract'
import { mockApi } from '@/api/mock'
import { applyLive } from '@/api/store'
import { plansAsFeedback } from '@/chat/ChatView'
import { PlanSplit } from '@/chat/PlanSplit'
import { TooltipProvider } from '@/ui/overlay'

afterEach(() => {
  cleanup()
  setApi(null)
})

const at = '2026-12-01T13:46:53Z'
const plan = (id: string, resolution: 'pending' | 'approved' | 'revised', feedback?: string, text = '# Plano antigo\n\ntexto do plano') => ({ type: 'plan', id, at, text, resolution, feedback }) as unknown as SessionEvent
const said = (text: string) => ({ type: 'assistant', id: 'a1', at, text }) as unknown as SessionEvent

async function opened(id: string, events: SessionEvent[]) {
  const session = { id, title: 'Plano', status: 'waiting', mode: 'plan', model: 'm', agents: [], events, suggestion: null } as unknown as Session
  setApi({ ...mockApi(), session: () => Promise.resolve(session) })
  render(<TooltipProvider><PlanSplit sessionId={id} composer={false} /></TooltipProvider>)
  await act(async () => new Promise((done) => setTimeout(done, 20)))
}

const live = (session: string, event: SessionEvent) => act(async () => applyLive({ type: 'session', session, event } as never))

describe('plano e conversa', () => {
  test('pedir mudanças leva à conversa com o pedido, e o plano novo volta para a aba do plano', async () => {
    await opened('split-1', [said('lendo o código'), plan('p1', 'pending')])
    expect(screen.getAllByText('Plano antigo').length).toBeGreaterThan(0)
    await live('split-1', plan('p1', 'revised', 'use o Figma'))
    expect(screen.queryAllByText('Plano antigo')).toEqual([])
    expect(screen.getByText('use o Figma')).toBeTruthy()
    await live('split-1', plan('p2', 'pending', undefined, '# Plano novo\n\ntexto'))
    expect(screen.getAllByText('Plano novo').length).toBeGreaterThan(0)
  })

  test('abrir um item com o plano recusado mostra a conversa, e o aprovado mostra o plano', async () => {
    await opened('split-2', [said('lendo o código'), plan('p1', 'revised', 'mude')])
    expect(screen.getByText('mude')).toBeTruthy()
    fireEvent.click(screen.getByText('Plano', { selector: 'button, button *' }))
    expect(screen.getAllByText('Plano antigo').length).toBeGreaterThan(0)
    cleanup()
    await opened('split-3', [said('lendo o código'), plan('p1', 'approved')])
    expect(screen.getAllByText('Plano antigo').length).toBeGreaterThan(0)
  })

  test('na conversa o plano recusado vira só o pedido de mudança', () => {
    const events = plansAsFeedback([plan('p1', 'revised', 'mude'), plan('e1', 'revised'), plan('p2', 'pending')])
    expect(events.map((e) => [e.type, e.id])).toEqual([['user', 'p1-feedback']])
  })
})

import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { setApi } from '@/api'
import { isLiveEvent, isScreenEvent } from '@/api/guards'
import { httpApi, type LiveSource } from '@/api/http'
import { mockApi } from '@/api/mock'
import type { ScreenEvent } from '@/api/contract'
import { LiveScreens, placed } from '@/chat/LiveScreen'

const realFetch = globalThis.fetch
const reached: string[] = []

beforeEach(() => {
  reached.length = 0
  globalThis.fetch = (async (path: string) => {
    reached.push(String(path))
    return new Response('{}', { status: 500 })
  }) as typeof fetch
})

afterEach(() => {
  cleanup()
  setApi(null)
  globalThis.fetch = realFetch
})

describe('tela ao vivo do agente', () => {
  test('no modo mock mostra o quadro e o lugar, sem ir ao servidor', async () => {
    setApi(mockApi({ tickMs: 0, delayMs: 0 }))
    const view = render(<LiveScreens session="s-1" screens={[{ id: 'browser-1', kind: 'browser' }]} />)
    await waitFor(() => expect(view.getByText('loja.example.com')).toBeTruthy())
    expect(view.container.querySelector('img')?.getAttribute('src')).toStartWith('data:image/svg+xml;base64,')
    expect(reached).toEqual([])
  })

  test('clicar pede o foco da tela e sair do chat para de assistir', async () => {
    const asked: string[] = []
    let stopped = 0
    setApi({
      ...mockApi({ tickMs: 0, delayMs: 0 }),
      watchScreen: (_session, _screen, onEvent) => {
        onEvent({ title: 'Home', place: 'x.test' })
        return () => {
          stopped += 1
        }
      },
      focusScreen: async (session, screen) => {
        asked.push(`${session}/${screen}`)
      },
    })
    const view = render(<LiveScreens session="s-1" screens={[{ id: 'desktop-2', kind: 'desktop' }]} />)
    fireEvent.click(view.getByRole('button'))
    await waitFor(() => expect(asked).toEqual(['s-1/desktop-2']))
    view.unmount()
    expect(stopped).toBe(1)
  })

  test('a transmissão fecha quando a tela termina e ignora o que não entende', () => {
    let source: LiveSource | null = null
    let closed = 0
    const told: ScreenEvent[] = []
    const opened: string[] = []
    const client = httpApi(realFetch, (url) => {
      opened.push(url)
      source = { onmessage: null, onopen: null, onerror: null, close: () => void (closed += 1) }
      return source
    })
    client.watchScreen('s 1', 'browser-1', (event) => told.push(event))
    const live = source as LiveSource | null
    live?.onmessage?.({ data: '{"frame":{"data":"<b>","mime":"image/jpeg","width":1,"height":1}}' })
    live?.onmessage?.({ data: '{"ended":true}' })
    expect(opened).toEqual(['/api/sessions/s%201/screens/browser-1'])
    expect(told).toEqual([{ ended: true }])
    expect(closed).toBe(1)
  })

  test('o feed aceita as telas e o trabalho em andamento da conversa', () => {
    expect(isLiveEvent({ type: 'session.screens', session: 's', screens: [{ id: 'browser-1', kind: 'browser' }] })).toBe(true)
    expect(isLiveEvent({ type: 'session.screens', session: 's', screens: [{ id: 1 }] })).toBe(false)
    expect(isLiveEvent({ type: 'session.work', session: 's', work: { background: [], tasks: [] } })).toBe(true)
    expect(isScreenEvent({ pointer: { x: 0.5, y: 0.5, count: 1 } })).toBe(true)
  })

  test('o clique cai no lugar certo mesmo com faixas em volta da imagem', () => {
    expect(placed(0.5, 0.5, 1600, 900)).toEqual({ left: 50, top: 50 })
    expect(placed(0, 0, 400, 300)).toEqual({ left: 0, top: 0 })
    expect(placed(0, 0, 800, 300).top).toBeCloseTo(25)
  })
})

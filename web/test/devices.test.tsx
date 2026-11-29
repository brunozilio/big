import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { setApi } from '../src/api'
import { offerPairing } from '../src/api/devices'
import { mockApi } from '../src/api/mock'
import { DevicesView } from '../src/screens/settings/Devices'
import { TooltipProvider } from '../src/ui/overlay'

const marker = 'probe:relay'
const realFetch = globalThis.fetch
const reached: string[] = []
const wait = { timeout: 4000 }

type Offer = { source: string; type: string; id: string; server: string; code: string }

function agent(answer: (offer: Offer) => Record<string, unknown>) {
  document.documentElement.dataset.deviceRelay = marker
  const listen = (event: MessageEvent) => {
    const data = event.data as Offer | null
    if (data?.source !== marker || data.type !== 'device-pair') return
    const reply = { source: marker, type: 'device-pair-done', id: data.id, ...answer(data) }
    window.dispatchEvent(new MessageEvent('message', { data: reply, source: window }))
  }
  window.addEventListener('message', listen)
  return () => {
    window.removeEventListener('message', listen)
    delete document.documentElement.dataset.deviceRelay
  }
}

beforeEach(() => {
  reached.length = 0
  globalThis.fetch = (async (path: string) => {
    reached.push(String(path))
    return new Response('{}', { status: 500 })
  }) as typeof fetch
  setApi(mockApi({ tickMs: 0, delayMs: 0 }))
})

afterEach(() => {
  setApi(null)
  cleanup()
  globalThis.fetch = realFetch
})

function shown() {
  return render(<TooltipProvider><DevicesView /></TooltipProvider>)
}

describe('dispositivos', () => {
  test('lista os pareados com o estado e esquece um deles', async () => {
    const view = shown()
    await waitFor(() => expect(view.container.textContent).toMatch(/Chrome no Mac/), wait)
    expect(view.container.textContent).toMatch(/Chrome do notebook/)
    expect(view.container.textContent).toMatch(/browser · mac/)
    const forget = view.getAllByRole('button', { name: /Esquecer|Forget|Olvidar/ })
    fireEvent.click(forget[1])
    await waitFor(() => expect(view.container.textContent).not.toMatch(/Chrome do notebook/), wait)
    expect(reached).toEqual([])
  })

  test('sem um agente na página o código e o endereço aparecem para digitar no dispositivo', async () => {
    const view = shown()
    await waitFor(() => expect(view.container.textContent).toMatch(/Chrome no Mac/), wait)
    fireEvent.click(view.getByRole('button', { name: /Parear dispositivo|Pair a device|Vincular dispositivo/ }))
    await waitFor(() => expect(view.container.textContent).toMatch(/DEMO-4821/), wait)
    expect(reached).toEqual([])
  })

  test('com um agente na página o pareamento vai direto e a recusa é dita', async () => {
    const stop = agent((offer) => (offer.code === 'DEMO-4821' ? { ok: true } : { ok: false }))
    const view = shown()
    await waitFor(() => expect(view.container.textContent).toMatch(/Chrome no Mac/), wait)
    fireEvent.click(view.getByRole('button', { name: /Parear dispositivo|Pair a device|Vincular dispositivo/ }))
    await waitFor(() => expect(view.container.textContent).toMatch(/Dispositivo pareado|Device paired|Dispositivo vinculado/), wait)
    stop()
    const declined = agent(() => ({ ok: false, reason: 'declined' }))
    expect(await offerPairing('http://x.test', 'C1', 2000)).toEqual({ ok: false, reason: 'declined' })
    declined()
    expect(await offerPairing('http://x.test', 'C1', 10)).toEqual({ ok: false, reason: 'missing' })
    expect(reached).toEqual([])
  })
})

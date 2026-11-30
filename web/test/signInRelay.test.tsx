import { afterEach, describe, expect, test } from 'bun:test'
import { cleanup, render } from '@testing-library/react'
import { askSignIn, describeAgent } from '../src/api/devices'
import { BrowserWait } from '../src/screens/settings/SignInSteps'

const relay = { from: 'http://127.0.0.1:7420/oauth/callback', to: 'http://localhost/app/oauth/callback' }
const marker = 'teste:relay'

type Asked = { source?: string; type?: string; id: string; from?: string; to?: string; url?: string; language?: string }

function agent(answers: Record<string, (asked: Asked) => unknown>) {
  document.documentElement.dataset.deviceRelay = marker
  const listen = (event: MessageEvent) => {
    const data = event.data as Asked | null
    const answer = data?.source === marker && data.type ? answers[data.type] : undefined
    if (!data || !answer) return
    window.dispatchEvent(new MessageEvent('message', { data: answer(data), source: window }))
  }
  window.addEventListener('message', listen)
  return () => window.removeEventListener('message', listen)
}

afterEach(() => {
  cleanup()
  delete document.documentElement.dataset.deviceRelay
})

describe('repasse do login pelo dispositivo pareado', () => {
  test('sem dispositivo na página responde não na hora', async () => {
    expect(await askSignIn(relay, 'https://idp.example.com/authorize')).toEqual({ ok: false, opened: false })
    expect(await describeAgent('pt-BR')).toBeNull()
  })

  test('o dispositivo diz o que oferece e os próprios textos na língua pedida', async () => {
    let asked = ''
    const stop = agent({
      'device-describe': (data) => {
        asked = data.language ?? ''
        return { source: marker, type: 'device-describe-done', id: data.id, offers: ['pair', 'sign-in', 3], texts: { signInConfirm: 'Confirme na sonda…', other: 'x' } }
      },
    })
    expect(await describeAgent('pt-BR')).toEqual({ offers: ['pair', 'sign-in'], texts: { signInConfirm: 'Confirme na sonda…', signInHint: undefined } })
    expect(asked).toBe('pt-BR')
    stop()
  })

  test('a resposta com o mesmo id confirma o repasse', async () => {
    let seen: Asked | null = null
    const stop = agent({
      'device-sign-in': (data) => {
        seen = data
        return { source: marker, type: 'device-sign-in-done', id: data.id, ok: true, opened: true }
      },
    })
    expect(await askSignIn(relay, 'https://idp.example.com/authorize')).toEqual({ ok: true, opened: true })
    expect(seen).toMatchObject({ from: relay.from, to: relay.to, url: 'https://idp.example.com/authorize' })
    stop()
  })

  test('uma resposta com outro id é ignorada', async () => {
    const stop = agent({ 'device-sign-in': () => ({ source: marker, type: 'device-sign-in-done', id: 'outro', ok: true }) })
    expect(await askSignIn(relay, 'https://idp.example.com/authorize', 200)).toEqual({ ok: false, opened: false })
    stop()
  })

  test('a recusa do dispositivo responde não', async () => {
    const stop = agent({ 'device-sign-in': (data) => ({ source: marker, type: 'device-sign-in-done', id: data.id, ok: false, reason: 'declined' }) })
    expect(await askSignIn(relay, 'https://idp.example.com/authorize')).toEqual({ ok: false, opened: false })
    stop()
  })

  test('a espera fala do dispositivo pareado e mantém o campo para colar', () => {
    const start = { flow: 'f', kind: 'redirect' as const, url: 'https://login.example.com/authorize', paste: true, relay }
    const view = render(<BrowserWait site="do Exemplo" start={start} relaying pasted="" onPasted={() => undefined} />)
    expect(view.getByText('Confirme no dispositivo pareado…')).toBeTruthy()
    expect(view.getByText(/Se a página não voltar sozinha/)).toBeTruthy()
    expect(view.getByLabelText('Código ou endereço de retorno')).toBeTruthy()
  })

  test('os textos do dispositivo tomam o lugar dos do núcleo', () => {
    const start = { flow: 'f', kind: 'redirect' as const, url: 'https://login.example.com/authorize', paste: true, relay }
    const texts = { signInConfirm: 'Confirme na sonda…', signInHint: 'Cole o que a sonda mostrou.' }
    const view = render(<BrowserWait site="do Exemplo" start={start} relaying texts={texts} pasted="" onPasted={() => undefined} />)
    expect(view.getByText('Confirme na sonda…')).toBeTruthy()
    expect(view.getByText('Cole o que a sonda mostrou.')).toBeTruthy()
    expect(view.queryByText('Confirme no dispositivo pareado…')).toBeNull()
  })

  test('sem repasse não aparece a dica', () => {
    const start = { flow: 'f', kind: 'redirect' as const, url: 'https://login.example.com/authorize', paste: true }
    const view = render(<BrowserWait site="do Exemplo" start={start} pasted="" onPasted={() => undefined} />)
    expect(view.queryByText(/Se a página não voltar sozinha/)).toBeNull()
    expect(view.queryByText('Confirme no dispositivo pareado…')).toBeNull()
  })
})

import { describe, expect, test } from 'bun:test'
import { ROUTES, type LiveEvent } from '../src/api/contract'
import { followLive, httpApi, type LiveSource } from '../src/api/http'

function recorder(answer: unknown, status = 200) {
  const calls: { url: string; method: string; body: unknown }[] = []
  const fetcher = async (url: string, init?: RequestInit) => {
    calls.push({ url, method: init?.method ?? 'GET', body: init?.body ? JSON.parse(String(init.body)) : undefined })
    return new Response(JSON.stringify(answer), { status })
  }
  return { calls, fetcher }
}

describe('cliente HTTP', () => {
  test('cada ação vai para a rota do contrato', async () => {
    const { calls, fetcher } = recorder({})
    const api = httpApi(fetcher)
    await api.items()
    await api.rerun('7', 'ci')
    await api.step('7', 'ci', 2)
    await api.input('7', 'review', { action: 'approve', payload: { body: '' } })
    await api.call('c1', 'job.read', { job: 'r1' })
    await api.respond('s1', 'e1', { kind: 'plan', decision: 'approve' })
    await api.startSignIn('github', {})
    await api.pollSignIn({ flow: 'f1' })
    await api.saveBranding({ theme: 'dark' })
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      `GET ${ROUTES.items}`,
      'POST /api/items/7/rerun',
      'GET /api/items/7/steps/ci?attempt=2',
      'POST /api/items/7/steps/review/input',
      'POST /api/connections/c1/call',
      'POST /api/sessions/s1/respond',
      'POST /api/connections/github/start',
      'POST /api/connections/device/poll',
      'PUT /api/branding',
    ])
    expect(calls[4].body).toEqual({ action: 'job.read', args: { job: 'r1' } })
    expect(calls[5].body).toEqual({ event: 'e1', response: { kind: 'plan', decision: 'approve' } })
  })

  test('pergunta à parte vai para a rota side com texto e modelo', async () => {
    const { calls, fetcher } = recorder({ answer: 'Está rodando os testes.' })
    const answer = await httpApi(fetcher).side('s 1', { text: 'O que falta?', model: null })
    expect(answer).toEqual({ answer: 'Está rodando os testes.' })
    expect(calls).toEqual([{ url: '/api/sessions/s%201/side', method: 'POST', body: { text: 'O que falta?', model: null } }])
    expect(ROUTES.side('s1')).toBe('/api/sessions/s1/side')
  })

  test('/btw vai para a rota btw com a aplicação e o modelo', async () => {
    const { calls, fetcher } = recorder({ id: 'i9', workflow: 'btw' })
    const made = await httpApi(fetcher).btw({ text: 'o swagger está atualizado?', application: 'a1', model: 'opus' })
    expect(made).toMatchObject({ id: 'i9', workflow: 'btw' })
    expect(calls).toEqual([{ url: '/api/btw', method: 'POST', body: { text: 'o swagger está atualizado?', application: 'a1', model: 'opus' } }])
  })

  test('erro do servidor vira ApiError com a mensagem dele', async () => {
    const { fetcher } = recorder({ error: { code: 'missing', message: 'Item não existe' } }, 404)
    await expect(httpApi(fetcher).items()).rejects.toMatchObject({ status: 404, code: 'missing', message: 'Item não existe' })
  })

  test('o feed ignora eventos fora do contrato e ao reconectar pede o que perdeu desde o último', async () => {
    const sources: LiveSource[] = []
    const urls: string[] = []
    const got: LiveEvent[] = []
    const open = (url: string) => {
      const s: LiveSource = { onmessage: null, onopen: null, onerror: null, close: () => undefined }
      sources.push(s)
      urls.push(url)
      return s
    }
    const stop = followLive(open, (e) => got.push(e), () => undefined)
    sources[0].onopen?.()
    sources[0].onmessage?.({ data: JSON.stringify({ type: 'item.removed', id: '3' }), lastEventId: 'e1:7' })
    sources[0].onmessage?.({ data: JSON.stringify({ type: 'nada' }) })
    sources[0].onmessage?.({ data: 'não é json' })
    expect(got).toEqual([{ type: 'item.removed', id: '3' }])
    sources[0].onerror?.()
    await new Promise((done) => setTimeout(done, 600))
    expect(urls).toEqual(['/api/live', '/api/live?after=e1%3A7'])
    sources[1].onopen?.()
    expect(got).toHaveLength(1)
    stop()
  })

  test('se a primeira conexão do feed não abre, a próxima pede tudo de novo em vez de perder o que houve', async () => {
    const urls: string[] = []
    const sources: LiveSource[] = []
    const open = (url: string) => {
      const s: LiveSource = { onmessage: null, onopen: null, onerror: null, close: () => undefined }
      sources.push(s)
      urls.push(url)
      return s
    }
    const stop = followLive(open, () => undefined, () => undefined)
    sources[0].onerror?.()
    await new Promise((done) => setTimeout(done, 600))
    expect(urls).toEqual(['/api/live', '/api/live?after=0'])
    stop()
  })
})

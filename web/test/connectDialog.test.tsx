import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, within } from '@testing-library/react'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import { boot, stop } from '../src/api/store'
import { ConnectDialog } from '../src/screens/settings/ConnectDialog'
import { ConnectionCard } from '../src/screens/settings/ConnectionCard'
import { TooltipProvider } from '../src/ui/overlay'

afterEach(() => {
  cleanup()
  stop()
  localStorage.removeItem('mock:signIn')
})

async function opened(provider: string, resume?: (api: ReturnType<typeof mockApi>) => Promise<string>, onClose: () => void = () => undefined) {
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  setApi(api)
  await act(() => boot(api))
  const flow = resume ? await resume(api) : null
  const view = render(
    <TooltipProvider>
      <ConnectDialog provider={provider} resume={flow} onClose={onClose} />
    </TooltipProvider>,
  )
  return within(view.baseElement.querySelector('[role="dialog"]') as HTMLElement)
}

const wait = { timeout: 6000 }

describe('diálogo de conexão', () => {
  test('código de dispositivo leva à escolha de conta e ao estado conectado', async () => {
    const dialog = await opened('github')
    expect(dialog.getByText('Sua conta GitHub')).toBeTruthy()
    expect(dialog.getByText('Contas conectadas')).toBeTruthy()
    fireEvent.click(dialog.getByRole('button', { name: /Adicionar conta/ }))
    expect(await dialog.findByLabelText('Código de verificação', {}, wait)).toBeTruthy()
    expect(dialog.getByRole('button', { name: 'Cancelar' })).toBeTruthy()
    fireEvent.click(await dialog.findByRole('radio', { name: /acme/ }, wait))
    fireEvent.click(dialog.getByRole('button', { name: 'Salvar' }))
    expect(await dialog.findByText('Conectado', {}, wait)).toBeTruthy()
    expect(dialog.getByRole('button', { name: 'Concluir' })).toBeTruthy()
  }, 10000)

  test('cada forma de entrar diz o que dá acesso', async () => {
    const dialog = await opened('github')
    expect(dialog.getByText('Dá acesso a repositórios e pull requests, pipelines, com 24 ações')).toBeTruthy()
    fireEvent.click(dialog.getByRole('button', { name: /token/i }))
    expect(await dialog.findByText('Dá acesso a repositórios e pull requests, com 1 ação', {}, wait)).toBeTruthy()
  }, 10000)

  async function relayed(offers: string[]) {
    const marker = 'teste:relay'
    const asked: string[] = []
    const listen = (event: MessageEvent) => {
      const data = event.data as { source?: string; type?: string; id?: string } | null
      if (data?.source !== marker || !data.type || data.type.endsWith('-done')) return
      asked.push(data.type)
      if (data.type !== 'device-describe') return
      const told = { source: marker, type: 'device-describe-done', id: data.id, offers, texts: { signInConfirm: 'Confirme na sonda…' } }
      window.dispatchEvent(new MessageEvent('message', { data: told, source: window }))
    }
    window.addEventListener('message', listen)
    document.documentElement.dataset.deviceRelay = marker
    const base = mockApi({ tickMs: 0, delayMs: 0 })
    const relay = { from: 'http://127.0.0.1:1455/cb', to: 'http://localhost/oauth/callback' }
    const api = {
      ...base,
      startSignIn: async () => ({ flow: 'f-relay', kind: 'redirect' as const, url: 'https://login.example.com/authorize', paste: true, relay }),
      pollSignIn: async () => ({ state: 'pending' as const }),
    }
    setApi(api)
    await act(() => boot(api))
    const view = render(<TooltipProvider><ConnectDialog provider="chatgpt" onClose={() => undefined} /></TooltipProvider>)
    const dialog = within(view.baseElement.querySelector('[role="dialog"]') as HTMLElement)
    fireEvent.click(dialog.getByRole('button', { name: /Entrar com ChatGPT/ }))
    const stop = () => {
      window.removeEventListener('message', listen)
      delete document.documentElement.dataset.deviceRelay
    }
    return { dialog, asked, stop }
  }

  test('o dispositivo que oferece entradas mostra o próprio texto e recebe o repasse', async () => {
    const { dialog, asked, stop: end } = await relayed(['pair', 'sign-in'])
    expect(await dialog.findByText('Confirme na sonda…', {}, wait)).toBeTruthy()
    expect(asked).toEqual(['device-describe', 'device-sign-in'])
    end()
  }, 10000)

  test('o dispositivo que não oferece entradas não recebe o repasse', async () => {
    const { dialog, asked, stop: end } = await relayed(['pair'])
    expect(await dialog.findByLabelText('Código ou endereço de retorno', {}, wait)).toBeTruthy()
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)))
    expect(dialog.queryByText(/Confirme/)).toBeNull()
    expect(asked).toEqual(['device-describe'])
    end()
  }, 10000)

  test('provedor de IA usa o mesmo passo do navegador e o mesmo fim', async () => {
    const dialog = await opened('chatgpt')
    fireEvent.click(dialog.getByRole('button', { name: /Entrar com ChatGPT/ }))
    const pasted = await dialog.findByLabelText('Código ou endereço de retorno', {}, wait)
    fireEvent.change(pasted, { target: { value: 'http://localhost:1455/callback?code=abc' } })
    fireEvent.click(dialog.getByRole('button', { name: 'Concluir' }))
    expect(await dialog.findByText('Conectado', {}, wait)).toBeTruthy()
  }, 10000)

  test('o API token conecta sem navegador e o campo esconde o token', async () => {
    const dialog = await opened('zephyr')
    fireEvent.click(dialog.getByRole('button', { name: 'Usar API token' }))
    const token = (await dialog.findByLabelText(/^API token do Zephyr/, {}, wait)) as HTMLInputElement
    expect(token.type).toBe('password')
    expect(dialog.queryByText(/Zephyr API Access Tokens/)).toBeNull()
    expect((dialog.getByRole('button', { name: /Conectar/ }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.change(token, { target: { value: 'zt-123' } })
    fireEvent.click(dialog.getByRole('button', { name: /Conectar/ }))
    expect(await dialog.findByText('Conectado', {}, wait)).toBeTruthy()
  }, 10000)

  test('a credencial de conta de serviço é o caminho principal e entra com o método dela', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    const sent: (string | undefined)[] = []
    const start = api.startSignIn
    api.startSignIn = (provider, fields, method) => {
      sent.push(method)
      return start(provider, fields, method)
    }
    setApi(api)
    await act(() => boot(api))
    const view = render(
      <TooltipProvider>
        <ConnectDialog provider="datadog" onClose={() => undefined} />
      </TooltipProvider>,
    )
    const dialog = within(view.baseElement.querySelector('[role="dialog"]') as HTMLElement)
    const key = (await dialog.findByLabelText(/^Application key da conta de serviço/, {}, wait)) as HTMLInputElement
    expect(key.type).toBe('password')
    expect(dialog.queryByRole('button', { name: /Entrar com/ })).toBeNull()
    fireEvent.change(key, { target: { value: 'dd-app-1' } })
    fireEvent.click(dialog.getByRole('button', { name: /Adicionar conta|Conectar/ }))
    expect(await dialog.findByText('Conectado', {}, wait)).toBeTruthy()
    expect(sent).toEqual(['api_token'])
  }, 10000)

  test('o provedor de IA também entra com a API key que declara e manda o método dela', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    const sent: (string | undefined)[] = []
    const start = api.startSignIn
    api.startSignIn = (provider, fields, method) => {
      sent.push(method)
      return start(provider, fields, method)
    }
    setApi(api)
    await act(() => boot(api))
    const view = render(
      <TooltipProvider>
        <ConnectDialog provider="grok" onClose={() => undefined} />
      </TooltipProvider>,
    )
    const dialog = within(view.baseElement.querySelector('[role="dialog"]') as HTMLElement)
    fireEvent.click(await dialog.findByRole('button', { name: 'Usar uma API key da xAI' }, wait))
    const key = (await dialog.findByLabelText(/^API key da xAI/, {}, wait)) as HTMLInputElement
    expect(key.type).toBe('password')
    fireEvent.change(key, { target: { value: 'xai-1' } })
    fireEvent.click(dialog.getByRole('button', { name: /Adicionar conta|Conectar/ }))
    expect(await dialog.findByText('Conectado', {}, wait)).toBeTruthy()
    expect(sent).toEqual(['api_key'])
  }, 10000)

  test('no modo compartilhado a API key do provedor de IA é o caminho principal', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    const listed = api.connections
    api.connections = () =>
      listed().then((all) => ({
        ...all,
        providers: all.providers.map((p) => {
          const way = p.alternatives?.[0]
          if (p.key !== 'grok' || !way) return p
          return { ...p, signIn: way.signIn, fields: way.fields, button: way.button, site: way.site, method: way.key, label: way.label, alternatives: [] }
        }),
      }))
    const sent: (string | undefined)[] = []
    const start = api.startSignIn
    api.startSignIn = (provider, fields, method) => {
      sent.push(method)
      return start(provider, fields, method)
    }
    setApi(api)
    await act(() => boot(api))
    const view = render(
      <TooltipProvider>
        <ConnectDialog provider="grok" onClose={() => undefined} />
      </TooltipProvider>,
    )
    const dialog = within(view.baseElement.querySelector('[role="dialog"]') as HTMLElement)
    const key = (await dialog.findByLabelText(/^API key da xAI/, {}, wait)) as HTMLInputElement
    expect(dialog.queryByRole('button', { name: /Entrar com/ })).toBeNull()
    fireEvent.change(key, { target: { value: 'xai-1' } })
    fireEvent.click(dialog.getByRole('button', { name: /Adicionar conta|Conectar/ }))
    expect(await dialog.findByText('Conectado', {}, wait)).toBeTruthy()
    expect(sent).toEqual(['api_key'])
  }, 10000)

  test('campo opcional em branco não bloqueia a conexão', async () => {
    const dialog = await opened('sonar')
    const token = (await dialog.findByLabelText(/^Token/, {}, wait)) as HTMLInputElement
    expect((dialog.getByRole('button', { name: /Adicionar conta/ }) as HTMLButtonElement).disabled).toBe(true)
    fireEvent.change(token, { target: { value: 'squ_1' } })
    expect((dialog.getByRole('button', { name: /Adicionar conta/ }) as HTMLButtonElement).disabled).toBe(false)
  }, 10000)

  test('a recusa volta ao início com o erro no mesmo lugar', async () => {
    localStorage.setItem('mock:signIn', 'failed')
    const dialog = await opened('jira')
    fireEvent.click(dialog.getByRole('button', { name: /Adicionar conta/ }))
    expect(await dialog.findByText(/Aguardando a autorização/, {}, wait)).toBeTruthy()
    expect((await dialog.findByRole('alert', {}, wait)).textContent).toContain('recusada')
    expect(dialog.getByRole('button', { name: /Adicionar conta/ })).toBeTruthy()
  }, 10000)

  test('a volta do login na mesma aba conclui a entrada e fecha o diálogo', async () => {
    let closed = false
    const dialog = await opened('chatgpt', async (api) => (await api.startSignIn('chatgpt', {})).flow, () => {
      closed = true
    })
    expect(dialog.getByText(/Concluindo a conexão/)).toBeTruthy()
    for (let i = 0; i < 60 && !closed; i++) await act(() => new Promise((r) => setTimeout(r, 100)))
    expect(closed).toBe(true)
  }, 10000)
})

describe('assinatura pessoal no modo compartilhado', () => {
  test('a conta que as execuções não usam aparece marcada com o motivo', async () => {
    const dialog = await opened('kiro')
    expect(dialog.getByText('Kiro Pro · bruno@acme.com.br')).toBeTruthy()
    expect(dialog.getByText(/as execuções não usam esta assinatura pessoal/)).toBeTruthy()
  }, 10000)

  test('o cartão do provedor só com contas não usadas avisa em vez de dizer conectado', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi(api)
    await act(() => boot(api))
    const listed = await api.connections()
    const kiro = listed.providers.find((p) => p.key === 'kiro')
    if (!kiro) throw new Error('kiro')
    const accounts = listed.connections.filter((c) => c.provider === 'kiro')
    const view = render(
      <TooltipProvider>
        <ConnectionCard provider={kiro} accounts={accounts} onConnect={() => undefined} />
      </TooltipProvider>,
    )
    expect(view.getByText('Não usada aqui').closest('button')).toBeTruthy()
    expect(view.queryByLabelText('Conectado')).toBeNull()
  }, 10000)
})

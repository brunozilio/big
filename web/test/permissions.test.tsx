import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { setApi } from '../src/api'
import { httpApi } from '../src/api/http'
import { mockApi } from '../src/api/mock'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import type { Grant } from '../src/api/settingsContract'
import { PermissionsView, grantOf, ruleOf, withBehavior } from '../src/screens/settings/Permissions'
import { PermissionBlock } from '../src/chat/actionBlocks'
import { ChipPicker } from '../src/ui/chipPicker'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch

beforeEach(() => setApi(httpApi()))

afterEach(() => {
  setApi(null)
  cleanup()
  globalThis.fetch = realFetch
})

function serve(start: Grant[], suggestions: unknown[] = [], broken: unknown = null) {
  let grants = start
  let problem = broken
  const puts: Grant[][] = []
  let discovery: unknown = { state: 'idle' }
  setApi(httpApi())
  globalThis.fetch = (async (path: string, init?: RequestInit) => {
    if (String(path).endsWith('/revoke')) {
      const gone = JSON.parse(String(init?.body)) as Grant
      grants = grants.filter((grant) => !(grant.kind === gone.kind && grant.value === gone.value))
      return new Response(JSON.stringify({ grants, problem }), { status: 200 })
    }
    if (String(path).endsWith('/discover')) {
      discovery = init?.method === 'POST' ? { state: 'ready', suggestions } : init?.method === 'DELETE' ? { state: 'idle' } : discovery
      return new Response(JSON.stringify(discovery), { status: 200 })
    }
    if (init?.method === 'PUT') {
      grants = (JSON.parse(String(init.body)) as { grants: Grant[] }).grants
      puts.push(grants)
      problem = null
      if (grants.some((grant) => grant.value === '*' && grant.behavior !== 'deny')) {
        return new Response(JSON.stringify({ error: { code: 'bad_request', message: '* liberaria tudo; nomeie os comandos ou sites, ou negue.' } }), { status: 400 })
      }
    }
    return new Response(JSON.stringify({ grants, problem }), { status: 200 })
  }) as typeof fetch
  return puts
}

describe('aba de permissões', () => {
  test('as regras se escrevem como no Claude Code', () => {
    expect(grantOf('Bash(cargo test:*)')).toEqual({ kind: 'command', value: 'cargo test' })
    expect(grantOf('Bash(git status)')).toEqual({ kind: 'command', value: 'git status' })
    expect(grantOf('Bash')).toEqual({ kind: 'command', value: '*' })
    expect(grantOf('WebFetch(domain:gov.br)')).toEqual({ kind: 'site', value: 'gov.br' })
    expect(grantOf('Site(docs.rs)')).toEqual({ kind: 'site', value: 'docs.rs' })
    expect(grantOf('Site(*.gov.br)')).toEqual({ kind: 'site', value: '*.gov.br' })
    expect(grantOf('mcp__atlassian__*')).toEqual({ kind: 'tool', value: 'mcp__atlassian__*' })
    expect(grantOf('   ')).toBeNull()
    expect(grantOf('Site(https://www.gov.br/pt-br)')).toEqual({ kind: 'site', value: 'www.gov.br' })
    expect(grantOf('mcp__jira__search')).toEqual({ kind: 'tool', value: 'mcp__jira__search' })
    for (const bad of ['qualquer coisa', 'Bash()', 'Site(gov)', 'Site(não é site)', 'Foo(bar)', 'mcp__jira', 'mcp__x__y__z', 'rm -rf /', 'webfetch']) {
      expect(grantOf(bad)).toBeNull()
    }
    for (const grant of [{ kind: 'command', value: 'cargo test' }, { kind: 'site', value: 'gov.br' }, { kind: 'tool', value: 'WebSearch' }] as Grant[]) {
      expect(grantOf(ruleOf(grant))).toEqual(grant)
    }
  })

  test('uma lista só: adiciona pelo campo do topo e remove pela linha', async () => {
    const puts = serve([{ kind: 'command', value: 'cargo test' }, { kind: 'site', value: 'gov.br' }])
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    const list = await view.findByRole('list', { name: 'Permissões' })
    await waitFor(() => expect(list.textContent).toContain('Bash(cargo test:*)'))
    expect(list.textContent).toContain('Site(gov.br)')
    const box = view.getByLabelText('Adicionar regra…')
    fireEvent.change(box, { target: { value: 'Bash(git status)' } })
    fireEvent.submit(box)
    await waitFor(() => expect(list.textContent).toContain('Bash(git status:*)'))
    fireEvent.click(view.getByLabelText('Revogar Bash(cargo test:*)'))
    await waitFor(() => expect(list.textContent).not.toContain('cargo test'))
    expect(puts).toEqual([[{ kind: 'command', value: 'git status', behavior: 'allow' }, { kind: 'command', value: 'cargo test' }, { kind: 'site', value: 'gov.br' }]])
    expect(list.textContent).toContain('Bash(git status:*)')
  })

  test('salvar por cima do que outra pessoa mudou é recusado e mostra a lista de agora', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi(api)
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    const list = await view.findByRole('list', { name: 'Permissões' })
    await waitFor(() => expect(list.textContent).toContain('Site(example.org)'))
    await api.revokePermission({ kind: 'site', value: 'example.org' })
    const box = view.getByLabelText('Adicionar regra…')
    fireEvent.change(box, { target: { value: 'Bash(make)' } })
    fireEvent.submit(box)
    expect((await view.findByRole('alert')).textContent).toContain('Outra pessoa mudou')
    await waitFor(() => expect(list.textContent).not.toContain('Site(example.org)'))
    expect((await api.permissions()).grants.some((grant) => grant.value === 'example.org' || grant.value === 'make')).toBe(false)
  })

  test('a concessão aprovada diz quando, a padrão diz Padrão, e revogar tira só ela', async () => {
    const at = new Date(2026, 10, 3, 12).getTime()
    const ends = new Date(2026, 11, 3, 12).getTime()
    serve([
      { kind: 'command', value: 'cargo nextest', expiresAt: ends, source: { via: 'approval', at, session: 's-1' } },
      { kind: 'command', value: 'make deploy', scope: { session: 's-1' }, source: { via: 'approval', at } },
      { kind: 'site', value: 'gov.br', source: { via: 'settings', at } },
      { kind: 'command', value: 'git status', source: { via: 'defaults', at } },
      { kind: 'command', value: 'git push', behavior: 'deny' },
    ])
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    const list = await view.findByRole('list', { name: 'Permissões' })
    await waitFor(() => expect(list.textContent).toContain('Aprovado em 3 de nov.'))
    expect(list.textContent).toContain('Padrão')
    expect(list.textContent).not.toContain('Adicionado')
    expect(list.textContent).not.toContain('até')
    expect(list.textContent).not.toContain('conversa')
    expect(view.getByLabelText('Remover Bash(git push:*)')).toBeTruthy()
    fireEvent.click(view.getByLabelText('Revogar Bash(cargo nextest:*)'))
    await waitFor(() => expect(list.textContent).not.toContain('cargo nextest'))
    expect(list.textContent).toContain('make deploy')
  })

  test('descobrir traz tudo marcado e só entra o que ficou marcado', async () => {
    const suggestions = [
      { grant: { kind: 'command', value: 'bun test' }, why: 'script test do package.json' },
      { grant: { kind: 'site', value: 'docs.rs' }, why: 'lido 9× em 4 sessões' },
    ]
    const puts = serve([{ kind: 'command', value: 'cargo test' }], suggestions)
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    fireEvent.click(await view.findByRole('button', { name: /Descobrir permissões/ }))
    const bun = await view.findByRole('checkbox', { name: 'Bash(bun test:*)' })
    const docs = view.getByRole('checkbox', { name: 'Site(docs.rs)' })
    expect(bun.getAttribute('data-state')).toBe('checked')
    expect(docs.getAttribute('data-state')).toBe('checked')
    expect(view.getByText('script test do package.json')).toBeTruthy()
    fireEvent.click(docs)
    fireEvent.click(view.getByRole('button', { name: 'Adicionar 1' }))
    await waitFor(() => expect(puts.length).toBe(1))
    expect(puts[0]).toEqual([{ kind: 'command', value: 'bun test' }, { kind: 'command', value: 'cargo test' }])
    expect(view.queryByRole('checkbox')).toBeNull()
  })

  test('ao voltar à tela, a descoberta que rodou em segundo plano aparece', async () => {
    const suggestions = [{ grant: { kind: 'command', value: 'bun test' }, why: '' }]
    serve([], suggestions)
    const first = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    fireEvent.click(await first.findByRole('button', { name: /Descobrir permissões/ }))
    await first.findByRole('checkbox', { name: 'Bash(bun test:*)' })
    first.unmount()
    const again = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    expect(await again.findByRole('checkbox', { name: 'Bash(bun test:*)' })).toBeTruthy()
  })

  test('regra inválida ou repetida não entra e diz o porquê', async () => {
    const puts = serve([{ kind: 'command', value: 'cargo test' }])
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    const box = await view.findByLabelText('Adicionar regra…')
    fireEvent.change(box, { target: { value: 'qualquer coisa' } })
    fireEvent.submit(box)
    expect((await view.findByRole('alert')).textContent).toContain('Regra inválida')
    fireEvent.change(box, { target: { value: 'Bash(cargo test:*)' } })
    expect(view.queryByRole('alert')).toBeNull()
    fireEvent.submit(box)
    expect((await view.findByRole('alert')).textContent).toContain('já está na lista')
    expect(puts).toEqual([])
  })

  test('uma lista salva corrompida avisa que valem as últimas regras boas e some ao salvar', async () => {
    serve([{ kind: 'command', value: 'git push', behavior: 'deny' }], [], { fallback: 'last_good', error: 'schema_version None is not 1' })
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    const alert = await view.findByRole('alert')
    expect(alert.textContent).toContain('Valem as últimas regras boas')
    expect(alert.textContent).toContain('schema_version None is not 1')
    const box = view.getByLabelText('Adicionar regra…')
    fireEvent.change(box, { target: { value: 'Bash(ls)' } })
    fireEvent.submit(box)
    await waitFor(() => expect(view.queryAllByRole('alert')).toHaveLength(0))
  })

  test('sem cópia boa, avisa que comandos e sites estão negados', async () => {
    serve([], [], { fallback: 'closed', error: 'expected the saved grants' })
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    expect((await view.findByRole('alert')).textContent).toContain('Comandos e sites estão negados')
  })

  test('regras salvas que liberavam tudo aparecem como deixadas de fora', async () => {
    serve([{ kind: 'command', value: 'ls' }], [], { dropped: [{ kind: 'command', value: '*', behavior: 'allow' }, { kind: 'site', value: '*', behavior: 'ask' }] })
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    const alert = await view.findByRole('alert')
    expect(alert.textContent).toContain('foram deixadas de fora: Bash, Site(*)')
    expect(alert.textContent).not.toContain('corrompida')
  })

  test('liberar tudo com * é recusado e diz o porquê', async () => {
    serve([])
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    const box = await view.findByLabelText('Adicionar regra…')
    fireEvent.change(box, { target: { value: 'Bash' } })
    fireEvent.submit(box)
    expect((await view.findByRole('alert')).textContent).toContain('liberaria tudo')
  })

  test('cada regra diz se permite, sempre pergunta ou nega', async () => {
    const puts = serve([{ kind: 'command', value: 'cargo test' }, { kind: 'command', value: 'git push', behavior: 'ask' }, { kind: 'site', value: 'evil.dev', behavior: 'deny' }])
    const view = render(<TooltipProvider><PermissionsView /></TooltipProvider>)
    const push = await view.findByRole('combobox', { name: 'O que fazer com Bash(git push:*)' })
    expect(push.textContent).toContain('Sempre perguntar')
    expect(view.getByRole('combobox', { name: 'O que fazer com Bash(cargo test:*)' }).textContent).toContain('Permitir')
    expect(view.getByRole('combobox', { name: 'O que fazer com Site(evil.dev)' }).textContent).toContain('Negar')
    fireEvent.click(push)
    const choices = await view.findAllByRole('option')
    expect(choices.map((c) => c.textContent)).toEqual(['Permitir1', 'Sempre perguntar2', 'Negar3'])
    expect(choices[1].getAttribute('aria-selected')).toBe('true')
    fireEvent.click(choices[2])
    await waitFor(() => expect(puts.length).toBe(1))
    expect(puts[0][1]).toEqual({ kind: 'command', value: 'git push', behavior: 'deny' })
    fireEvent.click(view.getByRole('combobox', { name: 'O que fazer com Site(evil.dev)' }))
    fireEvent.keyDown(await view.findByLabelText('Mudar para…'), { key: '1' })
    await waitFor(() => expect(puts.length).toBe(2))
    expect(puts[1][2]).toEqual({ kind: 'site', value: 'evil.dev', behavior: 'allow' })
    const grants: Grant[] = [{ kind: 'command', value: 'ls' }, { kind: 'site', value: 'gov.br' }]
    expect(withBehavior(grants, { kind: 'site', value: 'gov.br' }, 'deny')).toEqual([{ kind: 'command', value: 'ls' }, { kind: 'site', value: 'gov.br', behavior: 'deny' }])
  })

  test('pedido de uma regra "sempre perguntar" não oferece "Sempre permitir"', () => {
    const event = (rememberable?: boolean) => ({ id: 'p', at: '', type: 'permission', tool: 'Bash', detail: 'git push', risk: 'medium', resolution: 'pending', rememberable }) as never
    const respond = async () => {}
    const asked = render(<TooltipProvider><PermissionBlock event={event(false)} respond={respond} /></TooltipProvider>)
    expect(asked.queryByRole('button', { name: /Sempre permitir/ })).toBeNull()
    expect(asked.getByRole('button', { name: /Negar/ })).toBeTruthy()
    cleanup()
    const plain = render(<TooltipProvider><PermissionBlock event={event(undefined)} respond={respond} /></TooltipProvider>)
    expect(plain.getByRole('button', { name: /Sempre permitir/ })).toBeTruthy()
  })

  test('o cartão lembra pelo alcance oferecido: o mais amplo no botão, os outros na seta, sem o só nesta conversa', async () => {
    const sent: unknown[] = []
    const respond = async (_id: string, response: unknown) => {
      sent.push(response)
    }
    const event = { id: 'p', at: '', type: 'permission', tool: 'Bash', detail: 'make deploy', risk: 'medium', resolution: 'pending', rememberable: true, scopes: ['turn', 'session', 'always'], ttl: 30 * 86400 } as never
    const view = render(<TooltipProvider><PermissionBlock event={event} respond={respond} /></TooltipProvider>)
    expect(view.queryByRole('button', { name: /Sempre permitir/ })).toBeNull()
    fireEvent.click(view.getByRole('button', { name: 'Permitir por 30 dias' }))
    await waitFor(() => expect(sent).toEqual([{ kind: 'permission', decision: 'always', scope: 'always' }]))
    fireEvent.keyDown(view.getByRole('button', { name: 'Outro alcance' }), { key: 'Enter' })
    expect((await view.findAllByRole('menuitem')).map((item) => item.textContent)).toEqual(['Permitir nesta resposta'])
    fireEvent.click(view.getByRole('menuitem', { name: 'Permitir nesta resposta' }))
    await waitFor(() => expect(sent[1]).toEqual({ kind: 'permission', decision: 'allowed', scope: 'turn' }))
  })

  test('texto livre só se lembra nesta resposta, sem seta', () => {
    const event = { id: 'p', at: '', type: 'permission', tool: 'mcp__c__x_tracker_comment', detail: 'comentar', risk: 'low', resolution: 'pending', rememberable: true, scopes: ['turn'] } as never
    const view = render(<TooltipProvider><PermissionBlock event={event} respond={async () => {}} /></TooltipProvider>)
    expect(view.getByRole('button', { name: 'Permitir nesta resposta' })).toBeTruthy()
    expect(view.queryByRole('button', { name: 'Outro alcance' })).toBeNull()
    expect(view.queryByRole('button', { name: /Sempre permitir|dias/ })).toBeNull()
  })

  test('uma ação do seletor tem atalho de letra quando a busca está vazia', async () => {
    let added = 0
    const view = render(<TooltipProvider><ChipPicker label="Aplicação" value="a" options={[{ value: 'a', label: 'Checkout' }, { value: 'b', label: 'Nexus' }]} actions={[{ key: 'add', label: 'Adicionar aplicação', shortcut: 'N', onSelect: () => (added += 1) }]} onChange={() => undefined} /></TooltipProvider>)
    fireEvent.click(view.getByRole('combobox', { name: 'Aplicação' }))
    const search = await view.findByLabelText('Aplicação…')
    expect((await view.findByRole('option', { name: 'Adicionar aplicação' })).textContent).toContain('N')
    fireEvent.change(search, { target: { value: 'n' } })
    fireEvent.keyDown(search, { key: 'N' })
    expect(added).toBe(0)
    fireEvent.change(search, { target: { value: '' } })
    fireEvent.keyDown(search, { key: 'n' })
    expect(added).toBe(1)
    expect(view.queryByRole('option')).toBeNull()
  })
})

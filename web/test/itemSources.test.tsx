import { afterEach, describe, expect, test } from 'bun:test'
import type { Application, Connections, PickSpec, Provider } from '@/api/contract'
import { cleanup, render } from '@testing-library/react'
import { TooltipProvider } from '@/ui/overlay'
import { mockApi } from '@/api/mock'
import { gitOf, placesOf } from '@/screens/items/NewItem'
import { matchesRow, offersOf, sourcesOf, targetsOf, typedSubject, type Offer } from '@/screens/items/picks'

afterEach(cleanup)

const app: Application = {
  id: 'a1', name: 'Loja', bindings: { tracker: { connection: 'c-jira', value: 'APP', more: [{ value: 'OPS' }] } },
  repositories: [
    { id: 'r1', bindings: { code: { connection: 'c-code', value: 'acme/web' } }, directory: '/p/web', run: [], verify: [] },
    { id: 'r2', bindings: {}, directory: '/p/infra', run: [], verify: [] },
  ],
}

const spec = (over: Partial<PickSpec>): PickSpec => ({
  key: 'x', capability: 'code', label: 'X', placeholder: null, empty: null, icon: null, scope: 'repository',
  badge: null, becomes: { source: 'pull_request' }, typed: [], excludes: [], searches: false, ...over,
})

const provider = (key: string, picks: PickSpec[]) => ({ key, name: key, picks }) as Provider
const offer = (over: Partial<PickSpec>, connections: string[]): Offer => ({
  id: 'p:x', spec: spec(over), provider: provider('p', []), connections: connections.map((id) => ({ id, provider: 'p', label: id, account: '', capabilities: [], status: 'ok' })),
})

describe('opções do composer declaradas pelo conector', () => {
  test('cada conexão oferece as opções do provedor para as capacidades que ela tem', () => {
    const listed = {
      connections: [
        { id: 'c1', provider: 'gh', label: 'a', account: '', capabilities: ['code'], status: 'ok' },
        { id: 'c2', provider: 'gh', label: 'b', account: '', capabilities: ['code'], status: 'ok' },
        { id: 'c3', provider: 'jira', label: 'j', account: '', capabilities: [], status: 'ok' },
      ],
      providers: [provider('gh', [spec({ key: 'pull' }), spec({ key: 'branch', becomes: 'base' })]), provider('jira', [spec({ key: 'issue', capability: 'tracker' })])],
    } as unknown as Connections
    const offers = offersOf(listed)
    expect(offers.map((o) => [o.id, o.connections.map((c) => c.id)])).toEqual([['gh:pull', ['c1', 'c2']], ['gh:branch', ['c1', 'c2']]])
    expect(offersOf(null)).toEqual([])
  })

  test('os alvos saem do vínculo da aplicação ou de cada repositório', () => {
    expect(targetsOf(offer({ scope: 'repository' }, ['c-code']), app)).toEqual([{ connection: 'c-code', bound: 'acme/web', place: 'r1', name: 'acme/web' }])
    expect(targetsOf(offer({ scope: 'repository' }, ['outra']), app)).toEqual([])
    const tracker = offer({ capability: 'tracker', scope: 'application' }, ['c-jira'])
    expect(targetsOf(tracker, app).map((t) => t.bound)).toEqual(['APP', 'OPS'])
    expect(targetsOf(offer({ capability: 'tracker', scope: 'application' }, ['c-x']), app)).toEqual([{ connection: 'c-x', bound: '', place: null, name: 'c-x' }])
  })

  test('o texto digitado vira referência pelos padrões declarados', () => {
    const typed = [
      { pattern: '^https?://[^/]+/(.+?)(?:/-)?/(?:pull|pulls|pull-requests|merge_requests)/(\\d+)', subject: '{1}#{2}' },
      { pattern: '^#?(\\d+)$', subject: '{bound}#{1}' },
      { pattern: '^(.+#\\d+)$', subject: '{1}' },
    ]
    const one = [{ connection: 'c', bound: 'acme/web', place: 'r1', name: 'acme/web' }]
    expect(typedSubject(typed, 'https://code.test/acme/web/pull/12', [])).toBe('acme/web#12')
    expect(typedSubject(typed, 'https://code.test/grupo/app/-/merge_requests/3', [])).toBe('grupo/app#3')
    expect(typedSubject(typed, ' #7 ', one)).toBe('acme/web#7')
    expect(typedSubject(typed, '7', [])).toBeNull()
    expect(typedSubject(typed, 'acme/api#4', one)).toBe('acme/api#4')
    expect(typedSubject(typed, '  ', one)).toBeNull()
    expect(typedSubject([{ pattern: '(', subject: '{1}' }], 'x', one)).toBeNull()
  })

  test('as linhas filtram por chave, título e detalhe; o escolhido vira origem e a base não', () => {
    const row = { key: 'acme/web#42', title: 'Corrigir frete', detail: 'fix/frete', badge: false, default: false, muted: false }
    expect(matchesRow(row, '42')).toBe(true)
    expect(matchesRow(row, 'FRETE')).toBe(true)
    expect(matchesRow(row, 'bia')).toBe(false)
    expect(sourcesOf([
      { offer: offer({}, []), connection: null, row },
      { offer: offer({ becomes: 'base' }, []), connection: 'c', row: { ...row, key: 'main' } },
      { offer: offer({ becomes: { source: 'issue' } }, []), connection: 'c-jira', row: { ...row, key: 'APP-1' } },
    ])).toEqual([
      { kind: 'pull_request', connection: null, subject: 'acme/web#42' },
      { kind: 'issue', connection: 'c-jira', subject: 'APP-1' },
    ])
  })

  test('o branch base só vai para os repositórios preenchidos', () => {
    expect(placesOf(app)).toEqual([{ id: 'r1', name: 'acme/web' }, { id: 'r2', name: 'infra' }])
    expect(placesOf(null)).toEqual([{ id: '', name: 'Repositório' }])
    expect(gitOf({ r1: ' release/2 ' }, placesOf(app))).toEqual({ r1: { base: 'release/2' } })
    expect(gitOf({ r1: ' ' }, placesOf(app))).toBeUndefined()
  })

  test('o mock responde cada opção e cria o item de pull request com base', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    expect((await api.call('c-gh', 'pick', { pick: 'branch', query: 'rel', bound: 'acme/web' })).map((r) => r.key)).toEqual(['release/2.4'])
    expect((await api.call('c-gh', 'pick', { pick: 'pull', query: '', bound: 'acme/web' })).map((r) => r.key)).toEqual(['acme/web#42', 'acme/web#38'])
    const apps = await api.applications()
    const chosen = apps[0]
    const repo = chosen.repositories[0]
    const it = await api.createItem({
      application: chosen.id, text: '', model: 'claude-opus', effort: 'medium', attachments: [],
      sources: [{ kind: 'pull_request', connection: null, subject: 'acme/checkout#9' }],
      git: { [repo.id]: { base: 'develop' } },
    })
    expect(it.sources.map((s) => [s.kind, s.key])).toEqual([['pull_request', 'acme/checkout#9']])
    expect(it.git).toEqual([{ repository: repo.id, name: repo.bindings?.code?.value ?? repo.directory, base: 'develop', head: null }])
  })
})

describe('tipo de origem declarado pelo conector', () => {
  test('o nome do tipo vem da opção que o declara', async () => {
    const { declaredKind, sourceLabel } = await import('@/screens/items/parts')
    const task = spec({ key: 'task', capability: 'tracker', icon: 'task', becomes: { source: 'task', label: 'Tarefa' } })
    const listed = { connections: [], providers: [provider('x', [spec({ key: 'branch', becomes: 'base' }), task])] } as unknown as Connections
    expect(declaredKind(listed, 'task')).toBe(task)
    expect(declaredKind(listed, 'nada')).toBeNull()
    const source = { kind: 'task', key: 'T-9', connection: null, repository: null, provider: null, name: null, logo: null, url: null }
    expect(sourceLabel(source, task)).toBe('Tarefa T-9')
    expect(sourceLabel(source, null)).toBe('task T-9')
    expect(sourceLabel({ ...source, kind: 'issue' })).toBe('issue T-9')
  })

  test('uma origem sem provedor aparece com o ícone do tipo, sem quebrar a tela', async () => {
    const { OriginKey } = await import('@/screens/items/parts')
    const origin = { kind: 'branch', key: 'feat/x', connection: '', repository: 'r', provider: null, name: null, logo: null, url: null }
    const view = render(<TooltipProvider><OriginKey origin={origin} /></TooltipProvider>)
    expect(view.getByText('feat/x')).toBeTruthy()
  })
})

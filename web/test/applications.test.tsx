import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { api, setApi } from '../src/api'
import type { Api, Application, ApplicationDraft, Connections, DirListing, NewItem as NewItemInput } from '../src/api/contract'
import { setMe } from '../src/api/me'
import { mockApi } from '../src/api/mock'
import { MOCK_HOME } from '../src/api/mock/applications'
import { boot, getState, stop } from '../src/api/store'
import { NewItem } from '../src/screens/items/NewItem'
import { ApplicationsView } from '../src/screens/settings/Applications'
import { boundText, fieldsOf, summaryText, groupedBySection, suggested, withBinding, withChoices } from '../src/screens/settings/bindings'
import { FolderDialog } from '../src/screens/settings/FolderDialog'
import { MemoryRouter, useLocation } from 'react-router-dom'
import { TooltipProvider } from '../src/ui/overlay'
import { clearToasts, Toaster } from '../src/ui/toast'

const fresh = () => mockApi({ tickMs: 0, delayMs: 0 })

async function started(api: Api = fresh()) {
  setApi(api)
  await act(async () => {
    await boot(api)
  })
  return api
}

function Where() {
  return <span data-testid="where">{useLocation().search}</span>
}

function listed(path = '/settings/applications') {
  return render(<MemoryRouter initialEntries={[path]}><TooltipProvider><Where /><Toaster closeLabel="Fechar aviso" /><ApplicationsView /></TooltipProvider></MemoryRouter>)
}

function expandRepositories(view: ReturnType<typeof listed>) {
  const closed = Array.from(view.container.querySelectorAll<HTMLElement>('[data-testid^="repository-"] button[aria-expanded="false"]'))
  closed.forEach((button) => fireEvent.click(button))
}

function openSection(view: ReturnType<typeof listed>, name: RegExp) {
  const header = view.getByRole('button', { name })
  if (header.getAttribute('aria-expanded') === 'false') fireEvent.click(header)
}

function withConnections(change: (found: Connections) => Connections): Api {
  const base = fresh()
  return { ...base, connections: async () => change(await base.connections()) }
}

beforeEach(() => localStorage.clear())
afterEach(() => {
  cleanup()
  clearToasts()
  stop()
  setApi(null)
})

describe('alteração por cima de outra', () => {
  test('salvar a partir de uma versão antiga avisa, não apaga a mudança do outro e mostra como está agora', async () => {
    const base = await started()
    const [seen] = await base.applications()
    await base.saveApplication({ ...seen, name: 'Mudado por outra pessoa' })
    await expect(base.saveApplication({ ...seen, name: 'Atrasado' })).rejects.toMatchObject({ status: 409, code: 'overtaken' })
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    fireEvent.change(await view.findByLabelText('Nome'), { target: { value: 'Atrasado' } })
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    await waitFor(() => expect(view.getAllByText(/Outra pessoa mudou isto/).length).toBeGreaterThan(0))
    expect((await base.applications())[0].name).toBe('Mudado por outra pessoa')
    await waitFor(() => expect(getState().applications?.[0].name).toBe('Mudado por outra pessoa'))
  })
})

describe('diálogo de pasta', () => {
  test('começa no início, entra nas pastas, mostra os repositórios e devolve a escolhida', async () => {
    setApi(fresh())
    const chosen: DirListing[] = []
    const view = render(<TooltipProvider><FolderDialog open start={null} onClose={() => undefined} onChoose={(l) => chosen.push(l)} /></TooltipProvider>)
    const list = await view.findByRole('list', { name: 'Pastas' })
    await waitFor(() => expect(within(list).getByText('projetos')).toBeTruthy())
    expect(view.getByTestId('folder-path').textContent).toBe(MOCK_HOME)
    fireEvent.click(within(list).getByText('projetos'))
    await waitFor(() => expect(within(list).getByText('checkout')).toBeTruthy())
    fireEvent.click(within(list).getByText('web'))
    await waitFor(() => expect(within(list).getByText('src')).toBeTruthy())
    fireEvent.click(view.getByRole('button', { name: 'Pasta de cima' }))
    await waitFor(() => expect(within(list).getByText('rascunhos')).toBeTruthy())
    expect(view.getByTestId('folder-path').textContent).toBe(`${MOCK_HOME}/projetos`)
    fireEvent.click(await within(list).findByText('web'))
    await waitFor(() => expect(within(list).getByText('src')).toBeTruthy())
    fireEvent.click(view.getByRole('button', { name: 'Escolher' }))
    expect(chosen[0].path).toBe(`${MOCK_HOME}/projetos/web`)
    expect(chosen[0].remote.ref).toBe('acme/web')
  })

  test('os valores extras de um vínculo não repetem o principal nem entre si', () => {
    const binding = { connection: 'c', value: 'APP', label: 'App' }
    expect(withChoices(binding, [{ value: 'OPS' }, { value: 'APP' }, { value: 'OPS' }])).toEqual({ ...binding, more: [{ value: 'OPS' }] })
    expect(withChoices({ ...binding, more: [{ value: 'OPS' }] }, [])).toEqual(binding)
  })

  test('o vínculo do repositório é sugerido pelo remote do git entre as opções do conector', async () => {
    const github = { key: 'github', name: 'GitHub', group: 'code', description: '', logo: '', signIn: 'device' as const, fields: [], multiple: true }
    const connection = { id: 'c-github', provider: 'github', label: 'acme', account: '', capabilities: ['code'], status: 'ok' as const }
    const fields = [{ capability: 'code', label: 'GitHub', sources: [{ connection, provider: github }] }]
    const listed = [{ value: 'acme/web', label: 'acme/web' }]
    setApi({ ...fresh(), call: (async (_connection: string, _action: string, args: { query?: string }) => listed.filter((o) => o.value === (args.query ?? '').toLowerCase())) as Api['call'] })
    expect(await suggested('ACME/web', fields, {})).toEqual({ code: { connection: 'c-github', value: 'acme/web', label: 'acme/web' } })
    expect(await suggested('acme/outro', fields, {})).toEqual({})
    const kept = { code: { connection: 'c-github', value: 'acme/api' } }
    expect(await suggested('acme/web', fields, kept)).toEqual(kept)
    expect(withBinding(kept, 'code', null)).toEqual({})
  })

  test('o resumo declarado pelo conector mostra só o campo escolhido, sem repetir', () => {
    const profile = (env: string) => ({ environment: { value: env }, account: { value: '1', label: 'Loja' }, role: { value: 'Admin' } })
    const binding = { connection: 'c', value: '', profiles: [profile('develop'), profile('production')] }
    expect(boundText(binding, { parts: ['{account}'], separator: ' · ' })).toBe('Loja')
    expect(boundText(binding, { parts: ['{environment}'], separator: ' | ' })).toBe('develop | production')
    expect(boundText({ connection: 'c', value: 'APP', label: 'App' })).toBe('App')
  })

  test('cada parte do resumo só aparece quando todos os seus campos existem', () => {
    const both = { connection: 'c', value: '', profiles: [{ account: { value: '1', label: 'Loja' }, region: { value: 'sa-east-1' } }] }
    expect(summaryText(both, { parts: ['{account}', ' · {region}'], separator: ', ' })).toBe('Loja · sa-east-1')
    const alone = { connection: 'c', value: '', profiles: [{ account: { value: '1', label: 'Loja' } }] }
    expect(summaryText(alone, { parts: ['{account}', ' ({region})'], separator: ', ' })).toBe('Loja')
    expect(summaryText(alone, { parts: ['{region}'], separator: ', ' })).toBe('')
    const two = { connection: 'c', value: '', profiles: [{ account: { value: '1', label: 'Loja' } }, { account: { value: '2', label: 'Caixa' } }] }
    expect(summaryText(two, { parts: ['{account}'], separator: ', ' })).toBe('Loja, Caixa')
    expect(summaryText({ connection: 'c', value: 'APP', label: 'App' }, { parts: ['Projeto {label}'], separator: '' })).toBe('Projeto App')
    expect(boundText({ connection: 'c', value: 'APP', label: 'App' }, { parts: ['{region}'], separator: '' })).toBe('App')
  })

  test('só há campo de vínculo quando um conector conectado o declara, no escopo que ele pede', () => {
    const veracode = { key: 'veracode', name: 'Veracode', group: 'security', description: '', logo: '', signIn: 'token' as const, fields: [], multiple: true, bindings: [{ capability: 'security', scope: 'repository' as const, label: 'Veracode' }] }
    const connection = { id: 'c-v', provider: 'veracode', label: 'Veracode', account: '', capabilities: ['security'], status: 'ok' as const }
    expect(fieldsOf([connection], [veracode], 'repository').map((f) => f.label)).toEqual(['Veracode'])
    expect(fieldsOf([connection], [veracode], 'application')).toEqual([])
    expect(fieldsOf([], [veracode], 'repository')).toEqual([])
  })
})

describe('aba Aplicações', () => {
  test('lista, cria pela pasta com o repositório sugerido e remove', async () => {
    await started()
    const view = listed()
    expect(view.getByText('Checkout')).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Nova aplicação' }))
    fireEvent.click(await view.findByRole('button', { name: 'Diretório local' }))
    const list = await view.findByRole('list', { name: 'Pastas' })
    fireEvent.click(await within(list).findByText('projetos'))
    fireEvent.click(await within(list).findByText('web'))
    await waitFor(() => expect(within(list).getByText('src')).toBeTruthy())
    fireEvent.click(view.getByRole('button', { name: 'Escolher' }))
    const name = (await view.findByLabelText('Nome')) as HTMLInputElement
    await waitFor(() => expect(name.value).toBe('web'))
    await waitFor(() => expect(view.getByRole('button', { name: 'Diretório local' }).textContent).toMatch(/^web.?acme\/web$/))
    expect(view.queryByRole('combobox', { name: 'GitHub' })).toBeNull()
    expect((view.getByLabelText('Rodar 1') as HTMLInputElement).value).toBe('')
    expect(view.getByRole('combobox', { name: 'Tipo' }).textContent).toContain('Aplicação')
    fireEvent.click(view.getByRole('button', { name: 'Variáveis de ambiente' }))
    fireEvent.change(await view.findByLabelText('Nome 1'), { target: { value: 'CYPRESS_BASE_URL' } })
    fireEvent.change(view.getByLabelText('Valor 1'), { target: { value: 'http://localhost:3000' } })
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    await waitFor(() => expect(getState().applications?.length).toBe(2))
    const made = getState().applications?.[1]
    expect(made?.repositories[0]).toMatchObject({ directory: `${MOCK_HOME}/projetos/web`, bindings: { code: { connection: 'c-github', value: 'acme/web' } }, kind: 'application' })
    expect(made?.repositories[0].run).toBeUndefined()
    expect(made?.env).toEqual({ CYPRESS_BASE_URL: 'http://localhost:3000' })
    await waitFor(() => expect(view.getByRole('button', { name: 'Remover web' })).toBeTruthy())
    fireEvent.click(view.getByRole('button', { name: 'Remover web' }))
    expect(getState().applications?.length).toBe(2)
    fireEvent.click(await view.findByRole('button', { name: 'Remover' }))
    await waitFor(() => expect(getState().applications?.length).toBe(1))
  })

  test('não salva sem nome e mostra o erro', async () => {
    await started()
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    const name = (await view.findByLabelText('Nome')) as HTMLInputElement
    expect(name.value).toBe('Checkout')
    expect(view.queryByRole('dialog')).toBeNull()
    expect(view.queryAllByLabelText('Diretório local').length).toBe(0)
    expandRepositories(view)
    expect(view.getAllByLabelText('Diretório local').length).toBe(2)
    fireEvent.change(name, { target: { value: ' ' } })
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    expect((await view.findByRole('alert')).textContent).toContain('nome')
  })

  test('o dependabot não aparece: é sempre ignorado; e repositório sem comando não diz nada', async () => {
    await started()
    const view = listed()
    expect(view.queryByText(/dependabot/i)).toBeNull()
    expect(view.queryByText('Sem comandos')).toBeNull()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    expect(view.queryByText(/dependabot/i)).toBeNull()
  })
})

describe('conta e papel na nuvem', () => {
  const withCloud = (): Api => {
    const base = fresh()
    const deployment = { id: 'c-deployment', provider: 'deployment', label: 'Deployment', account: 'Example', capabilities: ['cloud'], status: 'ok' as const }
    return { ...base, connections: async () => {
      const found = await base.connections()
      return { ...found, connections: [...found.connections, deployment] }
    } }
  }

  test('sem conexão de nuvem o campo não aparece', async () => {
    await started()
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    expect(view.queryByTestId('binding-cloud')).toBeNull()
  })

  test('a aplicação escolhe a conta e o papel de cada ambiente', async () => {
    const base = withCloud()
    const asked: string[] = []
    const chosenFor: Record<string, unknown> = {}
    const spy = { ...base, call: ((connection, action, args) => {
      const given = args as { field?: string; chosen?: Record<string, string> }
      asked.push(`${connection} ${action} ${given.field ?? ''}`)
      if (given.field) chosenFor[given.field] = given.chosen
      return base.call(connection, action, args)
    }) as typeof base.call }
    await started(spy)
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    openSection(view, /^Nuvem/)
    const cloud = await view.findByTestId('binding-cloud')
    expect(within(cloud).getByText('Deployment')).toBeTruthy()
    fireEvent.click(within(cloud).getByRole('button', { name: 'Adicionar Ambiente' }))
    const pick = async (name: string, typed: string, option: string) => {
      fireEvent.keyDown(await within(cloud).findByRole('combobox', { name }), { key: 'Enter' })
      fireEvent.change(await view.findByRole('textbox', { name: `${name}…` }), { target: { value: typed } })
      fireEvent.keyDown(await view.findByRole('option', { name: option }), { key: 'Enter' })
    }
    await pick('Ambiente', 'prod', 'Produção')
    fireEvent.keyDown(view.getByRole('option', { name: 'Produção' }), { key: 'Escape' })
    expect(asked).toContain('c-deployment cloud.options environment')
    await pick('Alvo', 'prod', 'Production')
    expect(asked).toContain('c-deployment cloud.options account')
    await pick('Perfil', 'dep', 'Deployment')
    expect(chosenFor.role).toEqual({ account: 'production' })
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    await waitFor(() => expect(getState().applications?.[0]?.bindings?.cloud).toEqual({
      connection: 'c-deployment',
      value: '',
      profiles: [{ environment: { value: 'prod', label: 'Produção' }, account: { value: 'production', label: 'Production' }, role: { value: 'Deployment', label: 'Deployment' } }],
    }))
  })

  test('um cartão atende vários ambientes, e o único papel da conta já vem escolhido', async () => {
    await started(withCloud())
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    openSection(view, /^Nuvem/)
    const cloud = await view.findByTestId('binding-cloud')
    fireEvent.click(within(cloud).getByRole('button', { name: 'Adicionar Ambiente' }))
    fireEvent.keyDown(await within(cloud).findByRole('combobox', { name: 'Ambiente' }), { key: 'Enter' })
    fireEvent.keyDown(await view.findByRole('option', { name: 'Produção' }), { key: 'Enter' })
    fireEvent.keyDown(await view.findByRole('option', { name: 'Homologação externa' }), { key: 'Enter' })
    fireEvent.keyDown(view.getByRole('option', { name: 'Produção' }), { key: 'Escape' })
    await waitFor(() => expect(within(cloud).getByRole('combobox', { name: 'Ambiente' }).textContent).toContain('Homologação externa'))
    fireEvent.keyDown(await within(cloud).findByRole('combobox', { name: 'Alvo' }), { key: 'Enter' })
    fireEvent.keyDown(await view.findByRole('option', { name: 'Development' }), { key: 'Enter' })
    await waitFor(() => expect(within(cloud).getByRole('combobox', { name: 'Perfil' }).textContent).toContain('Developer'))
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    const dev = { account: { value: 'development', label: 'Development' }, role: { value: 'Developer', label: 'Developer' } }
    await waitFor(() => expect(getState().applications?.[0]?.bindings?.cloud?.profiles).toEqual([
      { ...dev, environment: { value: 'prod', label: 'Produção' } },
      { ...dev, environment: { value: 'hext', label: 'Homologação externa' } },
    ]))
  })

  test('conta única já vem escolhida e, sem papéis, o papel some e não é exigido', async () => {
    const base = withCloud()
    const single = { ...base, call: ((connection, action, args) => {
      const field = (args as { field?: string }).field
      if (field === 'account') return Promise.resolve([{ value: '999900001111', label: 'eu' }])
      if (field === 'role') return Promise.resolve([])
      return base.call(connection, action, args)
    }) as typeof base.call }
    await started(single)
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    openSection(view, /^Nuvem/)
    const cloud = await view.findByTestId('binding-cloud')
    fireEvent.click(within(cloud).getByRole('button', { name: 'Adicionar Ambiente' }))
    fireEvent.keyDown(await within(cloud).findByRole('combobox', { name: 'Ambiente' }), { key: 'Enter' })
    fireEvent.keyDown(await view.findByRole('option', { name: 'Produção' }), { key: 'Enter' })
    fireEvent.keyDown(view.getByRole('option', { name: 'Produção' }), { key: 'Escape' })
    await waitFor(() => expect(within(cloud).getByRole('combobox', { name: 'Alvo' }).textContent).toContain('eu'))
    await waitFor(() => expect(within(cloud).queryAllByRole('combobox', { name: 'Perfil' })).toHaveLength(0))
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    await waitFor(() => expect(getState().applications?.[0]?.bindings?.cloud?.profiles).toEqual([
      { account: { value: '999900001111', label: 'eu' }, environment: { value: 'prod', label: 'Produção' } },
    ]))
  })

  test('campo que o conector não declara dispensável continua exigido mesmo sem opções', async () => {
    const base = withCloud()
    let saved = 0
    const empty = { ...base, saveApplication: (draft: Parameters<typeof base.saveApplication>[0]) => ((saved += 1), base.saveApplication(draft)), call: ((connection, action, args) => ((args as { field?: string }).field === 'account' ? Promise.resolve([]) : base.call(connection, action, args))) as typeof base.call }
    await started(empty)
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    openSection(view, /^Nuvem/)
    const cloud = await view.findByTestId('binding-cloud')
    fireEvent.click(within(cloud).getByRole('button', { name: 'Adicionar Ambiente' }))
    fireEvent.keyDown(await within(cloud).findByRole('combobox', { name: 'Ambiente' }), { key: 'Enter' })
    fireEvent.keyDown(await view.findByRole('option', { name: 'Produção' }), { key: 'Enter' })
    fireEvent.keyDown(view.getByRole('option', { name: 'Produção' }), { key: 'Escape' })
    await waitFor(() => expect(within(cloud).getByRole('combobox', { name: 'Alvo' })).toBeTruthy())
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    expect((await view.findByRole('alert')).textContent).toContain('Alvo (Produção)')
    expect(saved).toBe(0)
  })

  test('a nuvem é opcional: ambiente adicionado e deixado vazio não impede salvar', async () => {
    const base = withCloud()
    let saved = 0
    await started({ ...base, saveApplication: (draft) => ((saved += 1), base.saveApplication(draft)) })
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    openSection(view, /^Nuvem/)
    const cloud = await view.findByTestId('binding-cloud')
    fireEvent.click(within(cloud).getByRole('button', { name: 'Adicionar Ambiente' }))
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    await waitFor(() => expect(saved).toBe(1))
    expect(view.queryByRole('alert')).toBeNull()
  })

  test('ambiente e conta listam ao abrir, sem digitar, e a falha do conector aparece', async () => {
    const base = withCloud()
    const failing = { ...base, call: ((connection, action, args) => ((args as { field?: string }).field === 'account' ? Promise.reject(new Error('A conexão expirou')) : base.call(connection, action, args))) as typeof base.call }
    await started(failing)
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    openSection(view, /^Nuvem/)
    const cloud = await view.findByTestId('binding-cloud')
    fireEvent.click(within(cloud).getByRole('button', { name: 'Adicionar Ambiente' }))
    fireEvent.keyDown(await within(cloud).findByRole('combobox', { name: 'Ambiente' }), { key: 'Enter' })
    expect(await view.findByRole('option', { name: 'Produção' })).toBeTruthy()
    fireEvent.keyDown(view.getByRole('option', { name: 'Produção' }), { key: 'Escape' })
    fireEvent.keyDown(await within(cloud).findByRole('combobox', { name: 'Alvo' }), { key: 'Enter' })
    expect(await view.findByText('A conexão expirou')).toBeTruthy()
  })

  test('a ligação com uma conexão que não existe mais usa a conexão atual', async () => {
    const base = withCloud()
    const asked: string[] = []
    const stale = { connection: 'c-antiga', value: '', profiles: [{ environment: { value: 'prod', label: 'Produção' } }] }
    const spy = {
      ...base,
      applications: async () => (await base.applications()).map((a, i) => (i === 0 ? { ...a, bindings: { ...a.bindings, cloud: stale } } : a)),
      call: ((connection, action, args) => (asked.push(connection), base.call(connection, action, args))) as typeof base.call,
    }
    await started(spy)
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    openSection(view, /^Nuvem/)
    const cloud = await view.findByTestId('binding-cloud')
    fireEvent.keyDown(await within(cloud).findByRole('combobox', { name: 'Alvo' }), { key: 'Enter' })
    expect(await view.findByRole('option', { name: 'Production' })).toBeTruthy()
    expect(asked).not.toContain('c-antiga')
  })
})

describe('edição no lugar', () => {
  const ASK = 'Descartar as alterações não salvas?'
  const cloudy = () => withConnections((found) => ({ ...found, connections: [...found.connections, { id: 'c-deployment', provider: 'deployment', label: 'Deployment', account: 'Example', capabilities: ['cloud'], status: 'ok' as const }] }))
  const nameOf = (view: ReturnType<typeof listed>) => (view.getByLabelText('Nome') as HTMLInputElement).value

  test('o link ?edit= reabre o editor sem diálogo, e fechar tira só esse parâmetro', async () => {
    await started()
    const id = getState().applications?.[0]?.id ?? ''
    const view = listed(`/settings/applications?group=code&edit=${id}`)
    await view.findByLabelText('Nome')
    expect(nameOf(view)).toBe('Checkout')
    expect(view.queryByRole('dialog')).toBeNull()
    expect(view.queryByTestId(`application-${id}`)).toBeNull()
    fireEvent.click(view.getByRole('button', { name: 'Cancelar' }))
    await waitFor(() => expect(view.getByTestId('where').textContent).toBe('?group=code'))
    expect(view.queryByLabelText('Nome')).toBeNull()
    expect(view.getByTestId(`application-${id}`)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Nova aplicação' }))
    await waitFor(() => expect(view.getByTestId('where').textContent).toBe('?group=code&edit=new'))
    expect(nameOf(view)).toBe('')
  })

  test('alterações não salvas pedem confirmação ao cancelar, no Esc e ao trocar de cartão', async () => {
    await started()
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    const leaving = () => {
      const event = new Event('beforeunload', { cancelable: true })
      window.dispatchEvent(event)
      return event.defaultPrevented
    }
    expect(view.queryByText('Alterações não salvas')).toBeNull()
    expect(leaving()).toBe(false)
    fireEvent.change(view.getByLabelText('Nome'), { target: { value: 'Loja' } })
    expect(view.getByText('Alterações não salvas')).toBeTruthy()
    expect(leaving()).toBe(true)
    fireEvent.click(view.getByRole('button', { name: 'Cancelar' }))
    expect(view.getByText(ASK)).toBeTruthy()
    fireEvent.click(view.getByRole('button', { name: 'Continuar editando' }))
    expect(view.queryByText(ASK)).toBeNull()
    expect(nameOf(view)).toBe('Loja')
    fireEvent.keyDown(view.getByLabelText('Nome'), { key: 'Escape' })
    expect(view.getByText(ASK)).toBeTruthy()
    fireEvent.keyDown(view.getByLabelText('Nome'), { key: 'Escape' })
    expect(view.queryByText(ASK)).toBeNull()
    fireEvent.click(view.getByRole('button', { name: 'Nova aplicação' }))
    expect(view.getByText(ASK)).toBeTruthy()
    expect(nameOf(view)).toBe('Loja')
    fireEvent.click(view.getByRole('button', { name: 'Descartar' }))
    await waitFor(() => expect(view.getByTestId('where').textContent).toBe('?edit=new'))
    expect(nameOf(view)).toBe('')
    expect(getState().applications?.[0]?.name).toBe('Checkout')
    expect(leaving()).toBe(false)
    fireEvent.click(view.getByRole('button', { name: 'Cancelar' }))
    await waitFor(() => expect(view.queryAllByLabelText('Nome')).toHaveLength(0))
    expect(view.queryByText(ASK)).toBeNull()
  })

  test('vínculo incompleto aparece junto do campo, reabre a seção e não salva', async () => {
    const base = cloudy()
    let saved = 0
    await started({ ...base, saveApplication: (draft) => ((saved += 1), base.saveApplication(draft)) })
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    openSection(view, /^Nuvem/)
    const cloud = await view.findByTestId('binding-cloud')
    fireEvent.click(within(cloud).getByRole('button', { name: 'Adicionar Ambiente' }))
    fireEvent.keyDown(await within(cloud).findByRole('combobox', { name: 'Ambiente' }), { key: 'Enter' })
    fireEvent.keyDown(await view.findByRole('option', { name: 'Produção' }), { key: 'Enter' })
    fireEvent.keyDown(view.getByRole('option', { name: 'Produção' }), { key: 'Escape' })
    await waitFor(() => expect(within(cloud).getByRole('combobox', { name: 'Ambiente' }).textContent).toContain('Produção'))
    fireEvent.click(view.getByRole('button', { name: /^Nuvem/ }))
    expect(view.getByRole('button', { name: /^Nuvem/ }).getAttribute('aria-expanded')).toBe('false')
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    expect(view.getByRole('button', { name: /^Nuvem/ }).getAttribute('aria-expanded')).toBe('true')
    const flagged = await view.findByTestId('binding-cloud')
    expect(flagged.getAttribute('data-invalid')).toBe('true')
    expect(within(flagged).getByTestId('binding-error').textContent).toContain('Alvo (Produção)')
    expect(view.getByRole('alert').textContent).toContain('Alvo (Produção)')
    expect(saved).toBe(0)
    expect(getState().applications?.[0]?.bindings?.cloud).toBeUndefined()
  })

  test('salvar é otimista: o cartão muda na hora e volta atrás, com aviso e o rascunho, se o servidor recusar', async () => {
    const base = fresh()
    let refuse: (reason: Error) => void = () => undefined
    await started({ ...base, saveApplication: () => new Promise<Application>((_, reject) => (refuse = reject)) })
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    fireEvent.change(await view.findByLabelText('Nome'), { target: { value: 'Loja' } })
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    await waitFor(() => expect(getState().applications?.[0]?.name).toBe('Loja'))
    expect(view.queryByLabelText('Nome')).toBeNull()
    expect(view.getByText('Salvando…')).toBeTruthy()
    expect(view.queryByRole('button', { name: 'Remover Loja' })).toBeNull()
    await act(async () => refuse(new Error('Servidor fora do ar')))
    await waitFor(() => expect(getState().applications?.[0]?.name).toBe('Checkout'))
    expect((await view.findByRole('alert')).textContent).toContain('Servidor fora do ar')
    await view.findByLabelText('Nome')
    expect(nameOf(view)).toBe('Loja')
    expect(view.getByText('Alterações não salvas')).toBeTruthy()
  })

  test('criar e remover também são otimistas e desfazem quando falham', async () => {
    const base = fresh()
    const failing: Api = { ...base, createApplication: (_draft: ApplicationDraft) => Promise.reject(new Error('Sem permissão')), deleteApplication: () => Promise.reject(new Error('Não deu para remover')) }
    await started(failing)
    const view = listed('/settings/applications?edit=new')
    fireEvent.change(await view.findByLabelText('Nome'), { target: { value: 'Nova' } })
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    expect((await view.findByRole('alert')).textContent).toContain('Sem permissão')
    expect(getState().applications?.map((a) => a.name)).toEqual(['Checkout'])
    await view.findByLabelText('Nome')
    expect(nameOf(view)).toBe('Nova')
    fireEvent.click(view.getByRole('button', { name: 'Remover Checkout' }))
    fireEvent.click(await view.findByRole('button', { name: 'Remover' }))
    expect(await view.findByText('Não deu para remover')).toBeTruthy()
    expect(getState().applications?.map((a) => a.name)).toEqual(['Checkout'])
  })

  test('os tipos de repositório são só os que o conteúdo declara; sem eles o campo some', async () => {
    await started(withConnections((found) => ({ ...found, repositoryKinds: [{ key: 'service', label: 'Serviço' }, { key: 'job', label: 'Rotina' }] })))
    const view = listed('/settings/applications?edit=new')
    const kind = await view.findByRole('combobox', { name: 'Tipo' })
    expect(kind.textContent).toContain('Serviço')
    fireEvent.keyDown(kind, { key: 'Enter' })
    expect(await view.findByRole('option', { name: /Rotina/ })).toBeTruthy()
    expect(view.queryByRole('option', { name: /Biblioteca/ })).toBeNull()
    cleanup()
    stop()
    await started(withConnections(({ repositoryKinds: _, ...found }) => found))
    const plain = listed('/settings/applications?edit=new')
    expect(await plain.findByLabelText('Nome')).toBeTruthy()
    expect(plain.queryByRole('combobox', { name: 'Tipo' })).toBeNull()
  })

  test('os vínculos se agrupam nas seções que o conector declara, na ordem pedida', async () => {
    const provider = { key: 'p', name: 'P', group: 'code', description: '', logo: '', signIn: 'token' as const, fields: [], multiple: true, bindings: [
      { capability: 'x', scope: 'application' as const, label: 'X', section: 'Entrega', order: 2 },
      { capability: 'y', scope: 'application' as const, label: 'Y', section: 'Entrega', order: 1 },
      { capability: 'z', scope: 'application' as const, label: 'Z' },
    ] }
    const connection = { id: 'c-p', provider: 'p', label: 'P', account: '', capabilities: ['x', 'y', 'z'], status: 'ok' as const }
    const groups = groupedBySection(fieldsOf([connection], [provider], 'application'))
    expect(groups.map((g) => [g.section, g.fields.map((f) => f.label)])).toEqual([[null, ['Z']], ['Entrega', ['Y', 'X']]])
    const placed: Record<string, { section: string; order: number }> = { jira: { section: 'Planejamento', order: 1 }, github: { section: 'Código', order: 1 }, veracode: { section: 'Qualidade', order: 2 }, sonar: { section: 'Qualidade', order: 1 } }
    await started(withConnections((found) => ({ ...found, providers: found.providers.map((p) => ({ ...p, bindings: p.bindings?.map(({ section: _, order: __, ...b }) => ({ ...b, ...(placed[p.key] ?? {}) })) })) })))
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    expect(within(view.getByTestId('section-general')).queryByRole('combobox', { name: 'Jira' })).toBeNull()
    expect(within(view.getByTestId('section-declared:Planejamento')).getByRole('combobox', { name: 'Jira' })).toBeTruthy()
    expandRepositories(view)
    const repository = view.getByTestId('repository-0')
    expect(within(repository).queryByTestId('repository-section-Código')).toBeNull()
    expect(within(repository).queryByRole('combobox', { name: 'GitHub' })).toBeNull()
    const quality = within(within(repository).getByTestId('repository-section-Qualidade')).getAllByRole('combobox')
    expect(quality.map((el) => el.getAttribute('aria-label'))).toEqual(['SonarQube', 'Veracode'])
  })

  test('as opções só são buscadas ao abrir o select, e reabrir usa o que já veio', async () => {
    const base = cloudy()
    const asked: string[] = []
    await started({ ...base, call: ((connection, action, args) => (asked.push(`${action} ${(args as { field?: string }).field ?? ''}`), base.call(connection, action, args))) as typeof base.call })
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    expandRepositories(view)
    openSection(view, /^Nuvem/)
    const cloud = await view.findByTestId('binding-cloud')
    fireEvent.click(within(cloud).getByRole('button', { name: 'Adicionar Ambiente' }))
    await within(cloud).findByRole('combobox', { name: 'Ambiente' })
    expect(asked.filter((a) => a.includes('.options'))).toEqual([])
    const open = async () => {
      fireEvent.keyDown(within(cloud).getByRole('combobox', { name: 'Ambiente' }), { key: 'Enter' })
      const option = await view.findByRole('option', { name: 'Produção' })
      fireEvent.keyDown(option, { key: 'Escape' })
      await waitFor(() => expect(view.queryAllByRole('option', { name: 'Produção' })).toHaveLength(0))
    }
    await open()
    await open()
    expect(asked.filter((a) => a === 'cloud.options environment').length).toBe(1)
  })

  test('sem aplicação há um único convite para criar a primeira', async () => {
    const base = fresh()
    await started({ ...base, applications: async () => [] })
    const view = listed()
    expect(view.getByText('Nenhuma aplicação ainda')).toBeTruthy()
    expect(view.getAllByRole('button', { name: 'Nova aplicação' }).length).toBe(1)
    fireEvent.click(view.getByRole('button', { name: 'Nova aplicação' }))
    await view.findByLabelText('Nome')
    expect(view.queryByText('Nenhuma aplicação ainda')).toBeNull()
  })

  test('enquanto as aplicações carregam aparecem cartões de espera', () => {
    const base = fresh()
    const waiting: Api = { ...base, applications: () => new Promise<Application[]>(() => undefined) }
    setApi(waiting)
    void boot(waiting)
    const view = listed()
    expect(view.getByRole('status', { name: 'Carregando aplicações' })).toBeTruthy()
  })

  test('os campos declarados são editáveis e o que não mudou segue intacto ao salvar', async () => {
    const base = fresh()
    const sent: ApplicationDraft[] = []
    await started({ ...base, saveApplication: (draft) => (sent.push(draft), base.saveApplication(draft)) })
    const view = listed()
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    expandRepositories(view)
    const first = within(view.getByTestId('repository-0'))
    const lines = (name: string) => within(first.getByRole('group', { name })).getAllByRole('textbox').map((box) => (box as HTMLInputElement).value)
    expect(lines('Rodar')).toEqual(['bun dev'])
    expect(lines('Verificação')).toEqual(['bun test', 'bun run lint'])
    expect(first.queryByRole('group', { name: /E2E/ })).toBeNull()
    const run = within(first.getByRole('group', { name: 'Rodar' }))
    fireEvent.change(run.getByLabelText('Rodar 1'), { target: { value: 'bun api' } })
    fireEvent.click(run.getByRole('button', { name: 'Adicionar' }))
    fireEvent.change(run.getByLabelText('Rodar 2'), { target: { value: 'bun web' } })
    fireEvent.keyDown(run.getByLabelText('Rodar 2'), { key: 'Enter' })
    await waitFor(() => expect(document.activeElement?.getAttribute('aria-label')).toBe('Rodar 3'))
    const verify = within(first.getByRole('group', { name: 'Verificação' }))
    fireEvent.paste(verify.getByLabelText('Verificação 2'), { clipboardData: { getData: () => 'make a\nmake b\n' } })
    expect(lines('Verificação')).toEqual(['bun test', 'bun run lint', 'make a', 'make b'])
    fireEvent.click(verify.getAllByRole('button', { name: 'Remover' })[1])
    expect(lines('Verificação')).toEqual(['bun test', 'make a', 'make b'])
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    await waitFor(() => expect(sent.length).toBe(1))
    expect(sent[0].repositories[0]).toMatchObject({ run: ['bun api', 'bun web'], verify: ['bun test', 'make a', 'make b'] })
  })

  test('descobrir preenche só o que está vazio, oferece as variáveis e não salva nada sozinho', async () => {
    const base = fresh()
    const [first] = await base.applications()
    const sent: ApplicationDraft[] = []
    const asked: string[] = []
    const repository = { id: 'r-x', directory: `${MOCK_HOME}/projetos/web`, kind: 'library', bindings: {}, verify: ['make check'] }
    await started({
      ...base,
      applications: async () => [{ ...first, env: { KEEP: '' }, repositories: [repository] }],
      discoverRepository: (directory) => (asked.push(directory), base.discoverRepository(directory)),
      saveApplication: (draft) => (sent.push(draft), base.saveApplication(draft)),
    })
    const view = listed()
    fireEvent.click(await view.findByRole('button', { name: 'Editar Checkout' }))
    await view.findByLabelText('Nome')
    expandRepositories(view)
    const card = within(view.getByTestId('repository-0'))
    fireEvent.click(card.getByRole('button', { name: 'Descobrir' }))
    await waitFor(() => expect((card.getByLabelText('Rodar 1') as HTMLInputElement).value).toBe('bun dev'))
    expect((card.getByLabelText('Verificação 1') as HTMLInputElement).value).toBe('make check')
    expect(asked).toEqual([`${MOCK_HOME}/projetos/web`])
    expect(sent).toEqual([])
    fireEvent.click(view.getByRole('button', { name: 'Salvar' }))
    await waitFor(() => expect(sent.length).toBe(1))
    expect(sent[0].repositories[0]).toMatchObject({ kind: 'application', run: ['bun dev'], verify: ['make check'] })
    expect(sent[0].env).toEqual({ KEEP: '' })
  })
})

describe('aplicações no composer', () => {
  test('adicionar aplicação leva para as configurações com a nova aplicação já aberta', async () => {
    await started(fresh())
    const Where = () => {
      const location = useLocation()
      return <output data-testid="where">{location.pathname + location.search}</output>
    }
    const view = render(<MemoryRouter><TooltipProvider><NewItem onStart={(draft) => api().createItem(draft).then(() => undefined)} /><Where /></TooltipProvider></MemoryRouter>)
    fireEvent.keyDown(await view.findByRole('button', { name: 'Adicionar' }), { key: 'Enter' })
    fireEvent.click(await view.findByRole('menuitem', { name: 'Selecionar aplicação' }))
    fireEvent.click(await within(await view.findByRole('dialog', { name: 'Aplicação' })).findByRole('button', { name: 'Adicionar aplicação' }))
    await waitFor(() => expect(view.getByTestId('where').textContent).toBe('/settings/applications?edit=new'))
    expect(view.queryByLabelText('Nome')).toBeNull()
  })

  test('sem aplicação escolhida a busca vai em todo o tracker; escolhida, o espaço dela filtra a busca e o item', async () => {
    const base = fresh()
    const created: NewItemInput[] = []
    const searched: unknown[] = []
    const spy = {
      ...base,
      createItem: (input: NewItemInput) => (created.push(input), base.createItem(input)),
      call: ((connection, action, args) => (action === 'pick' && searched.push(args), base.call(connection, action, args))) as typeof base.call,
    }
    await started(spy)
    await act(async () => {
      await base.createApplication({ name: 'Infra', bindings: { tracker: { connection: 'c-jira', value: 'OPS' } }, repositories: [{ id: '', directory: `${MOCK_HOME}/projetos/infra`, run: [], verify: [] }] })
      await boot(spy)
    })
    const view = render(<MemoryRouter><TooltipProvider><NewItem onStart={(draft) => api().createItem(draft).then(() => undefined)} /></TooltipProvider></MemoryRouter>)
    const openIssues = async () => {
      fireEvent.keyDown(await view.findByRole('button', { name: 'Adicionar' }), { key: 'Enter' })
      fireEvent.click(await view.findByRole('menuitem', { name: /Importar issue do/ }))
    }
    const openApplications = async (name: string) => {
      fireEvent.keyDown(await view.findByRole('button', { name: 'Adicionar' }), { key: 'Enter' })
      fireEvent.click(await view.findByRole('menuitem', { name }))
      return view.findByRole('dialog', { name: 'Aplicação' })
    }
    await view.findByRole('button', { name: 'Adicionar' })
    await openIssues()
    await view.findByRole('dialog', { name: /Importar issue do/ })
    await waitFor(() => expect(searched.length).toBeGreaterThan(0))
    expect(searched.every((args) => !(args as { bound?: string }).bound)).toBe(true)
    expect(view.queryByRole('button', { name: /^Aplicação: / })).toBeNull()
    expect(view.queryByRole('button', { name: /Projeto:/ })).toBeNull()
    fireEvent.keyDown(view.getByPlaceholderText(/Buscar issue do/), { key: 'Escape' })

    const list = await openApplications('Selecionar aplicação')
    expect(within(list).queryByRole('button', { name: /Todas/ })).toBeNull()
    expect(within(list).getByRole('button', { name: 'Adicionar aplicação' })).toBeTruthy()
    fireEvent.click(within(list).getByRole('button', { name: 'Infra' }))
    fireEvent.keyDown(await view.findByRole('button', { name: 'Adicionar' }), { key: 'Enter' })
    fireEvent.click(await view.findByRole('menuitem', { name: 'Selecionar aplicação' }))
    const again = await view.findByRole('dialog', { name: 'Aplicação' })
    expect(within(again).getByRole('button', { name: 'Infra' }).querySelector('svg:last-child')).toBeTruthy()
    fireEvent.keyDown(again, { key: 'Escape' })
    const infra = getState().applications?.find((a) => a.name === 'Infra')
    expect(localStorage.getItem('composer.application')).toBe(infra?.id ?? '')
    searched.length = 0
    await openIssues()
    await waitFor(() => expect(searched.length).toBeGreaterThan(0))
    expect(searched.every((args) => (args as { bound?: string }).bound === 'OPS')).toBe(true)
    fireEvent.click(view.getByRole('button', { name: 'Fechar' }))
    const box = view.getByLabelText('Mensagem')
    fireEvent.change(box, { target: { value: 'Subir a fila' } })
    fireEvent.keyDown(box, { key: 'Enter' })
    await waitFor(() => expect(created.length).toBe(1))
    expect(created[0].application).toBe(infra?.id ?? '')
    expect(Object.keys(created[0])).not.toContain('project')
  })
})

describe('lista de aplicações enxuta', () => {
  test('a lista mostra só o nome e o primeiro vínculo declarado; o resto fica na edição', async () => {
    await started()
    const view = listed()
    const row = await view.findByTestId('application-app-checkout')
    for (const shown of ['Checkout', 'checkout', 'acme/checkout', 'infra', 'acme/infra']) expect(within(row).getByText(shown)).toBeTruthy()
    expect(row.textContent).toContain('App')
    for (const gone of ['bun dev', 'bun test', 'terraform validate', 'npx cypress run', 'projetos/', 'acme_checkout', 'a1b2c3d4', '· APP']) expect(row.textContent).not.toContain(gone)
    fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
    const editor = await view.findByTestId('application-editor')
    const card = await within(editor).findByTestId('repository-0')
    expect(within(card).getByText('acme/checkout')).toBeTruthy()
    for (const gone of ['bun dev', 'npx cypress run', 'acme_checkout', 'a1b2c3d4']) expect(within(card).getAllByRole('button')[0].textContent).not.toContain(gone)
    for (const gone of ['bun dev', 'npx cypress run', 'projetos/']) expect(within(card).getAllByRole('button')[0].parentElement?.textContent).not.toContain(gone)
  })

  test('sem o vínculo que vem primeiro a linha não mostra outro no lugar', async () => {
    const base = fresh()
    const [first] = await base.applications()
    const only = first.repositories[0].bindings?.security ?? first.repositories[0].bindings?.quality
    if (!only) throw new Error('o mock perdeu o vínculo de exemplo')
    const repositories = [{ ...first.repositories[0], bindings: { security: only } }]
    await started({ ...base, applications: async () => [{ ...first, bindings: {}, repositories }] })
    const view = listed()
    const row = await view.findByTestId('application-app-checkout')
    expect(row.textContent).toBe('Checkoutcheckout')
  })

  test('o vínculo já salvo mostra o ícone do provedor sem precisar abrir o select', async () => {
    const base = fresh()
    const asked: string[] = []
    await started({ ...base, call: ((connection, action, args) => (asked.push(action), base.call(connection, action, args))) as Api['call'] })
    const view = listed()
    fireEvent.click(await view.findByRole('button', { name: 'Editar Checkout' }))
    const card = await view.findByTestId('repository-0')
    const toggle = within(card).getAllByRole('button')[0]
    if (toggle.getAttribute('aria-expanded') !== 'true') fireEvent.click(toggle)
    for (const name of ['SonarQube', 'Veracode']) {
      const select = await within(card).findByRole('combobox', { name })
      expect(select.querySelectorAll('svg, img').length).toBeGreaterThan(1)
    }
    expect(asked.filter((action) => action.endsWith('.options'))).toEqual([])
  })

  test('trocar a pasta leva o vínculo junto; pasta sem remoto deixa escolher o repositório', async () => {
    await started()
    const view = listed()
    fireEvent.click(await view.findByRole('button', { name: 'Editar Checkout' }))
    const card = await view.findByTestId('repository-0')
    expandRepositories(view)
    const go = async (name: string) => {
      fireEvent.click(within(card).getByRole('button', { name: 'Diretório local' }))
      const list = await view.findByRole('list', { name: 'Pastas' })
      await waitFor(() => expect(view.getByTestId('folder-path').textContent).toMatch(/projetos\/./))
      await within(list).findAllByText(/src/)
      fireEvent.click(view.getByRole('button', { name: 'Pasta de cima' }))
      fireEvent.click(await within(list).findByText(name))
      await waitFor(() => expect(view.getByTestId('folder-path').textContent).toContain(name))
      const choose = view.getByRole('button', { name: 'Escolher' }) as HTMLButtonElement
      await waitFor(() => expect(choose.disabled).toBe(false))
      fireEvent.click(choose)
    }
    await go('web')
    await waitFor(() => expect(within(card).getByRole('button', { name: 'Diretório local' }).textContent).toMatch(/^web.?acme\/web$/))
    await go('rascunhos')
    expect((await within(card).findByRole('combobox', { name: 'GitHub' })).textContent).not.toContain('acme/')
    expect(within(card).getByRole('button', { name: 'Diretório local' }).textContent).toBe('rascunhos')
  })

  test('no servidor compartilhado não aparece diretório; o nome vem do vínculo', async () => {
    await started()
    setMe({ mode: 'shared', user: { user: 'u', email: 'a@b.co', name: 'Ana' }, admin: true })
    try {
      const view = listed()
      const row = await view.findByTestId('application-app-checkout')
      expect(row.textContent).toContain('acme/checkout')
      fireEvent.click(view.getByRole('button', { name: 'Editar Checkout' }))
      const card = await view.findByTestId('repository-0')
      const toggle = within(card).getAllByRole('button')[0]
      if (toggle.getAttribute('aria-expanded') !== 'true') fireEvent.click(toggle)
      expect(view.queryByRole('button', { name: 'Diretório local' })).toBeNull()
      expect((await view.findByTestId('application-editor')).textContent).not.toContain('projetos/')
      expect(within(card).queryByRole('combobox', { name: 'GitHub' })).toBeNull()
      const repository = within(card).getByRole('combobox', { name: 'Repositório' })
      expect(repository.textContent).toContain('acme/checkout')
      fireEvent.keyDown(repository, { key: 'Enter' })
      fireEvent.click(await view.findByRole('option', { name: /acme\/web/ }))
      await waitFor(() => expect(within(card).getAllByRole('button')[0].textContent).toContain('acme/web'))
    } finally {
      setMe(null)
    }
  })

  test('no servidor compartilhado adicionar abre a lista de repositórios e nunca as pastas do servidor', async () => {
    const base = fresh()
    const sent: ApplicationDraft[] = []
    const opened: (string | null)[] = []
    await started({ ...base, dirs: (path) => (opened.push(path), base.dirs(path)), saveApplication: (draft) => (sent.push(draft), base.saveApplication(draft)) })
    setMe({ mode: 'shared', user: { user: 'u', email: 'a@b.co', name: 'Ana' }, admin: true })
    try {
      const view = listed()
      fireEvent.click(await view.findByRole('button', { name: 'Editar Checkout' }))
      await view.findByLabelText('Nome')
      fireEvent.click(view.getByRole('button', { name: 'Adicionar aplicação' }))
      const list = await view.findByRole('list', { name: 'Repositório' })
      await within(list).findByRole('button', { name: /acme\/web/ })
      expect(within(list).queryByRole('button', { name: /acme\/checkout/ })).toBeNull()
      fireEvent.click(within(list).getByRole('button', { name: /acme\/web/ }))
      const added = await view.findByTestId('repository-2')
      expect(added.textContent).toContain('acme/web')
      expect(view.queryByRole('list', { name: 'Pastas' })).toBeNull()
      expect(opened).toEqual([])
    } finally {
      setMe(null)
    }
  })
})

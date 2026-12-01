import { setClock } from '../clock'
import { currentLanguage } from '@/i18n'
import { ApiError } from '../http'
import type { Api, Application, BindingOption, Branding, CallArgs, CallResult, Connection, Connections, HumanInput, Item, LiveEvent, Models, NewItem, OnboardingState, SessionEvent, SignInPoll, SignInStart } from '../contract'
import { trackerProjects } from './calls'
import { initialDirectory } from './directory'
import { ownGroups } from './groups'
import { CODE_REPOS, checkedApplication, discoveredRepository, fieldOptions, initialApplications, listDirs, workflowsOf } from './applications'
import { initialConnections, MCP_TOOLS, MODELS, providers as allProviders, repositoryFields, repositoryKinds, usageFixture, usageLimitsFixture } from './fixtures'
import { mockLibrary, stepsOf } from './library'
import { pickRows } from './picks'
import { mockEvents } from './events'
import { say } from './say'
import { mockSettings } from './settings'
import { mockUsage } from './usage'
import { mockScreen } from './screens'
import { itemOfSession, sessionById } from './sessions'
import {
  approveDeploy, approvePlan, archiveItem, cancelItem, chat, connect, createItem, disconnect, isStepId, mergePr, onChange, rejectDeploy, rerunFrom, reset, resolvePause, revisePlan, store, submitReview, tick,
  type Note, type SimItem, triageFindings } from './sim'
import type { Triage } from './security'
import { TalkWorld } from './talk/world'
import { mockUiModules } from './uiModules'
import { ASIDE_WORKFLOW, EPOCH, TICK_MS, groupingFor, originOf, ownedElsewhere, stepView, toItem } from './view'

export interface MockOptions {
  tickMs?: number
  delayMs?: number
}

function wireConnections(): Connections {
  const providers = allProviders().filter((p) => !p.hidden).map(({ capabilities, accounts: _a, choose: _h, paste: _p, hidden: _x, ...p }) => ({ ...p, ai: capabilities.includes('ai') }))
  return { providers, connections: store.connections.map(({ way: _w, ...c }) => ({ ...c, status: c.status ?? 'ok' })), repositoryKinds: repositoryKinds(), repositoryFields: repositoryFields() }
}

export function wireModels(): Models {
  const connected = new Set(store.connections.filter((c) => c.status !== 'blocked').map((c) => c.provider))
  const served = MODELS.filter((m) => connected.has(m.provider))
  if (!served.length) return { models: [], default: null }
  return { models: served, default: served[0]?.id ?? null }
}

interface Flow { provider: string; polls: number; chosen: string | null; started: number; fields: Record<string, string>; connection?: string; pasted?: boolean }

function mcpServer(fields: Record<string, string>) {
  const url = (fields.url ?? '').trim()
  if (!url) throw new Error(say('mcpUrlRequired'))
  const local = /^http:\/\/(localhost|127\.0\.0\.1)(:|\/|$)/.test(url)
  if (!local && !url.startsWith('https://')) throw new Error(say('httpsOnly'))
  return { open: local, host: url.replace(/^\w+:\/\//, '').split(/[/:?#]/)[0] ?? url }
}

const SCANNED: BindingOption[] = [
  { value: 'a1b2c3d4-0000-4000-8000-000000000001', label: 'Checkout' },
  { value: 'a1b2c3d4-0000-4000-8000-000000000002', label: 'Infra' },
]

const CHANGE_OPTIONS: Record<string, string[]> = {
  company: ['ACME', 'ACME Pagamentos'],
  requester_group: ['Squad Checkout', 'Squad Pix'],
  environment: ['HST', 'PRD'],
  template: ['Deploy HST', 'Deploy PRD', 'Emergencial'],
  classification: ['Normal', 'Padrão', 'Emergencial'],
  owner: ['Produção N1', 'DBA N1', 'MIDDLE N1', 'Time de infra'],
}

const ENVIRONMENTS: BindingOption[] = [
  { value: 'develop', label: 'Develop' },
  { value: 'hint', label: 'Homologação interna' },
  { value: 'hext', label: 'Homologação externa' },
  { value: 'prod', label: 'Produção' },
]

function optionsOf(capability: string, query: string, field = '', chosen: Record<string, string> = {}): BindingOption[] {
  const wanted = query.toLowerCase()
  const found = (() => {
    if (capability === 'changes') return (CHANGE_OPTIONS[field] ?? []).map((value) => ({ value, label: value }))
    if (capability === 'code') return CODE_REPOS.map((r) => ({ value: r.ref, label: r.ref }))
    if (field === 'environment') return ENVIRONMENTS
    if (field) return fieldOptions(field, chosen) ?? []
    if (capability === 'security') return SCANNED
    if (capability === 'quality') return [{ value: 'acme_checkout', label: 'Checkout' }, { value: 'acme_infra', label: 'Infra' }]
    return trackerProjects('').map((p) => ({ value: p.key, label: p.name || p.key }))
  })()
  return found.filter((o) => o.label.toLowerCase().includes(wanted) || o.value.toLowerCase().includes(wanted))
}

let retire: (() => void) | null = null

export function mockApi(options: MockOptions = {}): Api {
  const tickMs = options.tickMs ?? 700
  const delay = options.delayMs ?? 250
  reset(initialConnections())
  let lastTick = Date.now()
  setClock(() => EPOCH + store.clock * TICK_MS + (tickMs > 0 ? Math.min(TICK_MS, ((Date.now() - lastTick) / tickMs) * TICK_MS) : 0))
  let branding: Branding = { name: 'Entregas', logo: '/api/branding/logo', favicon: '/api/branding/favicon', editor: 'Editor', theme: 'system', language: currentLanguage(), output_style: null, output_styles: [{ key: 'concise', name: say('styleConcise'), description: say('shortReplies') }] }
  const directory = initialDirectory()
  let applications: Application[] = initialApplications()
  const revised = ({ revision: _, ...application }: Application): Application => ({ ...application, revision: JSON.stringify(application) })
  const ownOf = (id?: string | null) => workflowsOf(applications.find((x) => x.id === id))
  let onboarding: OnboardingState = { skipped: false }
  const flows = new Map<string, Flow>()
  const library = mockLibrary()
  const listeners = new Set<(e: LiveEvent) => void>()
  const itemSigs = new Map<string, { sig: string; updatedAt: string }>()
  const sessionSigs = new Map<string, Map<string, string>>()
  const sessionStatus = new Map<string, string>()
  let timer: ReturnType<typeof setInterval> | null = null
  let version = 0

  const wait = <T>(value: () => T, ms = delay) => new Promise<T>((resolve, reject) => setTimeout(() => {
    try {
      resolve(value())
    } catch (e) {
      reject(e)
    }
  }, delay === 0 ? 0 : ms))

  const item = (it: SimItem): Item => {
    const base = toItem(it, ownOf(it.application?.id))
    const sig = JSON.stringify(base)
    const known = itemSigs.get(base.id)
    if (known?.sig === sig) return { ...base, updatedAt: known.updatedAt }
    version = (version + 1) % 60_000
    const updatedAt = new Date(EPOCH + store.clock * TICK_MS + version).toISOString()
    itemSigs.set(base.id, { sig, updatedAt })
    return { ...base, updatedAt }
  }

  const publish = (e: LiveEvent) => listeners.forEach((l) => l(e))

  const broadcast = () => {
    const seen = new Set<string>()
    for (const it of store.items) {
      const id = String(it.id)
      seen.add(id)
      const before = itemSigs.get(id)?.updatedAt
      const next = item(it)
      if (next.updatedAt !== before) publish({ type: 'item', item: next })
    }
    for (const id of [...itemSigs.keys()]) {
      if (!seen.has(id)) {
        itemSigs.delete(id)
        publish({ type: 'item.removed', id })
      }
    }
    for (const [id, known] of sessionSigs) {
      const s = sessionById(id)
      if (!s) continue
      s.events.forEach((e: SessionEvent) => {
        const sig = JSON.stringify(e)
        if (known.get(e.id) !== sig) {
          known.set(e.id, sig)
          publish({ type: 'session', session: id, event: e })
        }
      })
      if (sessionStatus.get(id) !== s.status) {
        sessionStatus.set(id, s.status)
        publish({ type: 'session.status', session: id, status: s.status })
        publish({ type: 'session.screens', session: id, screens: s.screens ?? [] })
      }
    }
  }

  retire?.()
  const detach = onChange(broadcast)
  retire = () => {
    detach()
    if (timer) clearInterval(timer)
    timer = null
  }

  const start = () => {
    if (timer || tickMs <= 0) return
    timer = setInterval(() => {
      lastTick = Date.now()
      tick()
    }, tickMs)
  }

  const findItem = (id: string) => {
    const it = store.items.find((x) => String(x.id) === id)
    if (!it) throw new Error(say('itemNotFound', { id }))
    return it
  }

  const call = <A extends string>(_connection: string, action: A, args: CallArgs<A>): Promise<CallResult<A>> =>
    wait(() => {
      const a = args as Record<string, string>
      if (action.endsWith('.options')) return optionsOf(action.slice(0, -'.options'.length), a.query ?? '', a.field ?? '', (args as { chosen?: Record<string, string> }).chosen ?? {}) as never
      if (action === 'code.repos') return CODE_REPOS.filter((r) => r.ref.includes((a.query ?? '').toLowerCase())) as never
      if (action === 'pick') return pickRows(a.pick, a.query ?? '', a.bound ?? '') as never
      if (action === 'mcp.tools') return MCP_TOOLS as never
      throw new Error(say('unknownAction', { action }))
    }, 120)

  const startSignIn = (provider: string, fields: Record<string, string>, method?: string, connection?: string): Promise<SignInStart> =>
    wait(() => {
      const p = allProviders().find((x) => x.key === provider)
      if (!p) throw new Error(say('unknownProvider', { provider }))
      const server = provider === 'mcp' ? mcpServer(fields) : null
      const flow = `f-${provider}-${Date.now()}`
      flows.set(flow, { provider, polls: 0, chosen: null, started: Date.now(), fields, connection })
      const pasted = method !== undefined && (p.alternatives?.find((a) => a.key === method)?.signIn ?? p.signIn) === 'token'
      if (method === 'api_token' || method === 'access_keys' || pasted || server?.open) {
        flows.set(flow, { provider, polls: 0, chosen: null, started: Date.now(), fields, connection, pasted: true })
        return { flow, kind: 'token' }
      }
      if (p.signIn === 'device' || p.signIn === 'sso' || method === 'sso') {
        const url = 'https://devices.example/activate'
        const code = 'ABCD-EFGH'
        return { flow, kind: 'device', url, code, expiresIn: 900, interval: 1 }
      }
      return { flow, kind: 'redirect', url: `https://${provider}.example/oauth/authorize`, paste: !!p.paste }
    }, 500)

  const finish = (f: Flow, choice: string | null): Connection => {
    const p = allProviders().find((x) => x.key === f.provider)
    const option = p?.choose?.options.find((o) => o.id === choice)
    const n = store.connections.filter((c) => c.provider === f.provider).length
    const named = f.fields.label?.trim() || (f.provider === 'mcp' ? mcpServer(f.fields).host : '')
    const label = option?.label ?? (named || p?.name || f.provider)
    const held = p?.custom ? store.connections.find((c) => c.provider === f.provider && (f.connection ? c.id === f.connection : c.label === label)) : undefined
    const entered = p?.custom ? { fields: Object.fromEntries(p.fields.filter((field) => !field.secret).map((field) => [field.name, f.fields[field.name] || (field.name === 'label' ? label : '')])) } : {}
    const c = { id: held?.id ?? `c-${f.provider}${n ? `-${n + 1}` : ''}`, provider: f.provider, label, account: option ? `${option.label} · ${option.detail}` : named || (p?.accounts[0] ?? ''), capabilities: p?.capabilities ?? [], ...entered, ...(f.pasted && p?.capabilities.includes('ai') ? { way: 'api' as const } : {}) }
    connect(c)
    publish({ type: 'connections' })
    const { way: _w, ...shown } = c
    return { ...shown, status: 'ok' }
  }

  const failing = () => {
    try {
      return globalThis.localStorage?.getItem('mock:signIn') === 'failed'
    } catch {
      return false
    }
  }

  const pollSignIn = (req: { flow: string; code?: string; choice?: string }): Promise<SignInPoll> =>
    wait(() => {
      const f = flows.get(req.flow)
      if (!f) return { state: 'failed', message: say('signInExpired') }
      const p = allProviders().find((x) => x.key === f.provider)
      f.polls++
      const ready = req.code !== undefined || f.polls >= 3
      if (!ready && req.choice === undefined) return { state: 'pending' }
      if (failing()) {
        flows.delete(req.flow)
        return { state: 'failed', message: say('signInRefused', { name: p?.name ?? f.provider }) }
      }
      if (p?.choose && req.choice === undefined) return { state: 'choose', title: p.choose.title, choices: p.choose.options }
      flows.delete(req.flow)
      return { state: 'done', connection: finish(f, req.choice ?? null) }
    }, 400)

  const REVIEWED: Record<string, 'comment' | 'approve' | 'changes'> = { approve: 'approve', request_changes: 'changes', comment: 'comment' }
  const input = (itemId: string, step: string, payload: HumanInput) =>
    wait(() => {
      const it = findItem(itemId)
      if (payload.asked && isStepId(step) && stepView(it, step, null).asked !== payload.asked) throw new ApiError(409, 'late', say('answeredLate'))
      const p = (payload.payload ?? {}) as { body?: string; lines?: { path: string; line: number; body: string }[]; method?: string }
      const verdict = REVIEWED[payload.action]
      const notes: Note[] = (p.lines ?? []).map((l) => ({ file: l.path, line: l.line, body: l.body }))
      if (verdict) submitReview(it.id, verdict, p.body ?? '', notes)
      else if (payload.action === 'merge') mergePr(it.id)
      else if (payload.action === 'deploy.approve') approveDeploy(it.id)
      else if (payload.action === 'deploy.reject') rejectDeploy(it.id)
      else if (payload.action === 'findings.triage') triageFindings(it.id, (payload.payload as { decisions: Triage }).decisions)
      else throw new Error(say('noActionAtStep', { action: payload.action, step }))
    })

  const makeItem = (input: NewItem): Item => {
    const ofGroup = applications.filter((x) => input.inGroup && x.inGroup === input.inGroup)
    const app = applications.find((x) => x.id === input.application) ?? (ofGroup.length === 1 ? ofGroup[0] : undefined)
    if (input.application && !app) throw new Error(say('appGone'))
    if (ownedElsewhere(input.workflow, ownOf(input.application))) throw new Error(say('noSuchWorkflow', { workflow: input.workflow ?? '' }))
    const space = app?.bindings?.tracker?.value ?? null
    const issueKey = input.sources?.find((s) => s.kind === 'issue')?.subject ?? null
    const pull = input.sources?.find((s) => s.kind === 'pull_request')
    const text = input.text || (pull && !issueKey ? `${say('stepProposal')} ${pull.subject}` : '')
    const made = createItem(text, issueKey, input.model, space, input.workflow)
    made.origin = originOf(input, app)
    if (app) made.application = { id: app.id, name: app.name }
    return item(made)
  }

  const talk = new TalkWorld({ pace: delay === 0 ? 0 : 900, items: () => store.items.map(item), create: makeItem, archive: (id, archived) => archiveItem(findItem(id).id, archived), publish, wait })

  return {
    ...talk.api(),
    ...mockSettings(wait, () => applications, directory),
    items: () => wait(() => {
      start()
      return store.items.map(item)
    }),
    createItem: (input) => wait(() => makeItem(input), 600),
    rerun: (id, step) => wait(() => {
      const it = findItem(id)
      const target = step && isStepId(step) ? step : 'develop'
      rerunFrom(it.id, target)
    }),
    kill: (id) => wait(() => cancelItem(findItem(id).id)),
    cancel: (id) => wait(() => cancelItem(findItem(id).id)),
    baseBranches: () => wait(() => ({ branches: ['main', 'release'], default: 'main' })),
    chooseBase: (id) => wait(() => rerunFrom(findItem(id).id, 'develop')),
    archive: (id) => wait(() => archiveItem(findItem(id).id, true)),
    unarchive: (id) => wait(() => archiveItem(findItem(id).id, false)),
    step: (id, step, attempt) => wait(() => {
      if (!isStepId(step)) throw new Error(say('stepMissing', { step }))
      return stepView(findItem(id), step, attempt)
    }, 80),
    input,
    itemUsage: (id) => wait(() => mockUsage(findItem(id)), 120),
    groupingWorkflow: (application) => wait(() => groupingFor(ownOf(application))),
    uiModules: () => wait(() => mockUiModules()),
    call,
    session: (id) => wait(() => {
      const s = sessionById(id)
      if (!s) throw new Error(say('sessionNotFound', { id }))
      sessionSigs.set(id, new Map(s.events.map((e) => [e.id, JSON.stringify(e)])))
      sessionStatus.set(id, s.status)
      return s
    }, 80),
    send: (id, message) => wait(() => {
      const found = itemOfSession(id)
      if (found) chat(found.it.id, found.kind, message.text)
    }, 80),
    side: (id, question) => wait(() => {
      const found = itemOfSession(id)
      if (!found) throw new Error(say('sessionNotFound', { id }))
      if (!question.text.trim()) throw new Error(say('writeQuestion'))
      return { answer: say('sideAnswer', { key: found.it.key, question: question.text.trim() }) }
    }, 600),
    btw: (question) => wait(() => {
      if (!question.text.trim()) throw new Error(say('writeQuestion'))
      if (!question.application) throw new Error(say('chooseApp'))
      return item(createItem(question.text.trim(), null, question.model ?? 'auto', null, ASIDE_WORKFLOW))
    }, 200),
    respond: (id, event, response) => wait(() => {
      const found = itemOfSession(id)
      if (!found) throw new Error(say('sessionNotFound', { id }))
      if (response.kind === 'plan') {
        if (response.decision === 'approve') approvePlan(found.it.id)
        else revisePlan(found.it.id, response.feedback ?? '')
      } else if (response.kind === 'ask') resolvePause(found.it.id, response.answers, null)
      else resolvePause(found.it.id, null, response.decision)
      return event
    }, 120).then(() => undefined),
    stop: () => wait(() => undefined),
    stopJob: () => wait(() => undefined),
    openFile: () => wait(() => undefined),
    openFolders: () => wait(() => undefined),
    connections: () => wait(wireConnections),
    startSignIn: (provider, fields, method, connection) => startSignIn(provider, fields, method, connection),
    pollSignIn,
    disconnect: (id) => wait(() => {
      disconnect(id)
      publish({ type: 'connections' })
    }),
    models: () => wait(wireModels),
    usage: (days) => wait(() => usageFixture(days, new Date())),
    usageLimits: () => wait(() => usageLimitsFixture(Date.now()), delay * 4),
    branding: () => wait(() => branding),
    saveBranding: (patch) => wait(() => {
      branding = { ...branding, ...patch }
      publish({ type: 'branding', branding })
      return branding
    }),
    onboarding: () => wait(() => onboarding),
    saveOnboarding: (state) => wait(() => (onboarding = { skipped: state.skipped })),
    ownGroups: () => wait(() => ownGroups(directory)),
    applications: () => wait(() => applications.map(revised)),
    createApplication: (draft) => wait(() => {
      const made: Application = { ...checkedApplication(draft, `app-${Date.now()}-${applications.length}`), inGroup: draft.owner ?? 'local' }
      applications = [...applications, made]
      return revised(made)
    }),
    saveApplication: (application) => wait(() => {
      const kept = applications.find((x) => x.id === application.id)
      if (!kept) throw new Error(say('noSuchApp'))
      if (application.revision !== undefined && application.revision !== revised(kept).revision) throw new ApiError(409, 'overtaken', say('overtaken'))
      const saved: Application = { ...checkedApplication(application, application.id), inGroup: application.owner ?? kept.inGroup }
      applications = applications.map((x) => (x.id === saved.id ? saved : x))
      return revised(saved)
    }),
    deleteApplication: (id) => wait(() => {
      applications = applications.filter((x) => x.id !== id)
    }),
    dirs: (path) => wait(() => listDirs(path), 60),
    discoverRepository: (directory) => wait(() => discoveredRepository(directory), 900),
    library: () => wait(() => library.list()),
    libraryItem: (path) => wait(() => library.shown(path)),
    saveLibraryItem: (path, change, revision) => wait(() => library.save(path, change, revision)),
    createLibraryItem: (section, name) => wait(() => library.create(section, name)),
    restoreLibraryItem: (path, revision) => wait(() => library.restore(path, revision)),
    createLibraryFile: (item, name) => wait(() => library.createFile(item, name)),
    outlineLibrary: (_path, source) => wait(() => ({ steps: stepsOf(source), triggers: library.triggers(source) }), 30),
    events: () => wait(() => mockEvents(), 40),
    libraryTools: () => wait(() => library.tools(), 60),
    libraryHints: (path, source) => wait(() => library.hints(path, source), 30),
    actLibrary: (path, action, revision) => wait(() => library.act(path, action, revision)),
    assistLibrary: async (path, draft, messages, ask) => {
      const answer = await wait(() => library.assist(path, draft, messages, ask), delay * 2)
      const words = answer.reply.split(' ')
      for (let at = 1; at <= words.length && delay > 0; at += 1) {
        await wait(() => null, delay / 6)
        ask?.onReply?.(words.slice(0, at).join(' '))
      }
      return answer
    },
    upload: (file) => wait(() => ({ id: `a-${Date.now()}`, name: file.name, size: file.size })),
    watchScreen: (_session, _screen, onEvent) => mockScreen(onEvent, tickMs),
    focusScreen: () => wait(() => undefined),
    live: (onEvent, onState) => {
      listeners.add(onEvent)
      setTimeout(() => onState(true), 0)
      return () => {
        listeners.delete(onEvent)
      }
    },
  }
}

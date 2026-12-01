import { BOARD_GROUPS, STEP_STATES, type Application, type BindingChoice, type Block, type BlockType, type Item, type LiveEvent, type LiveScreen, type ScreenEvent, type McpTool, type Session, type SessionEvent, type StepView } from './contract'

type Shape = Record<string, unknown>

const obj = (v: unknown): v is Shape => typeof v === 'object' && v !== null && !Array.isArray(v)
const str = (v: unknown): v is string => typeof v === 'string'
const num = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v)
const bool = (v: unknown): v is boolean => typeof v === 'boolean'
const strOrNull = (v: unknown) => v === null || str(v)
const arr = <T>(v: unknown, each: (x: unknown) => x is T): v is T[] => Array.isArray(v) && v.every(each)

export function isItem(v: unknown): v is Item {
  if (!obj(v)) return false
  return (
    str(v.id) &&
    str(v.title) &&
    str(v.workflow) &&
    BOARD_GROUPS.includes(v.group as Item['group']) &&
    strOrNull(v.status) &&
    strOrNull(v.current) &&
    bool(v.live) &&
    str(v.createdAt) &&
    str(v.updatedAt) &&
    strOrNull(v.doneAt) &&
    strOrNull(v.archivedAt) &&
    (v.origin === null || (isRef(v.origin) && str((v.origin as Shape).kind))) &&
    (v.output === null || (isRef(v.output) && bool((v.output as Shape).done))) &&
    (v.impediment === null || (obj(v.impediment) && str(v.impediment.reason))) &&
    (v.attention === null || obj(v.attention)) &&
    strOrNull(v.recap) &&
    (v.activity === null || (obj(v.activity) && str(v.activity.text) && str(v.activity.since))) &&
    arr(v.references, isReference) &&
    arr(v.sources, isSource) &&
    arr(v.git, isGit) &&
    arr(v.steps, isItemStep)
  )
}

function isSource(v: unknown): v is Item['sources'][number] {
  return obj(v) && str(v.kind) && str(v.key) && strOrNull(v.connection) && strOrNull(v.repository) && strOrNull(v.provider) && strOrNull(v.name) && strOrNull(v.logo) && strOrNull(v.url)
}

function isReference(v: unknown): v is Item['references'][number] {
  return obj(v) && str(v.kind) && str(v.key) && strOrNull(v.connection) && strOrNull(v.provider) && strOrNull(v.url) && strOrNull(v.state) && bool(v.done)
}

function isGit(v: unknown): v is Item['git'][number] {
  return obj(v) && str(v.repository) && str(v.name) && strOrNull(v.base) && strOrNull(v.head)
}

function isRef(v: unknown): boolean {
  return obj(v) && str(v.connection) && str(v.provider) && str(v.name) && str(v.logo) && str(v.key) && strOrNull(v.url)
}

function isItemStep(v: unknown): v is Item['steps'][number] {
  return obj(v) && str(v.id) && str(v.label) && str(v.icon) && STEP_STATES.includes(v.state as Item['steps'][number]['state']) && num(v.attempts) && num(v.seconds)
}

function isCall(v: unknown): v is Shape {
  return obj(v) && str(v.id) && str(v.title) && str(v.tag) && (v.state === 'running' || v.state === 'ok' || v.state === 'error') && num(v.durationMs)
}

const blockChecks: Record<BlockType, (b: Shape) => boolean> = {
  chat: (b) => str(b.session) && bool(b.composer),
  markdown: (b) => str(b.text),
  logs: (b) => Array.isArray(b.commands),
  calls: (b) => arr(b.calls, isCall),
  form: (b) => Array.isArray(b.fields) && obj(b.submit) && str(b.submit.action),
  actions: (b) => arr(b.buttons, (x): x is Shape => obj(x) && str(x.action) && str(x.label)),
}

export function isBlock(v: unknown): v is Block {
  if (!obj(v) || !str(v.type)) return false
  const check = (blockChecks as Partial<Record<string, (b: Shape) => boolean>>)[v.type]
  return check ? check(v) : true
}

export function isStepView(v: unknown): v is StepView {
  return obj(v) && str(v.item) && str(v.step) && num(v.attempt) && Array.isArray(v.attempts) && arr(v.blocks, isBlock)
}

const eventTypes: SessionEvent['type'][] = ['user', 'thinking', 'tools', 'assistant', 'status', 'ask', 'permission', 'plan']

export function isSessionEvent(v: unknown): v is SessionEvent {
  return obj(v) && str(v.id) && str(v.at) && eventTypes.includes(v.type as SessionEvent['type'])
}

export function isSession(v: unknown): v is Session {
  return obj(v) && str(v.id) && str(v.title) && str(v.status) && str(v.mode) && str(v.model) && Array.isArray(v.agents) && arr(v.events, isSessionEvent) && strOrNull(v.suggestion)
}

function isConversation(v: unknown): boolean {
  return obj(v) && str(v.id) && str(v.title) && Array.isArray(v.members) && Array.isArray(v.items) && (v.session === null || str(v.session)) && str(v.updatedAt)
}

function isTalkMessage(v: unknown): boolean {
  return obj(v) && str(v.id) && str(v.conversation) && str(v.author) && Array.isArray(v.blocks)
}

const isLiveScreen = (v: unknown): v is LiveScreen => obj(v) && str(v.id) && str(v.kind)

const isFrame = (v: unknown) => obj(v) && str(v.data) && /^[A-Za-z0-9+/=]*$/.test(v.data) && str(v.mime) && /^image\/[a-z+]+$/.test(v.mime) && num(v.width) && num(v.height)

const isPointer = (v: unknown) => obj(v) && num(v.x) && num(v.y) && num(v.count)

export function isScreenEvent(v: unknown): v is ScreenEvent {
  return obj(v) && (v.frame === undefined || isFrame(v.frame)) && (v.title === undefined || str(v.title)) && (v.place === undefined || str(v.place)) && (v.pointer === undefined || v.pointer === null || isPointer(v.pointer)) && (v.ended === undefined || bool(v.ended))
}

export function isLiveEvent(v: unknown): v is LiveEvent {
  if (!obj(v) || !str(v.type)) return false
  switch (v.type) {
    case 'item':
      return isItem(v.item)
    case 'item.removed':
      return str(v.id)
    case 'session':
      return str(v.session) && isSessionEvent(v.event)
    case 'session.event.removed':
      return str(v.session) && str(v.id)
    case 'session.status':
      return str(v.session) && str(v.status)
    case 'session.suggestion':
      return str(v.session) && (v.suggestion === null || str(v.suggestion))
    case 'session.work':
      return str(v.session) && obj(v.work) && Array.isArray(v.work.background) && Array.isArray(v.work.tasks)
    case 'session.screens':
      return str(v.session) && arr(v.screens, isLiveScreen)
    case 'branding':
      return obj(v.branding) && str(v.branding.name) && (v.branding.language === undefined || ['en', 'es', 'pt-BR'].includes(String(v.branding.language)))
    case 'conversation':
      return isConversation(v.conversation)
    case 'conversation.message':
      return isTalkMessage(v.message)
    case 'connections':
    case 'resync':
      return true
    default:
      return false
  }
}

const choice = (v: unknown): v is BindingChoice => obj(v) && str(v.value) && (v.label === undefined || str(v.label))

const chosen = (v: unknown): v is Record<string, BindingChoice> => obj(v) && Object.values(v).every(choice)

const bound = (v: unknown) => obj(v) && str(v.connection) && str(v.value) && (v.label === undefined || str(v.label)) && (v.more === undefined || arr(v.more, choice)) && (v.fields === undefined || chosen(v.fields)) && (v.profiles === undefined || arr(v.profiles, chosen))

const bindings = (v: unknown) => v === undefined || (obj(v) && Object.values(v).every(bound))

const variables = (v: unknown) => v === undefined || (obj(v) && Object.values(v).every(str))

function isRepository(v: unknown): v is Application['repositories'][number] {
  return obj(v) && str(v.id) && str(v.directory) && (v.kind === undefined || str(v.kind)) && bindings(v.bindings)
}

export function isApplication(v: unknown): v is Application {
  return obj(v) && str(v.id) && str(v.name) && bindings(v.bindings) && arr(v.repositories, isRepository) && variables(v.env)
}

export function isMcpTool(v: unknown): v is McpTool {
  return obj(v) && str(v.name) && v.name.length > 0
}

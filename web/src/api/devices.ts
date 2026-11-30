import type { SignInRelay } from './contract'

const WAIT_MS = 150000
const DESCRIBE_MS = 1500

export interface PairingAnswer {
  ok: boolean
  reason?: string
}

export interface AgentTexts {
  signInConfirm?: string
  signInHint?: string
}

export interface AgentDescription {
  offers: string[]
  texts: AgentTexts
}

export interface SignInAnswer {
  ok: boolean
  opened: boolean
}

type Done = { source?: string; type?: string; id?: string } & Record<string, unknown>

export function pageAgent(): string | null {
  return globalThis.document?.documentElement?.dataset.deviceRelay ?? null
}

function askAgent(type: string, payload: Record<string, unknown>, waitMs: number): Promise<Done | null> {
  const source = pageAgent()
  if (!source) return Promise.resolve(null)
  const id = globalThis.crypto.randomUUID()
  return new Promise((resolve) => {
    const finish = (answer: Done | null) => {
      clearTimeout(timer)
      globalThis.removeEventListener('message', listen)
      resolve(answer)
    }
    const listen = (event: MessageEvent) => {
      if (event.source !== globalThis.window) return
      const data = event.data as Done | null
      if (data?.source === source && data.type === `${type}-done` && data.id === id) finish(data)
    }
    const timer = setTimeout(() => finish(null), waitMs)
    globalThis.addEventListener('message', listen)
    globalThis.postMessage({ ...payload, source, type, id }, globalThis.location.origin)
  })
}

export async function offerPairing(server: string, code: string, waitMs = WAIT_MS): Promise<PairingAnswer> {
  if (!pageAgent()) return { ok: false, reason: 'missing' }
  const answer = await askAgent('device-pair', { server, code }, waitMs)
  if (!answer) return { ok: false, reason: 'timeout' }
  return { ok: answer.ok === true, reason: typeof answer.reason === 'string' ? answer.reason : undefined }
}

function textsOf(value: unknown): AgentTexts {
  const given = value && typeof value === 'object' ? (value as Record<string, unknown>) : {}
  const text = (key: string) => (typeof given[key] === 'string' && given[key] ? (given[key] as string) : undefined)
  return { signInConfirm: text('signInConfirm'), signInHint: text('signInHint') }
}

export async function describeAgent(language: string, waitMs = DESCRIBE_MS): Promise<AgentDescription | null> {
  const answer = await askAgent('device-describe', { language }, waitMs)
  if (!answer) return null
  const offers = Array.isArray(answer.offers) ? answer.offers.filter((offer): offer is string => typeof offer === 'string') : []
  return { offers, texts: textsOf(answer.texts) }
}

export async function askSignIn(relay: SignInRelay, url: string, waitMs = WAIT_MS): Promise<SignInAnswer> {
  const answer = await askAgent('device-sign-in', { from: relay.from, to: relay.to, url }, waitMs)
  return { ok: answer?.ok === true, opened: answer?.opened === true }
}

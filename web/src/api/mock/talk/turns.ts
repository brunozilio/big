import { ApiError } from '../../http'
import type { AskResponse, ConversationMessage as Message, Session, SessionEvent, ToolCall, TurnBlock } from '../../contract'
import { now } from '../../clock'
import { say } from '../say'
import { contact } from './people'
import { PAUSES } from './scripts'
import type { Script, ScriptCall } from './scripts'

const REAL_PACE = 900
const THOUGHT_MS = 900
const CHUNK_MS = 110
const CHUNK_WORDS = 3

type Emit = (events: SessionEvent[], live: boolean) => void

let made = 0
const newId = (kind: string) => `${kind}~${++made}`

export function turnAgents(who: string): Session['agents'] {
  const { id, name, avatar } = contact(who)
  return [{ id, name, avatar: avatar?.kind === 'icon' ? null : avatar }]
}

export function turnBlock(who: string, events: SessionEvent[], live: boolean): TurnBlock {
  return { type: 'turn', events, agents: turnAgents(who), live }
}

const DOING: Record<string, string> = { Procurou: 'Procurando', Leu: 'Lendo', Ajustou: 'Ajustando', Enviou: 'Enviando', Respondeu: 'Respondendo', Criou: 'Criando', Escreveu: 'Escrevendo', Conferiu: 'Conferindo', Pesquisou: 'Pesquisando', Buscou: 'Buscando', Consultou: 'Consultando', Comparou: 'Comparando', Listou: 'Listando', Somou: 'Somando' }

const doing = (title: string) => title.replace(/^\S+/, (verb) => DOING[verb] ?? verb)

function callOf(call: ScriptCall, state: ToolCall['state']): ToolCall {
  const { ms, output, ...rest } = call
  return { ...rest, title: state === 'running' ? doing(call.title) : call.title, id: newId('call'), state, durationMs: state === 'running' ? 0 : ms, output: state === 'running' ? undefined : output }
}

const seconds = (calls: ScriptCall[]) => calls.reduce((sum, call) => sum + call.ms, 0) / 1000

function pauseEvent(key: string, who: string, at: string): SessionEvent {
  const { asks } = PAUSES[key]!
  const base = { id: newId(key), at, agent: who }
  return asks.type === 'ask' ? { ...base, type: 'ask', questions: asks.questions, answers: null } : { ...base, type: 'permission', risk: 'low', tool: asks.tool, detail: asks.detail, scopes: ['turn', 'always'], resolution: 'pending' }
}

export function finished(who: string, script: Script, at: string): SessionEvent[] {
  const events: SessionEvent[] = script.rounds.flatMap(({ think, calls }): SessionEvent[] => [
    ...(think ? [{ id: newId('think'), at, type: 'thinking' as const, seconds: (think.length * THOUGHT_MS) / 1000, steps: think.map((text) => ({ text, done: true })), live: false }] : []),
    ...(calls ? [{ id: newId('tools'), at, agent: who, type: 'tools' as const, calls: calls.map((call) => callOf(call, 'ok')), seconds: seconds(calls), live: false }] : []),
  ])
  if (script.answer) events.push({ id: newId('said'), at, agent: who, type: 'assistant', text: script.answer })
  if (script.pause) events.push(pauseEvent(script.pause, who, at))
  return events
}

function resolved(event: SessionEvent, response: AskResponse): SessionEvent | null {
  if (event.type === 'ask' && !event.answers && response.kind === 'ask') return { ...event, answers: response.answers }
  if (event.type === 'permission' && event.resolution === 'pending' && response.kind === 'permission') return { ...event, resolution: response.decision }
  return null
}

export function respondedTo(message: Message, id: string, response: AskResponse): { events: SessionEvent[]; next: Script } {
  const block = message.blocks.find((one): one is TurnBlock => one.type === 'turn')
  const event = block?.events.find((one) => one.id === id)
  const answered = event ? resolved(event, response) : null
  const pause = PAUSES[id.split('~')[0] ?? '']
  if (!block || !answered || !pause) throw new ApiError(409, 'late', say('answeredLate'))
  return { events: block.events.map((one) => (one.id === id ? answered : one)), next: pause.then(response) }
}

function halted(event: SessionEvent): SessionEvent {
  if (event.type === 'thinking') return { ...event, live: false }
  if (event.type !== 'tools') return event
  const spent = event.calls.reduce((sum, call) => sum + call.durationMs, 0)
  const durationMs = Math.max(1, now() - new Date(event.at).getTime() - spent)
  return { ...event, live: false, calls: event.calls.map((call) => (call.state === 'running' ? { ...call, state: 'error', durationMs } : call)) }
}

export class TurnRun {
  private stopped = false
  private readonly began = Date.now()
  private readonly fresh: boolean
  private wake: () => void = () => undefined

  constructor(private readonly who: string, private readonly pace: number, private readonly told: Emit, private events: SessionEvent[] = []) {
    this.fresh = events.length === 0
  }

  private emit(events: SessionEvent[], live: boolean): void {
    if (!this.fresh) return this.told(events, live)
    const start = new Date(now() - (Date.now() - this.began)).toISOString()
    const end = new Date(now()).toISOString()
    this.told(events.map((one, at) => ({ ...one, at: at === 0 ? start : end })), live)
  }

  stop(): void {
    if (this.stopped) return
    this.stopped = true
    this.events = [...this.events.map(halted), { id: newId('status'), at: new Date(now()).toISOString(), type: 'status', status: 'info', text: 'Interrompido' }]
    this.emit(this.events, false)
    this.wake()
  }

  private async wait(ms: number): Promise<boolean> {
    await new Promise<void>((next) => {
      const timer = setTimeout(next, (ms * this.pace) / REAL_PACE)
      this.wake = () => {
        clearTimeout(timer)
        next()
      }
    })
    return !this.stopped
  }

  private set(event: SessionEvent): void {
    const known = this.events.some((one) => one.id === event.id)
    this.events = known ? this.events.map((one) => (one.id === event.id ? event : one)) : [...this.events, event]
    this.emit(this.events, true)
  }

  private start(kind: string) {
    return { id: newId(kind), at: new Date(now()).toISOString(), agent: this.who }
  }

  private async think(steps: string[]): Promise<boolean> {
    const base = this.start('think')
    for (let n = 1; n <= steps.length; n++) {
      this.set({ ...base, type: 'thinking', seconds: ((n - 1) * THOUGHT_MS) / 1000, live: true, steps: steps.slice(0, n).map((text, at) => ({ text, done: at < n - 1 })) })
      if (!(await this.wait(THOUGHT_MS))) return false
    }
    this.set({ ...base, type: 'thinking', seconds: (steps.length * THOUGHT_MS) / 1000, live: false, steps: steps.map((text) => ({ text, done: true })) })
    return true
  }

  private async work(calls: ScriptCall[]): Promise<boolean> {
    const base = this.start('tools')
    const shown: ToolCall[] = []
    for (const [at, call] of calls.entries()) {
      const running = callOf(call, 'running')
      shown.push(running)
      this.set({ ...base, type: 'tools', calls: [...shown], seconds: seconds(calls.slice(0, at)), live: true })
      if (!(await this.wait(call.ms))) return false
      shown[at] = { ...callOf(call, 'ok'), id: running.id }
    }
    this.set({ ...base, type: 'tools', calls: shown, seconds: seconds(calls), live: false })
    return true
  }

  private async say(text: string): Promise<boolean> {
    const base = this.start('said')
    const words = text.split(/(?<=\s)/)
    for (let n = CHUNK_WORDS; n < words.length + CHUNK_WORDS; n += CHUNK_WORDS) {
      this.set({ ...base, type: 'assistant', text: words.slice(0, n).join('').replace(/\s*(\n-)?\s*$/, '') })
      if (!(await this.wait(CHUNK_MS))) return false
    }
    return true
  }

  async play(script: Script): Promise<void> {
    for (const { think, calls } of script.rounds) {
      if (think && !(await this.think(think))) return
      if (calls && !(await this.work(calls))) return
    }
    if (script.answer && !(await this.say(script.answer))) return
    if (script.pause) this.events = [...this.events, pauseEvent(script.pause, this.who, new Date(now()).toISOString())]
    this.emit(this.events, false)
  }
}

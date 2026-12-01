import { ApiError } from '../../http'
import { now } from '../../clock'
import type { Conversation, ConversationMessage, ConversationsApi, Inbox, Item, LiveEvent, NewConversation, NewItem, SessionEvent, TalkAnswer, TalkBlock, TalkMessage, TurnAnswer } from '../../contract'
import { say } from '../say'
import { CONTACTS, contact, member } from './people'
import { scriptFor, type Script } from './scripts'
import { message, ofItem, seeded, type Held } from './seeds'
import { respondedTo, turnBlock, TurnRun } from './turns'

export interface TalkHost {
  pace: number
  items(): Item[]
  create(input: NewItem): Item
  archive(item: string, archived: boolean): void
  publish(event: LiveEvent): void
  wait<T>(value: () => T): Promise<T>
}

const CLEAR = /\b(corrig|cria|crie|implement|adicion|atualiz|remov|abr[ae]|faz(er)?|fa[cç]a|troc|mud)\w*/i
const CODE = /\b(bot[aã]o|tela|erro|bug|api|login|checkout|pix|c[oó]digo|endpoint|campo|filtro|relat[oó]rio|csv|teste|tarefa|depend[eê]ncia)/i

const wanted = (said: string): string[] => {
  const tasks = /tarefas?\s+(?:para|de|pra)\s+(.+)/i.exec(said)?.[1]
  if (tasks) return tasks.split(/\s+e outra (?:para|de|pra)\s+/i).map((one) => one.trim()).filter(Boolean)
  return CLEAR.test(said) && CODE.test(said) ? [said] : []
}

const asking = ({ messages }: Held): boolean =>
  messages.some((one) => one.blocks.some((block) => (block.type === 'choice' && block.answer === null) || (block.type === 'turn' && block.events.some((event) => (event.type === 'permission' && event.resolution === 'pending') || (event.type === 'ask' && !event.answers)))))

const answering = ({ messages }: Held): boolean => messages.some((one) => one.blocks.some((block) => block.type === 'turn' && block.live))

export class TalkWorld {
  private held: Held[] = seeded()
  private signs = new Map<string, string>()
  private turns = new Map<string, Set<TurnRun>>()

  constructor(private readonly host: TalkHost) {}

  private sync(): void {
    const known = new Set(this.held.flatMap((one) => one.conversation.items))
    this.host.items().forEach((item, at) => {
      if (!known.has(item.id)) this.held.push(ofItem(item, at))
    })
    for (const held of this.held) {
      const item = this.own(held.conversation)
      if (!item) continue
      const { title, origin, group, current, attention, impediment } = item
      const sign = [group, current, attention?.badge?.text, impediment?.reason].join('|')
      const before = this.signs.get(item.id)
      this.signs.set(item.id, sign)
      const updatedAt = before === undefined || before === sign ? held.conversation.updatedAt : new Date(now()).toISOString()
      held.conversation = { ...held.conversation, title, origin, archived: !!item.archivedAt, updatedAt }
    }
    const live = new Set(this.host.items().map((one) => one.id))
    this.held = this.held.filter(({ conversation }) => !conversation.id.startsWith('t-') || conversation.items.some((id) => live.has(id)))
  }

  private own(conversation: Conversation): Item | undefined {
    return conversation.task ? this.host.items().find((one) => one.id === conversation.task) : undefined
  }

  private find(id: string): Held {
    this.sync()
    const found = this.held.find((one) => one.conversation.id === id)
    if (!found) throw new ApiError(404, 'not_found', say('sessionNotFound', { id }))
    return found
  }

  private patch(id: string, change: Partial<Conversation>): Conversation {
    const held = this.find(id)
    held.conversation = { ...held.conversation, ...change }
    this.host.publish({ type: 'conversation', conversation: held.conversation })
    return held.conversation
  }

  private put(id: string, next: ConversationMessage): ConversationMessage {
    const held = this.find(id)
    const at = held.messages.findIndex((one) => one.id === next.id)
    held.messages = at < 0 ? [...held.messages, next] : held.messages.map((one) => (one.id === next.id ? next : one))
    this.host.publish({ type: 'conversation.message', message: next })
    this.patch(id, { last: held.messages.at(-1) ?? null, updatedAt: new Date(now()).toISOString() })
    return next
  }

  private play(shown: ConversationMessage, script: Script, before: SessionEvent[] = []): ConversationMessage {
    const { conversation: id, author } = shown
    const turns = this.turns.get(id) ?? new Set<TurnRun>()
    this.turns.set(id, turns)
    const show = (events: SessionEvent[], live: boolean) => void this.put(id, { ...shown, blocks: [turnBlock(author, events, live)] })
    const run = new TurnRun(author, this.host.pace, show, before)
    turns.add(run)
    show(before, true)
    void run.play(script).finally(() => turns.delete(run))
    return { ...shown, blocks: [turnBlock(author, before, true)] }
  }

  private answering(id: string, mentions: string[]): string[] {
    const { group, members } = this.find(id).conversation
    const agents = members.filter((one) => one.contact.agent).map((one) => one.contact.id)
    const called = agents.filter((one) => mentions.includes(one))
    if (called.length) return called
    return group ? [] : agents.slice(0, 1)
  }

  private join(id: string, mentions: string[]): void {
    const { members } = this.find(id).conversation
    const joining = [...new Set(mentions)].filter((one) => contact(one).agent && !members.some((each) => each.contact.id === one))
    if (joining.length) this.patch(id, { members: [...members, ...joining.map((one) => ({ contact: contact(one), replies: 'mention' }))] })
  }

  private open(id: string, who: string, input: NewItem): void {
    const held = this.find(id)
    const item = this.host.create(input)
    held.conversation = { ...held.conversation, items: [...held.conversation.items, item.id] }
    this.put(id, message(id, who, [{ type: 'item', item: item.id, title: item.title }]))
  }

  say(id: string, said: TalkMessage, input?: NewItem): ConversationMessage {
    this.join(id, said.mentions)
    const sent = this.put(id, message(id, 'you', [{ type: 'text', text: said.text }]))
    const who = this.answering(id, said.mentions)
    const first = who[0]
    if (!first) return sent
    const issues = (input?.sources ?? []).length > 0
    const tasks = issues ? [said.text] : wanted(said.text)
    if (tasks.length === 0) {
      for (const one of who) this.play(message(id, one, []), scriptFor(one, said.text))
      return sent
    }
    const base: NewItem = input ?? { text: '', model: said.model ?? '', effort: said.effort, attachments: said.attachments }
    for (const text of tasks) this.open(id, first, { ...base, text })
    return sent
  }

  start({ members, title, first }: NewConversation): Conversation {
    const direct = members.length === 1 ? this.held.find(({ conversation: one }) => !one.group && one.items.length === 0 && one.members.length === 2 && one.members.some((m) => m.contact.id === members[0])) : undefined
    if (direct && !first) return direct.conversation
    const routed = members.length ? members : [first && ((first.sources ?? []).length > 0 || CODE.test(first.text)) ? 'ag-iris' : 'ag-lume']
    const group = routed.length > 1
    const asked = first?.text.trim() || (first?.sources ?? []).map((one) => one.subject).join(', ')
    const id = `c-${now()}-${this.held.length}`
    const named = title?.trim() || asked || routed.map((one) => contact(one).name).join(', ')
    const conversation: Conversation = { id, group, origin: null, task: null, items: [], last: null, unread: 0, muted: false, pinned: false, archived: false, title: named, members: [member('you', group), ...routed.map((one) => member(one, group))], updatedAt: new Date(now()).toISOString() }
    this.held.push({ conversation, messages: [] })
    this.host.publish({ type: 'conversation', conversation })
    if (first) this.say(id, { text: asked, mentions: [], model: first.model, effort: first.effort, attachments: first.attachments }, first)
    const [only, ...more] = this.find(id).conversation.items
    return only && !more.length && !members.length ? this.patch(id, { task: only }) : this.find(id).conversation
  }

  answer(id: string, given: TalkAnswer): ConversationMessage {
    const asked = this.find(id).messages.find((one) => one.id === given.message)
    if (!asked) throw new ApiError(404, 'not_found', say('sessionNotFound', { id }))
    const blocks = asked.blocks.map((block): TalkBlock => (block.type === 'choice' ? { ...block, answer: given.value } : block))
    const next = this.put(id, { ...asked, blocks })
    const choice = asked.blocks.find((block) => block.type === 'choice')
    this.play(message(id, asked.author, []), scriptFor(asked.author, choice?.type === 'choice' ? `${choice.question} ${given.value}` : given.value))
    return next
  }

  respond(id: string, given: TurnAnswer): ConversationMessage {
    const asked = this.find(id).messages.find((one) => one.id === given.message)
    if (!asked) throw new ApiError(404, 'not_found', say('sessionNotFound', { id }))
    const { events, next } = respondedTo(asked, given.event, given.response)
    return this.play(asked, next, events)
  }

  change(id: string, change: Partial<Conversation>): Conversation {
    const { conversation } = this.find(id)
    const item = this.own(conversation)
    if (item && change.archived !== undefined) {
      if (change.archived && item.group !== 'delivered') throw new ApiError(409, 'archive_only_delivered', say('archiveOnlyDelivered'))
      this.host.archive(item.id, change.archived)
    }
    return this.patch(id, change)
  }

  stop(id: string): void {
    for (const run of [...(this.turns.get(id) ?? [])]) run.stop()
  }

  inbox(): Inbox {
    this.sync()
    const all = this.held.map((one) => one.conversation)
    const items = this.host.items()
    const status = (one: Conversation): Item['group'] | 'talk' => {
      const groups = one.items.flatMap((id) => items.find((item) => item.id === id)?.group ?? [])
      if (groups.includes('you') || asking(this.find(one.id))) return 'you'
      if (groups.includes('running') || answering(this.find(one.id))) return 'running'
      return one.task ? 'delivered' : 'talk'
    }
    const placed = new Map(all.map((one) => [one.id, status(one)]))
    const section = (key: Item['group'] | 'talk', label: string, glyph: string) => ({ key, label, glyph, conversations: all.filter((one) => placed.get(one.id) === key).map((one) => one.id) })
    return {
      conversations: all,
      sections: [section('you', say('talkYou'), 'in_review'), section('running', say('talkRunning'), 'in_progress'), section('talk', say('talkTalks'), 'todo'), section('delivered', say('talkDelivered'), 'done')],
    }
  }

  api(): ConversationsApi {
    const { wait } = this.host
    return {
      inbox: () => wait(() => this.inbox()),
      thread: (id) => wait(() => ({ ...this.find(id) })),
      contacts: () => wait(() => [
        { key: 'agent', label: say('talkAgents'), contacts: CONTACTS.filter((one) => one.agent) },
        { key: 'person', label: say('talkPeople'), contacts: CONTACTS.filter((one) => !one.agent && !one.you) },
      ]),
      startConversation: (wantedOne) => wait(() => this.start(wantedOne)),
      changeConversation: (id, change) => wait(() => this.change(id, change)),
      say: (id, said) => wait(() => this.say(id, said)),
      answerMessage: (id, given) => wait(() => this.answer(id, given)),
      respondTurn: (id, given) => wait(() => this.respond(id, given)),
      stopReply: (id) => wait(() => this.stop(id)),
      readConversation: (id) => wait(() => void (this.find(id).conversation.unread && this.patch(id, { unread: 0 }))),
    }
  }
}

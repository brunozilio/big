import type { Conversation, Inbox, InboxSection, Item, TalkBlock, OwnGroup } from '@/api/contract'
import { belongs } from '@/api/groups'
import { fold } from '@/app/palette'

export interface View {
  query: string
  archived: boolean
}

export function ownItem(conversation: Conversation, items: Item[]): Item | undefined {
  return conversation.task ? items.find((one) => one.id === conversation.task) : undefined
}

export function shown(inbox: Inbox, { query, archived }: View): Conversation[] {
  const words = fold(query).split(/\s+/).filter(Boolean)
  return inbox.conversations.filter((one) => {
    if (one.archived !== archived) return false
    const text = fold([one.title, one.origin?.key, ...one.members.map((m) => m.contact.name)].filter(Boolean).join(' '))
    return words.every((word) => text.includes(word))
  })
}

export interface Grouped {
  section: InboxSection | null
  rows: Conversation[]
}

export function ofGroup(inbox: Inbox, inGroup: string | null, ownGroups: OwnGroup[]): Inbox {
  return { ...inbox, conversations: inbox.conversations.filter((one) => belongs(one, inGroup, ownGroups)) }
}

export function grouped(inbox: Inbox, view: View): Grouped[] {
  const rows = shown(inbox, view)
  const rest = rows.filter((one) => !one.pinned)
  const sections = inbox.sections.map((section) => ({ section, rows: rest.filter((one) => section.conversations.includes(one.id)) }))
  return [{ section: null, rows: rows.filter((one) => one.pinned) }, ...sections].filter((one) => one.rows.length > 0)
}

const CLOSED = 'talk.closed'

export function closedSections(): string[] {
  try {
    const found: unknown = JSON.parse(localStorage.getItem(CLOSED) ?? '[]')
    return Array.isArray(found) ? found.filter((one): one is string => typeof one === 'string') : []
  } catch {
    return []
  }
}

export function keepClosed(closed: string[]) {
  try {
    localStorage.setItem(CLOSED, JSON.stringify(closed))
  } catch {
    return
  }
}

export function preview(blocks: TalkBlock[]): string {
  for (const block of blocks) {
    if (block.type === 'text' || block.type === 'notice') return block.text
    if (block.type === 'choice') return block.question
    if (block.type === 'card' && block.title) return block.title
    if (block.type === 'item') return block.title
    if (block.type !== 'turn') continue
    for (const event of [...block.events].reverse()) {
      if (event.type === 'permission') return event.detail
      if (event.type === 'ask') return event.questions[0]?.question ?? ''
      if (event.type === 'assistant') return event.text.replace(/[*_`#]/g, '')
      if (event.type === 'tools') return event.calls[event.calls.length - 1]?.title ?? ''
    }
  }
  return ''
}

export function conversationOfItem(inbox: Inbox | null, item: string): Conversation | undefined {
  return inbox?.conversations.find((one) => one.items.includes(item))
}

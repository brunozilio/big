import type { Conversation, Inbox, Item, TalkBlock } from '@/api/contract'
import { fold } from '@/app/palette'

export const ALL = 'all'

export interface View {
  filter: string
  query: string
  archived: boolean
}

export function ownItem(conversation: Conversation, items: Item[]): Item | undefined {
  return conversation.task ? items.find((one) => one.id === conversation.task) : undefined
}

export function shown(inbox: Inbox, { filter, query, archived }: View): Conversation[] {
  const chosen = inbox.filters.find((one) => one.key === filter)
  const words = fold(query).split(/\s+/).filter(Boolean)
  return inbox.conversations.filter((one) => {
    if (one.archived !== archived) return false
    if (chosen && !chosen.conversations.includes(one.id)) return false
    const text = fold([one.title, one.origin?.key, ...one.members.map((m) => m.contact.name)].filter(Boolean).join(' '))
    return words.every((word) => text.includes(word))
  })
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

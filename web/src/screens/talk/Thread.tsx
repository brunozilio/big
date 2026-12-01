import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { api } from '@/api'
import { now } from '@/api/clock'
import type { Contact, Conversation, ConversationMessage, Thread as Loaded } from '@/api/contract'
import { errorText, useStore, useThread } from '@/api/store'
import { Composer } from '@/chat/Composer'
import { handleOf, Marked, mentionsIn, type Mentionable } from '@/chat/mentions'
import { useRememberedModel } from '@/chat/remembered'
import { currentLanguage, localeOf, useT } from '@/i18n'
import { cn } from '@/ui/cn'
import { EmptyState, Spinner } from '@/ui/display'
import { BlockRow } from './blocks'
import { Face, others } from './faces'
import { useContacts } from './contacts'

const NEAR = 80
const DAY = 86_400_000

function dayOf(iso: string): string {
  const locale = localeOf(currentLanguage())
  const days = Math.floor(now() / DAY) - Math.floor(new Date(iso).getTime() / DAY)
  if (days < 2) return new Intl.RelativeTimeFormat(locale, { numeric: 'auto' }).format(-days, 'day')
  return new Intl.DateTimeFormat(locale, { day: 'numeric', month: 'long' }).format(new Date(iso))
}

const clock = (iso: string) => new Intl.DateTimeFormat(localeOf(currentLanguage()), { hour: '2-digit', minute: '2-digit' }).format(new Date(iso))

interface RowProps {
  message: ConversationMessage
  author: Contact | undefined
  same: boolean
  group: boolean
  last: boolean
  task: string | null
  names: string[]
  onConnect: (provider: string) => void
}

function Said({ message, author, names }: Pick<RowProps, 'message' | 'author' | 'names'>) {
  const mine = !!author?.you
  return (
    <>
      {message.blocks.map((block, at) => block.type === 'text' && (
        <div key={at} className={cn('w-fit max-w-[75%] whitespace-pre-wrap break-words rounded-overlay px-4 py-2.5 text-md', mine ? 'ml-auto bg-primary text-primary-fg' : 'bg-inset text-fg')}>
          <Marked text={block.text} names={names} className={mine ? 'text-[#7ab8ff] dark:text-[#0b63c4]' : 'text-info-fg'} />
        </div>
      ))}
    </>
  )
}

function MessageRow({ message, author, same, group, last, task, names, onConnect }: RowProps) {
  if (author?.you) return <div className={cn(same ? 'mt-1.5' : 'mt-6')}><Said message={message} author={author} names={names} /></div>
  const turn = message.blocks.some((block) => block.type === 'turn')
  const head = !same && (group || !author?.agent || !turn)
  return (
    <article className={cn(same ? 'mt-3' : 'mt-6')}>
      {head && author && (
        <div className="mb-2 flex items-center gap-2 text-base">
          <Face contact={author} size={22} />
          <span className="font-medium text-fg">{author.name}</span>
          <time className="text-sm tabular-nums text-faint">{clock(message.at)}</time>
        </div>
      )}
      <div className={cn('space-y-3', head && 'pl-[30px]', same && 'pl-[30px]', group && turn && '[&_section_.prose-chat]:ml-0')}>
        {author && !author.agent && author.kind === 'person' ? <Said message={message} author={author} names={names} /> : message.blocks.map((block, at) => <BlockRow key={at} block={block} message={message} last={last} task={task} onConnect={onConnect} />)}
      </div>
    </article>
  )
}

function usePinned(count: number, sign: unknown, id: string, ready: boolean) {
  const scroller = useRef<HTMLDivElement>(null)
  const content = useRef<HTMLDivElement>(null)
  const pinned = useRef(true)
  const end = () => {
    const el = scroller.current
    if (el && pinned.current) el.scrollTop = el.scrollHeight
  }
  useLayoutEffect(() => {
    pinned.current = true
    end()
  }, [id, ready])
  useEffect(end, [count, sign])
  useEffect(() => {
    const el = content.current
    if (!el || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(end)
    observer.observe(el)
    return () => observer.disconnect()
  }, [ready])
  const onScroll = () => {
    const el = scroller.current
    if (el) pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < NEAR
  }
  return { scroller, content, onScroll, stick: () => { pinned.current = true } }
}

function Messages({ thread, names, onConnect, pin }: { thread: Loaded; names: string[]; onConnect: (provider: string) => void; pin: ReturnType<typeof usePinned> }) {
  const t = useT()
  const { conversation, messages } = thread
  const contacts = useMemo(() => new Map(conversation.members.map((one) => [one.contact.id, one.contact])), [conversation.members])
  const lastItem = [...messages].reverse().find((one) => one.blocks.some((block) => block.type === 'item'))?.id
  return (
    <div ref={pin.scroller} onScroll={pin.onScroll} className="scrollbar-thin min-h-0 flex-1 overflow-y-auto">
      <div ref={pin.content} role="log" aria-live="polite" aria-label={t('plan.messages')} className="mx-auto w-full max-w-[820px] px-5 pb-10 pt-4 sm:px-8">
        {messages.map((message, at) => {
          const before = messages[at - 1]
          const day = dayOf(message.at)
          const newDay = !before || dayOf(before.at) !== day
          return (
            <div key={message.id}>
              {newDay && <p className="mt-4 text-center text-sm text-faint first-letter:uppercase">{day}</p>}
              <MessageRow message={message} author={contacts.get(message.author)} same={!newDay && before?.author === message.author} group={conversation.group} last={message.id === lastItem} task={conversation.task} names={names} onConnect={onConnect} />
            </div>
          )
        })}
      </div>
    </div>
  )
}

function Say({ thread, mentions, stick }: { thread: Loaded; mentions: Mentionable[]; stick: () => void }) {
  const t = useT()
  const { id } = thread.conversation
  const [model, setModel] = useRememberedModel()
  const [error, setError] = useState<string | null>(null)
  const running = thread.messages.some((one) => one.blocks.some((block) => block.type === 'turn' && block.live))
  return (
    <div className="mx-auto w-full max-w-[820px] px-4 pb-4 sm:px-8">
      <Composer
        autoFocus
        running={running}
        onStop={() => void api().stopReply(id)}
        placeholder={t('talk.message')}
        model={model}
        onModel={setModel}
        mentions={mentions}
        onSubmit={(input) => {
          stick()
          setError(null)
          api().say(id, { text: input.text, model: input.model, effort: input.effort, attachments: input.attachments, mentions: mentionsIn(input.text, mentions) }).catch((e: unknown) => setError(errorText(e)))
        }}
      />
      {error && <p role="alert" className="mt-2 px-2 text-sm text-danger-fg">{error}</p>}
    </div>
  )
}

export function useRead(conversation: Conversation | undefined) {
  const id = conversation?.id
  const unread = conversation?.unread ?? 0
  useEffect(() => {
    if (id && unread > 0) void api().readConversation(id).catch(() => undefined)
  }, [id, unread])
}

export function useMentionables(): Mentionable[] {
  const sections = useContacts()
  return useMemo(() => sections.flatMap((one) => one.contacts).map((one) => ({ id: one.id, name: one.name, about: one.about, face: <Face contact={one} size={22} /> })), [sections])
}

export function Thread({ id, onConnect }: { id: string; onConnect: (provider: string) => void }) {
  const { data, error } = useThread(id)
  const all = useMentionables()
  const pin = usePinned(data?.messages.length ?? 0, data?.messages[data.messages.length - 1], id, !!data)
  useRead(useStore((s) => s.inbox?.conversations.find((one) => one.id === id)))
  if (!data) return <div className="flex h-full items-center justify-center">{error ? <EmptyState title={error} /> : <Spinner />}</div>
  const { conversation } = data
  const inside = new Set(others(conversation).map((one) => one.id))
  const mentions = conversation.group ? all.filter((one) => inside.has(one.id)).concat(all.filter((one) => !inside.has(one.id))) : all
  return (
    <div className="flex h-full min-h-0 flex-col">
      <Messages thread={data} names={all.map(handleOf)} onConnect={onConnect} pin={pin} />
      <Say thread={data} mentions={mentions} stick={pin.stick} />
    </div>
  )
}

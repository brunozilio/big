import { lazy, Suspense, useEffect, type CSSProperties } from 'react'
import type { Conversation, Item } from '@/api/contract'
import { refreshInbox, useStore } from '@/api/store'
import { useT } from '@/i18n'
import { IconButton } from '@/ui/button'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { ChatView } from '@/chat/ChatView'
import { ListSkeleton, Spinner } from '@/ui/display'
import { TaskCard } from './blocks'
import { Faces, others } from './faces'
import { conversationOfItem, ownItem } from './inbox'
import { List } from './List'
import { Start } from './Start'
import { Thread, useRead } from './Thread'
import { useWidth, WIDTH } from './width'

const ItemPage = lazy(() => import('../items/ItemModal').then((m) => ({ default: m.ItemPage })))

export interface TalkRoute {
  conversation: string | null
  item: string | null
  step: string | null
  fresh: boolean
}

export interface TalkNav {
  home: () => void
  create: () => void
  conversation: (id: string) => void
  item: (id: string, step?: string) => void
  connect: (provider: string) => void
  palette: () => void
}

function ThreadHead({ conversation, onBack }: { conversation: Conversation; onBack: () => void }) {
  const t = useT()
  const people = others(conversation)
  const single = !conversation.group && people[0]
  return (
    <header className="flex h-14 shrink-0 items-center gap-3 border-b px-4 md:px-5">
      <IconButton tooltip={t('talk.back')} onClick={onBack} className="md:hidden"><Icon name="left" size={18} /></IconButton>
      <span className="min-w-0 flex-1 truncate text-lg font-medium tracking-tightish text-fg">{conversation.title}</span>
      {single && single.name !== conversation.title && <span className="hidden text-base text-muted sm:block">{single.name}</span>}
      <Faces contacts={people} size={24} />
    </header>
  )
}

function Task({ it, conversation, talking, step, nav }: { it: Item; conversation: Conversation | undefined; talking: boolean; step: string | null; nav: TalkNav }) {
  const t = useT()
  const own = conversation?.task === it.id && conversation.says
  const open = () => conversation && nav.conversation(conversation.id)
  const view = conversation ? <div className="h-full overflow-hidden rounded-card bg-bg shadow-card"><Thread id={conversation.id} onConnect={nav.connect} /></div> : null
  return (
    <ItemPage
      it={it}
      step={step}
      onStep={(next) => nav.item(it.id, next)}
      onClose={nav.home}
      onConnect={nav.connect}
      talk={{ on: talking && !!own, offered: !!own, label: t('talk.thread'), unread: conversation?.unread ?? 0, open, view, members: conversation ? <span className="hidden sm:flex"><Faces contacts={others(conversation)} /></span> : null }}
    />
  )
}

const BEGIN_POLL_MS = 1000

function SessionPane({ conversation, onConnect }: { conversation: Conversation; onConnect: (provider: string) => void }) {
  const items = useStore((s) => s.items)
  const opened = items.filter((it) => conversation.items.includes(it.id))
  useRead(conversation)
  const begun = !!conversation.session
  useEffect(() => {
    if (begun) return
    const asking = setInterval(refreshInbox, BEGIN_POLL_MS)
    return () => clearInterval(asking)
  }, [begun])
  if (!conversation.session) return <div className="flex h-full items-center justify-center"><Spinner /></div>
  const cards = opened.length > 0 ? <div className="space-y-2">{opened.map((it) => <TaskCard key={it.id} it={it} last={false} onConnect={onConnect} />)}</div> : undefined
  return <ChatView sessionId={conversation.session} composer below={cards} />
}

function Pane({ route, nav }: { route: TalkRoute; nav: TalkNav }) {
  const inbox = useStore((s) => s.inbox)
  const items = useStore((s) => s.items)
  const ready = useStore((s) => s.ready)
  const conversation = route.item ? conversationOfItem(inbox, route.item) : inbox?.conversations.find((one) => one.id === route.conversation)
  const it = route.item ? items.find((one) => one.id === route.item) : conversation && ownItem(conversation, items)
  if (it) return <Suspense fallback={<ListSkeleton />}><Task key={it.id} it={it} conversation={conversation} talking={!route.item} step={route.step} nav={nav} /></Suspense>
  if (conversation) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        <ThreadHead conversation={conversation} onBack={nav.home} />
        <div className="min-h-0 flex-1">{conversation.says ? <Thread key={conversation.id} id={conversation.id} onConnect={nav.connect} /> : <SessionPane key={conversation.id} conversation={conversation} onConnect={nav.connect} />}</div>
      </div>
    )
  }
  if ((route.item || route.conversation) && (!ready || !inbox)) return <ListSkeleton />
  return <Start onStarted={nav.conversation} onBack={nav.home} />
}

export function Talk({ route, nav }: { route: TalkRoute; nav: TalkNav }) {
  const inbox = useStore((s) => s.inbox)
  const items = useStore((s) => s.items)
  const active = route.item ? conversationOfItem(inbox, route.item)?.id ?? null : route.conversation
  const inside = !!active || !!route.item || route.fresh
  const open = (conversation: Conversation) => {
    const it = ownItem(conversation, items)
    if (it) nav.item(it.id)
    else nav.conversation(conversation.id)
  }
  const t = useT()
  const { frame, width, dragging, handle } = useWidth()
  return (
    <div ref={frame} style={{ '--list': `${width}px` } as CSSProperties} className={cn('relative flex h-full min-h-0', dragging && 'cursor-col-resize select-none')}>
      <List active={active} onOpen={open} onNew={nav.create} onPalette={nav.palette} className={cn('w-full md:w-[--list] md:shrink-0', inside && 'hidden md:flex')} />
      <div role="separator" aria-orientation="vertical" aria-label={t('talk.resize')} aria-valuenow={width} aria-valuemin={WIDTH.least} aria-valuemax={WIDTH.most} tabIndex={0} {...handle} className="group relative z-10 hidden w-px shrink-0 cursor-col-resize touch-none bg-line outline-none md:block">
        <span className="absolute inset-y-0 -left-1.5 w-3" />
        <span className={cn('absolute inset-y-0 -left-px w-[3px] transition-colors group-hover:bg-line-strong group-focus-visible:bg-info', dragging && '!bg-info')} />
      </div>
      <div className={cn('min-w-0 flex-1', dragging && 'pointer-events-none', !inside && 'hidden md:block')}><Pane route={route} nav={nav} /></div>
    </div>
  )
}

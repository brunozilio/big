import { lazy, Suspense } from 'react'
import type { Conversation, Item } from '@/api/contract'
import { useStore } from '@/api/store'
import { useT } from '@/i18n'
import { IconButton } from '@/ui/button'
import { cn } from '@/ui/cn'
import { ListSkeleton } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { Faces, others } from './faces'
import { conversationOfItem, ownItem } from './inbox'
import { List } from './List'
import { Start } from './Start'
import { Thread } from './Thread'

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
  const own = conversation?.task === it.id
  const open = () => conversation && nav.conversation(conversation.id)
  const view = conversation ? <div className="h-full overflow-hidden rounded-card bg-bg shadow-card"><Thread id={conversation.id} onConnect={nav.connect} /></div> : null
  return (
    <ItemPage
      it={it}
      step={step}
      onStep={(next) => nav.item(it.id, next)}
      onClose={nav.home}
      onConnect={nav.connect}
      talk={{ on: talking && !!own, label: t('talk.thread'), unread: conversation?.unread ?? 0, open, view, members: conversation ? <span className="hidden sm:flex"><Faces contacts={others(conversation)} /></span> : null }}
    />
  )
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
        <div className="min-h-0 flex-1"><Thread key={conversation.id} id={conversation.id} onConnect={nav.connect} /></div>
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
  return (
    <div className="flex h-full min-h-0">
      <List active={active} onOpen={open} onNew={nav.create} onPalette={nav.palette} className={cn('w-full md:w-[340px] md:shrink-0 md:border-r', inside && 'hidden md:flex')} />
      <div className={cn('min-w-0 flex-1', !inside && 'hidden md:block')}><Pane route={route} nav={nav} /></div>
    </div>
  )
}

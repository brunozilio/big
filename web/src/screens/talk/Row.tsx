import { memo, useEffect, useRef } from 'react'
import { api } from '@/api'
import { mins, minutesSince } from '@/api/clock'
import type { Conversation, ConversationPatch, Item } from '@/api/contract'
import { plural, useT } from '@/i18n'
import { spoken } from '@/i18n/server'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { Menu, MenuContent, MenuItem, MenuTrigger } from '@/ui/overlay'
import { Node, nodeState, report, stateLabel, trailPosition } from '../items/parts'
import { useMinutesSince } from '../items/ticker'
import { ConversationFace } from './faces'
import { ownItem, preview } from './inbox'

function Doing({ it }: { it: Item }) {
  const t = useT()
  const { top, at } = trailPosition(it)
  const current = top[at]
  if (!current) return null
  const state = nodeState(it, current)
  const said = it.impediment ? spoken(t, it.impediment.said, it.impediment.reason) : it.attention?.badge ? spoken(t, it.attention.badge.said, it.attention.badge.text) : it.doneAt ? t('items.group_delivered') : it.activity ? spoken(t, it.activity.said, it.activity.text) : stateLabel(t, state)
  const danger = it.attention?.badge?.tone === 'danger' || it.activity?.tone === 'danger'
  return (
    <span className="flex min-w-0 flex-1 items-center gap-1.5">
      <Node s={current} state={state} size={16} />
      <span className={cn('truncate', danger ? 'text-danger-fg' : it.live && !it.impediment && !it.attention ? 'text-shimmer' : 'text-muted')}>{said}</span>
      {!it.doneAt && <span className="shrink-0 tabular-nums text-faint">{at + 1}/{top.length}</span>}
    </span>
  )
}

function RowMenu({ conversation, item }: { conversation: Conversation; item: Item | undefined }) {
  const t = useT()
  const change = (patch: ConversationPatch) => void api().changeConversation(conversation.id, patch).catch(report)
  const may = !item || item.group === 'delivered'
  return (
    <Menu>
      <MenuTrigger asChild>
        <button aria-label={t('talk.more')} onClick={(e) => e.stopPropagation()} className="absolute bottom-2 right-2 flex size-6 items-center justify-center rounded-control-sm bg-active text-fg2 opacity-0 transition-opacity hover:text-fg focus-visible:opacity-100 group-hover:opacity-100 data-[state=open]:opacity-100">
          <Icon name="more" size={15} />
        </button>
      </MenuTrigger>
      <MenuContent align="end">
        <MenuItem icon={<Icon name="pin" size={16} />} onSelect={() => change({ pinned: !conversation.pinned })}>{t(conversation.pinned ? 'talk.unpin' : 'talk.pin')}</MenuItem>
        <MenuItem icon={<Icon name={conversation.muted ? 'bell' : 'mute'} size={16} />} onSelect={() => change({ muted: !conversation.muted })}>{t(conversation.muted ? 'talk.unmute' : 'talk.mute')}</MenuItem>
        {may && <MenuItem icon={<Icon name={conversation.archived ? 'refresh' : 'archive'} size={16} />} onSelect={() => change({ archived: !conversation.archived })}>{t(conversation.archived ? 'talk.unarchive' : 'talk.archive')}</MenuItem>}
      </MenuContent>
    </Menu>
  )
}

function useLastLine(conversation: Conversation): string {
  const t = useT()
  const last = conversation.last
  if (!last) return ''
  const said = preview(last.blocks)
  if (last.author === 'you' || conversation.members.some((one) => one.contact.you && one.contact.id === last.author)) return `${t('talk.you')}: ${said}`
  const author = conversation.members.find((one) => one.contact.id === last.author)?.contact
  return conversation.group && author ? `${author.name.split(' ')[0]}: ${said}` : said
}

export const Row = memo(function Row({ conversation, items, active, onOpen }: { conversation: Conversation; items: Item[]; active: boolean; onOpen: (conversation: Conversation) => void }) {
  const t = useT()
  useMinutesSince(conversation.updatedAt)
  const said = useLastLine(conversation)
  const item = ownItem(conversation, items)
  const { unread, muted, pinned } = conversation
  const row = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (active) row.current?.scrollIntoView?.({ block: 'nearest' })
  }, [active])
  return (
    <div ref={row} className="group relative">
      <button
        aria-current={active ? 'page' : undefined}
        onClick={() => onOpen(conversation)}
        className={cn('flex w-full items-center gap-3 rounded-control px-2.5 py-2 text-left transition-colors', active ? 'bg-active' : 'hover:bg-hover')}
      >
        <ConversationFace conversation={conversation} size={38} />
        <span className="min-w-0 flex-1">
          <span className="flex items-center gap-1.5">
            <span className={cn('min-w-0 flex-1 truncate text-base text-fg', unread > 0 ? 'font-semibold' : 'font-medium')}>{conversation.title}</span>
            {pinned && <span title={t('talk.pinned')} className="flex text-faint"><Icon name="pin" size={13} /></span>}
            {muted && <span title={t('talk.muted')} className="flex text-faint"><Icon name="mute" size={13} /></span>}
            <span className={cn('shrink-0 text-xs tabular-nums', unread > 0 && !muted ? 'text-info-fg' : 'text-faint')}>{mins(Math.max(1, minutesSince(conversation.updatedAt)))}</span>
          </span>
          <span className="mt-0.5 flex h-5 items-center gap-2 text-sm">
            {item && conversation.origin && <span className="shrink-0 text-faint">{conversation.origin.key}</span>}
            {item ? <Doing it={item} /> : <span className="min-w-0 flex-1 truncate text-muted">{said}</span>}
            {unread > 0 && <span aria-label={t(`talk.unread_${plural(unread)}`, { n: unread })} className={cn('flex h-[18px] min-w-[18px] shrink-0 items-center justify-center rounded-full px-1.5 text-2xs font-semibold tabular-nums text-white', muted ? 'bg-line-strong' : 'bg-info-solid')}>{unread}</span>}
          </span>
        </span>
      </button>
      <RowMenu conversation={conversation} item={item} />
    </div>
  )
})

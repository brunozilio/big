import { useState } from 'react'
import { useNavigate } from 'react-router-dom'
import type { Conversation } from '@/api/contract'
import { useStore } from '@/api/store'
import { ConnectionIndicator } from '@/app/connection'
import { hotkeyLabel } from '@/app/escape'
import { useLanguage, useT } from '@/i18n'
import { plugins } from '@/plugins/registry'
import { screenPath } from '@/plugins/host'
import { Button } from '@/ui/button'
import { cn } from '@/ui/cn'
import { ListSkeleton } from '@/ui/display'
import { ProductMark } from '@/ui/domain'
import { Input } from '@/ui/form'
import { Icon, isIconName, type IconName } from '@/ui/icon'
import { Tooltip } from '@/ui/overlay'
import { ALL, shown, type View } from './inbox'
import { Row } from './Row'

function HeadButton({ label, icon, onClick }: { label: string; icon: IconName; onClick: () => void }) {
  return (
    <Tooltip content={label} side="bottom">
      <button aria-label={label} onClick={onClick} className="flex size-8 items-center justify-center rounded-control text-fg2 transition-colors hover:bg-hover hover:text-fg">
        <Icon name={icon} size={18} />
      </button>
    </Tooltip>
  )
}

function Head({ onPalette }: { onPalette: () => void }) {
  const t = useT()
  const language = useLanguage()
  const navigate = useNavigate()
  return (
    <div className="flex h-14 shrink-0 items-center gap-1 pl-4 pr-3">
      <button aria-label={t('talk.create')} onClick={() => navigate('/')} className="mr-auto flex rounded-control-sm"><ProductMark /></button>
      <ConnectionIndicator />
      <HeadButton label={t('app.paletteOpen', { keys: hotkeyLabel('k') })} icon="search" onClick={onPalette} />
      {plugins().screens.map((one) => <HeadButton key={one.id} label={one.label(language)} icon={isIconName(one.icon) ? one.icon : 'apps'} onClick={() => navigate(screenPath(one.id))} />)}
      <HeadButton label={t('app.settings')} icon="settings" onClick={() => navigate('/settings/connections')} />
    </div>
  )
}

function Filters({ view, onView }: { view: View; onView: (patch: Partial<View>) => void }) {
  const t = useT()
  const filters = useStore((s) => s.inbox?.filters) ?? []
  const all = [{ key: ALL, label: t('talk.all'), conversations: [] as string[] }, ...filters]
  return (
    <div role="tablist" aria-label={t('talk.list')} className="flex shrink-0 flex-wrap gap-1 px-3 pb-2">
      {all.map((one) => (
        <button key={one.key} role="tab" aria-selected={view.filter === one.key} onClick={() => onView({ filter: one.key })} className={cn('h-7 shrink-0 rounded-full px-2.5 text-sm transition-colors', view.filter === one.key ? 'bg-primary text-primary-fg' : 'bg-inset text-fg2 hover:bg-hover')}>
          {one.label}
          {one.key === 'you' && one.conversations.length > 0 && <span className="ml-1 tabular-nums opacity-70">{one.conversations.length}</span>}
        </button>
      ))}
    </div>
  )
}

function Archived({ count, on, onChange }: { count: number; on: boolean; onChange: (on: boolean) => void }) {
  const t = useT()
  if (count === 0 && !on) return null
  return (
    <button aria-pressed={on} onClick={() => onChange(!on)} className={cn('mx-2 mb-2 flex h-9 shrink-0 items-center gap-2.5 rounded-control px-2.5 text-sm transition-colors hover:bg-hover', on ? 'bg-active text-fg' : 'text-muted')}>
      <Icon name={on ? 'left' : 'archive'} size={15} />
      <span className="flex-1 text-left">{t('talk.archived')}</span>
      <span className="tabular-nums text-faint">{count}</span>
    </button>
  )
}

export function List({ active, onOpen, onNew, onPalette, className }: { active: string | null; onOpen: (conversation: Conversation) => void; onNew: () => void; onPalette: () => void; className?: string }) {
  const t = useT()
  const inbox = useStore((s) => s.inbox)
  const items = useStore((s) => s.items)
  const [view, setView] = useState<View>({ filter: ALL, query: '', archived: false })
  const patch = (next: Partial<View>) => setView((now) => ({ ...now, ...next }))
  const rows = inbox ? shown(inbox, view) : []
  const archived = inbox?.conversations.filter((one) => one.archived).length ?? 0
  return (
    <nav aria-label={t('talk.list')} className={cn('flex h-full min-h-0 flex-col', className)}>
      <Head onPalette={onPalette} />
      <div className="flex shrink-0 gap-2 px-3 pb-2.5">
        <Input type="search" value={view.query} onChange={(e) => patch({ query: e.target.value })} placeholder={t('talk.search')} aria-label={t('talk.search')} leading={<Icon name="search" size={15} />} className="h-9 min-w-0 flex-1 px-2.5 [&_input]:text-sm" />
        <Tooltip content={t('talk.create')} side="bottom">
          <span><Button size="sm" variant="primary" aria-label={t('talk.create')} onClick={onNew} className="size-9 !p-0"><Icon name="plus" size={18} /></Button></span>
        </Tooltip>
      </div>
      <Filters view={view} onView={patch} />
      <div className="scrollbar-thin min-h-0 flex-1 overflow-y-auto px-2 pb-2">
        {!inbox && <ListSkeleton />}
        <ul>
          {rows.map((one) => (
            <li key={one.id}>
              <Row conversation={one} items={items} active={active === one.id} onOpen={onOpen} />
            </li>
          ))}
        </ul>
        {inbox && rows.length === 0 && <p className="px-2.5 py-3 text-base text-faint">{t('talk.empty')}</p>}
      </div>
      <Archived count={archived} on={view.archived} onChange={(on) => patch({ archived: on })} />
    </nav>
  )
}

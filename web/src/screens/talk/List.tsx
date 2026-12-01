import { motion } from 'framer-motion'
import { useMemo, useState, type ReactNode } from 'react'
import { useNavigate } from 'react-router-dom'
import type { Conversation, InboxSection } from '@/api/contract'
import { useStore } from '@/api/store'
import { ConnectionIndicator } from '@/app/connection'
import { hotkeyLabel } from '@/app/escape'
import { useLanguage, useT } from '@/i18n'
import { plugins } from '@/plugins/registry'
import { screenPath } from '@/plugins/host'
import { Button } from '@/ui/button'
import { cn } from '@/ui/cn'
import { ListSkeleton } from '@/ui/display'
import { StatusIcon, type StatusGlyph } from '@/ui/domain'
import { Input } from '@/ui/form'
import { Icon, isIconName, NamedIcon, type IconName } from '@/ui/icon'
import { Collapse, tween } from '@/ui/motion'
import { Tooltip } from '@/ui/overlay'
import { closedSections, grouped, keepClosed, ofGroup, type View } from './inbox'
import { Row } from './Row'
import { GroupPick } from './GroupPick'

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
      <GroupPick onHome={() => navigate('/')} />
      <ConnectionIndicator />
      <HeadButton label={t('app.paletteOpen', { keys: hotkeyLabel('k') })} icon="search" onClick={onPalette} />
      {plugins().screens.map((one) => <HeadButton key={one.id} label={one.label(language)} icon={isIconName(one.icon) ? one.icon : 'apps'} onClick={() => navigate(screenPath(one.id))} />)}
      <HeadButton label={t('app.settings')} icon="settings" onClick={() => navigate('/settings/connections')} />
    </div>
  )
}

const GLYPHS: StatusGlyph[] = ['todo', 'in_progress', 'in_review', 'done']

function SectionGlyph({ glyph }: { glyph: string }) {
  const status = GLYPHS.find((one) => one === glyph)
  return status ? <StatusIcon status={status} size={15} /> : <NamedIcon name={glyph} size={15} className="text-muted" />
}

function Section({ section, count, open, onToggle, children }: { section: InboxSection; count: number; open: boolean; onToggle: () => void; children: ReactNode }) {
  return (
    <section aria-label={section.label} className="mb-3">
      <button aria-expanded={open} onClick={onToggle} className="sticky top-0 z-10 mb-1 flex h-8 w-full items-center gap-2 bg-bg px-2.5 text-sm font-medium text-fg">
        <SectionGlyph glyph={section.glyph} />
        {section.label}
        <span className="font-normal tabular-nums text-muted">{count}</span>
        <motion.span initial={false} animate={{ rotate: open ? 0 : -90 }} transition={tween} className="ml-auto flex text-faint"><Icon name="down" size={14} /></motion.span>
      </button>
      <Collapse open={open}>{children}</Collapse>
    </section>
  )
}

function useClosed(): [string[], (key: string) => void] {
  const [closed, setClosed] = useState(closedSections)
  const toggle = (key: string) => {
    const next = closed.includes(key) ? closed.filter((one) => one !== key) : [...closed, key]
    setClosed(next)
    keepClosed(next)
  }
  return [closed, toggle]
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
  const whole = useStore((s) => s.inbox)
  const inGroup = useStore((s) => s.inGroup)
  const ownGroups = useStore((s) => s.ownGroups)
  const inbox = useMemo(() => whole && ofGroup(whole, inGroup, ownGroups), [whole, inGroup, ownGroups])
  const items = useStore((s) => s.items)
  const [view, setView] = useState<View>({ query: '', archived: false })
  const patch = (next: Partial<View>) => setView((now) => ({ ...now, ...next }))
  const groups = inbox ? grouped(inbox, view) : []
  const [closed, toggle] = useClosed()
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
      <div className="scrollbar-thin min-h-0 flex-1 overflow-y-auto px-2 pb-2">
        {!inbox && <ListSkeleton />}
        {groups.map(({ section, rows }) => {
          const list = <ul>{rows.map((one) => <li key={one.id}><Row conversation={one} items={items} active={active === one.id} onOpen={onOpen} /></li>)}</ul>
          if (!section) return <div key="pinned" className="mb-3">{list}</div>
          return <Section key={section.key} section={section} count={rows.length} open={!!view.query.trim() || !closed.includes(section.key)} onToggle={() => toggle(section.key)}>{list}</Section>
        })}
        {inbox && groups.length === 0 && <p className="px-2.5 py-3 text-base text-faint">{t('talk.empty')}</p>}
      </div>
      <Archived count={archived} on={view.archived} onChange={(on) => patch({ archived: on })} />
    </nav>
  )
}

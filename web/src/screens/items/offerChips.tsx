import type { ReactNode } from 'react'
import type { ComposerImport } from '@/chat/Composer'
import { IconButton } from '@/ui/button'
import { CHIP } from '@/ui/chipPicker'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { Popover } from '@/ui/overlay'
import { type Offer, PickIcon } from './picks'

export const SETTLE_MS = 300

export function InlinePick({ open, onOpenChange, trigger, children }: { open: boolean; onOpenChange: (open: boolean) => void; trigger: ReactNode; children: ReactNode }) {
  return (
    <Popover open={open} onOpenChange={onOpenChange} side="bottom" align="start" className="w-[360px] max-w-[calc(100vw-24px)]" trigger={trigger}>
      {children}
    </Popover>
  )
}

export function OfferChip({ offer, names, described, removeLabel, open, onOpenChange, onClear, children }: { offer: Offer; names: string[]; described: string; removeLabel: string; open: boolean; onOpenChange: (open: boolean) => void; onClear: () => void; children: ReactNode }) {
  const label = names.length > 1 ? `${names[0]} +${names.length - 1}` : names[0] ?? offer.spec.label
  const trigger = (
    <button aria-label={names.length ? described : offer.spec.label} title={names.join(', ') || undefined} className="flex min-w-0 items-center gap-1.5 outline-none">
      <PickIcon offer={offer} size={14} className="shrink-0 text-muted" />
      <span className="truncate">{label}</span>
    </button>
  )
  return (
    <span className={cn(CHIP, 'max-w-[220px] gap-1', names.length > 0 && 'pr-1')}>
      <InlinePick open={open} onOpenChange={onOpenChange} trigger={trigger}>{children}</InlinePick>
      {names.length > 0 && <IconButton tooltip={removeLabel} size="sm" onClick={onClear}><Icon name="close" size={13} /></IconButton>}
    </span>
  )
}

export function importsOf(offers: Offer[], hidden: Set<string>, onPick: (offer: Offer) => void): ComposerImport[] {
  return offers
    .filter((o) => !hidden.has(o.spec.key))
    .map((o) => ({ key: o.id, label: o.spec.label, icon: <PickIcon offer={o} size={16} />, onSelect: () => onPick(o) }))
}

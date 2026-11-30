import { type ReactNode, useMemo, useState } from 'react'
import type { Application, Item, NewSource } from '@/api/contract'
import { useStore } from '@/api/store'
import type { ComposerImport } from '@/chat/Composer'
import { useT } from '@/i18n'
import { IconButton } from '@/ui/button'
import { CHIP } from '@/ui/chipPicker'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { placesOf } from '../items/NewItem'
import { importsOf, InlinePick, SETTLE_MS } from '../items/offerChips'
import { type Chosen, type Offer, offersOf, PickerCard, PickerSearch, PickIcon, PickPanel, sourcesOf } from '../items/picks'

export type LibraryRef = { kind: 'source'; label: string; source: NewSource } | { kind: 'item'; label: string; id: string }

const ITEM = 'item'
const SHOWN = 30

export const refKey = (ref: LibraryRef) => (ref.kind === 'item' ? `item:${ref.id}` : `${ref.source.kind}:${ref.source.connection ?? ''}:${ref.source.subject}`)

function everywhere(applications: Application[]): Application | null {
  const [first] = applications
  return first ? { ...first, bindings: {}, repositories: applications.flatMap((application) => application.repositories) } : null
}

export function matchingItems(items: Item[], query: string): Item[] {
  const wanted = query.trim().toLowerCase()
  return items.filter((item) => item.title.toLowerCase().includes(wanted)).slice(0, SHOWN)
}

function ItemPanel({ onPick, onClose }: { onPick: (item: Item) => void; onClose: () => void }) {
  const t = useT()
  const items = useStore((s) => s.items)
  const [query, setQuery] = useState('')
  const shown = matchingItems(items, query)
  return (
    <PickerCard label={t('settings.lib_refItem')}>
      <PickerSearch value={query} onChange={setQuery} onClose={onClose} placeholder={t('settings.lib_search')} />
      <ul className="mt-1 max-h-[300px] overflow-y-auto">
        {shown.map((item) => (
          <li key={item.id}>
            <button type="button" onClick={() => onPick(item)} className="flex h-10 w-full items-center gap-3 rounded-control px-2.5 text-left transition-colors hover:bg-hover">
              <Icon name="file" size={15} className="shrink-0 text-muted" />
              <span className="min-w-0 flex-1 truncate text-base text-fg">{item.title}</span>
            </button>
          </li>
        ))}
        {shown.length === 0 && <li className="px-2.5 py-3 text-base text-faint">{t('settings.lib_refNone')}</li>}
      </ul>
    </PickerCard>
  )
}

function Picking({ icon, label, onClose, children }: { icon: ReactNode; label: string; onClose: () => void; children: ReactNode }) {
  const [opened] = useState(() => Date.now())
  return (
    <span className={CHIP}>
      <InlinePick
        open
        onOpenChange={(open) => !open && Date.now() - opened > SETTLE_MS && onClose()}
        trigger={<button type="button" className="flex min-w-0 items-center gap-1.5 outline-none">{icon}<span className="truncate">{label}</span></button>}
      >
        {children}
      </InlinePick>
    </span>
  )
}

export function RefChips({ refs, onRemove }: { refs: LibraryRef[]; onRemove?: (ref: LibraryRef) => void }) {
  const t = useT()
  return (
    <>
      {refs.map((ref) => (
        <span key={refKey(ref)} title={ref.label} className={cn(CHIP, 'max-w-[220px] gap-1', onRemove && 'pr-1')}>
          <Icon name={ref.kind === 'item' ? 'file' : 'link'} size={13} className="shrink-0 text-muted" />
          <span className="truncate">{ref.label}</span>
          {onRemove && <IconButton tooltip={t('items.removePick', { subject: ref.label })} size="sm" onClick={() => onRemove(ref)}><Icon name="close" size={13} /></IconButton>}
        </span>
      ))}
    </>
  )
}

export function useRefs(): { refs: LibraryRef[]; clear: () => void; imports: ComposerImport[]; leading: ReactNode } {
  const t = useT()
  const connections = useStore((s) => s.connections)
  const applications = useStore((s) => s.applications)
  const offers = useMemo(() => offersOf(connections).filter((offer) => offer.spec.becomes !== 'base'), [connections])
  const application = useMemo(() => everywhere(applications ?? []), [applications])
  const places = useMemo(() => placesOf(application), [application])
  const [refs, setRefs] = useState<LibraryRef[]>([])
  const [picking, setPicking] = useState<Offer | typeof ITEM | null>(null)
  const add = (ref: LibraryRef) => {
    setRefs((had) => [...had.filter((one) => refKey(one) !== refKey(ref)), ref])
    setPicking(null)
  }
  const pick = (chosen: Chosen) => sourcesOf([chosen]).forEach((source) => add({ kind: 'source', label: [chosen.row.key, chosen.row.title].filter((text, at, all) => text && all.indexOf(text) === at).join(' '), source }))
  const close = () => setPicking(null)
  const within = (offer: Offer) => (offer.spec.scope === 'repository' ? application : null)
  const imports: ComposerImport[] = [
    { key: ITEM, label: t('settings.lib_refItem'), icon: <Icon name="file" size={16} />, onSelect: () => setPicking(ITEM) },
    ...importsOf(offers, new Set(), setPicking),
  ]
  const leading = (
    <>
      <RefChips refs={refs} onRemove={(ref) => setRefs((had) => had.filter((one) => refKey(one) !== refKey(ref)))} />
      {picking === ITEM && (
        <Picking icon={<Icon name="file" size={13} />} label={t('settings.lib_refItem')} onClose={close}>
          <ItemPanel onPick={(item) => add({ kind: 'item', label: item.title, id: item.id })} onClose={close} />
        </Picking>
      )}
      {picking && picking !== ITEM && (
        <Picking icon={<PickIcon offer={picking} size={13} />} label={picking.spec.label} onClose={close}>
          <PickPanel offer={picking} application={within(picking)} places={places} bases={{}} onPick={pick} onBases={() => undefined} onClose={close} />
        </Picking>
      )}
    </>
  )
  return { refs, clear: () => setRefs([]), imports, leading }
}

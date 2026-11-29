import { motion } from 'framer-motion'
import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { api } from '@/api'
import type { Application, Connection, Connections, NewSource, PickRow, PickSpec, PickTyped, Provider } from '@/api/contract'
import { errorText } from '@/api/store'
import { useT } from '@/i18n'
import { IconButton } from '@/ui/button'
import { ProviderLogo } from '@/ui/domain'
import { Input, SearchInput } from '@/ui/form'
import { cn } from '@/ui/cn'
import { Icon, isIconName } from '@/ui/icon'
import { tween } from '@/ui/motion'

export interface Offer {
  id: string
  spec: PickSpec
  provider: Provider
  connections: Connection[]
}

export interface Target {
  connection: string
  bound: string
  place: string | null
  name: string
}

export interface Chosen {
  offer: Offer
  connection: string | null
  row: PickRow
}

export interface Place {
  id: string
  name: string
}

export function offersOf(connections: Connections | null): Offer[] {
  const found: Offer[] = []
  for (const connection of connections?.connections ?? []) {
    const provider = connections?.providers.find((p) => p.key === connection.provider)
    for (const spec of provider?.picks ?? []) {
      if (!provider || !connection.capabilities.includes(spec.capability)) continue
      const id = `${provider.key}:${spec.key}`
      const had = found.find((o) => o.id === id)
      if (had) had.connections.push(connection)
      else found.push({ id, spec, provider, connections: [connection] })
    }
  }
  return found
}

export function targetsOf(offer: Offer, application: Application | null): Target[] {
  const ids = offer.connections.map((c) => c.id)
  const capability = offer.spec.capability
  if (offer.spec.scope === 'repository') {
    return (application?.repositories ?? []).flatMap((r) => {
      const bound = r.bindings?.[capability]
      return bound && ids.includes(bound.connection) ? [{ connection: bound.connection, bound: bound.value, place: r.id, name: bound.value }] : []
    })
  }
  const bound = application?.bindings?.[capability]
  if (bound && ids.includes(bound.connection)) {
    const values = [bound.value, ...(bound.more ?? []).map((m) => m.value)].filter((v, i, all) => v && all.indexOf(v) === i)
    return values.map((value) => ({ connection: bound.connection, bound: value, place: null, name: value }))
  }
  return offer.connections.map((c) => ({ connection: c.id, bound: '', place: null, name: c.label }))
}

export function typedSubject(typed: PickTyped[], text: string, targets: Target[]): string | null {
  const trimmed = text.trim()
  if (!trimmed) return null
  const bound = targets.length === 1 ? targets[0].bound : null
  for (const rule of typed) {
    let found: RegExpExecArray | null
    try {
      found = new RegExp(rule.pattern).exec(trimmed)
    } catch {
      continue
    }
    if (!found) continue
    if (rule.subject.includes('{bound}') && !bound) continue
    const groups = found
    return rule.subject.replace(/\{(\d+|bound)\}/g, (_, name: string) => (name === 'bound' ? bound ?? '' : groups[Number(name)] ?? ''))
  }
  return null
}

export function matchesRow(row: PickRow, q: string): boolean {
  const wanted = q.trim().toLowerCase()
  return !wanted || [row.key, row.title, row.detail].some((field) => field.toLowerCase().includes(wanted))
}

export function sourcesOf(chosen: Chosen[]): NewSource[] {
  return chosen.flatMap((c) => (c.offer.spec.becomes === 'base' ? [] : [{ kind: c.offer.spec.becomes.source, connection: c.connection, subject: c.row.key }]))
}

export function PickIcon({ offer, size = 15, className }: { offer: Offer; size?: number; className?: string }) {
  const icon = offer.spec.icon
  if (icon && isIconName(icon)) return <Icon name={icon} size={size} className={className} />
  return <ProviderLogo logo={offer.provider.logo} name={offer.provider.name} size={size} />
}

export function PickerCard({ label, children }: { label: string; children: ReactNode }) {
  return (
    <motion.div role="dialog" aria-label={label} initial={{ opacity: 0, y: 4 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: 4 }} transition={tween} className="rounded-card bg-surface p-1.5 shadow-pop">
      {children}
    </motion.div>
  )
}

function PickerSearch({ value, onChange, placeholder, onClose }: { value: string; onChange: (q: string) => void; placeholder: string; onClose: () => void }) {
  const t = useT()
  return (
    <div className="flex items-center gap-1 p-1">
      <div className="min-w-0 flex-1">
        <SearchInput autoFocus value={value} onChange={(e) => onChange(e.target.value)} onKeyDown={(e) => e.key === 'Escape' && onClose()} placeholder={placeholder} />
      </div>
      <IconButton tooltip={t('items.close')} size="sm" onClick={onClose}><Icon name="close" size={15} /></IconButton>
    </div>
  )
}

interface Listed {
  rows: PickRow[][]
  error: string | null
  loading: boolean
}

function useRows(offer: Offer, targets: Target[], q: string): Listed {
  const [state, setState] = useState<Listed>({ rows: [], error: null, loading: true })
  const query = offer.spec.searches ? q : ''
  useEffect(() => {
    let alive = true
    setState((had) => ({ ...had, loading: true }))
    const timer = setTimeout(() => {
      Promise.all(targets.map((target) => api().call(target.connection, 'pick', { pick: offer.spec.key, query, bound: target.bound })))
        .then((rows) => alive && setState({ rows, error: null, loading: false }))
        .catch((e: unknown) => alive && setState({ rows: [], error: errorText(e), loading: false }))
    }, offer.spec.searches ? 150 : 0)
    return () => {
      alive = false
      clearTimeout(timer)
    }
  }, [offer, targets, query])
  return state
}

function RowButton({ offer, row, chosen, onClick }: { offer: Offer; row: PickRow; chosen: boolean; onClick: () => void }) {
  const t = useT()
  return (
    <button onClick={onClick} className="flex h-10 w-full items-center gap-3 rounded-control px-2.5 text-left transition-colors hover:bg-hover">
      <PickIcon offer={offer} className={cn('shrink-0', row.muted ? 'text-faint' : 'text-muted')} />
      {row.key !== row.title && <span className="max-w-[160px] shrink-0 truncate whitespace-nowrap text-base tabular-nums text-fg2">{row.key}</span>}
      <span className="min-w-0 flex-1 truncate text-base text-fg">{row.title || row.key}</span>
      {row.detail && <span className="hidden max-w-[140px] shrink-0 truncate text-sm text-muted sm:block">{row.detail}</span>}
      {row.badge && offer.spec.badge && <span className="shrink-0 whitespace-nowrap rounded-full bg-hover px-2 py-0.5 text-xs text-fg2">{offer.spec.badge}</span>}
      {row.default && <span className="shrink-0 whitespace-nowrap text-xs text-faint">{t('items.defaultBase')}</span>}
      {chosen && <Icon name="check" size={15} className="shrink-0 text-fg" />}
    </button>
  )
}

export interface PanelProps {
  offer: Offer
  application: Application | null
  places: Place[]
  bases: Record<string, string>
  onPick: (chosen: Chosen) => void
  onBases: (next: Record<string, string>) => void
  onClose: () => void
}

export function PickPanel({ offer, application, places, bases, onPick, onBases, onClose }: PanelProps) {
  const [q, setQ] = useState('')
  const t = useT()
  const targets = useMemo(() => targetsOf(offer, application), [offer, application])
  const { rows, error, loading } = useRows(offer, targets, q)
  const base = offer.spec.becomes === 'base'
  const loose = base ? places.filter((p) => !targets.some((target) => target.place === p.id)) : []
  const shown = rows.map((list) => list.filter((row) => offer.spec.searches || matchesRow(row, q)))
  const typed = typedSubject(offer.spec.typed, q, targets)
  const manual = typed && !shown.flat().some((row) => row.key === typed) ? typed : null
  const fallback = targets[0]?.connection ?? (offer.connections.length === 1 ? offer.connections[0].id : null)
  const choose = (target: Target, row: PickRow) => {
    if (!base) return onPick({ offer, connection: target.connection, row })
    onBases({ ...bases, [target.place ?? '']: row.key })
    if (targets.length + loose.length === 1) onClose()
  }
  const empty = error ?? (loading ? t('items.loadingPicks') : targets.length === 0 ? t('items.nothingLinked') : offer.spec.empty ?? t('items.nothingFound'))
  return (
    <PickerCard label={offer.spec.label}>
      <PickerSearch value={q} onChange={setQ} onClose={onClose} placeholder={offer.spec.placeholder ?? offer.spec.label} />
      <div className="mt-1 max-h-[300px] space-y-1 overflow-y-auto">
        {targets.map((target, at) => (
          <ul key={`${target.connection}:${target.bound}:${target.place ?? ''}`} aria-label={target.name}>
            {targets.length > 1 && <li className="truncate px-2.5 pt-1.5 text-xs text-muted">{target.name}</li>}
            {(shown[at] ?? []).map((row) => (
              <li key={row.key}><RowButton offer={offer} row={row} chosen={base && (bases[target.place ?? ''] || (row.default ? row.key : '')) === row.key} onClick={() => choose(target, row)} /></li>
            ))}
          </ul>
        ))}
        {manual && (
          <button onClick={() => onPick({ offer, connection: fallback, row: { key: manual, title: '', detail: '', badge: false, default: false, muted: false } })} className="flex h-10 w-full items-center gap-3 rounded-control px-2.5 text-left transition-colors hover:bg-hover">
            <Icon name="link" size={15} className="text-muted" />
            <span className="min-w-0 flex-1 truncate text-base text-fg">{t('items.useSubject', { subject: manual })}</span>
          </button>
        )}
        {loose.map((p) => (
          <div key={p.id} className="p-1"><Input aria-label={t('items.baseBranchOf', { name: p.name })} value={bases[p.id] ?? ''} onChange={(e) => onBases({ ...bases, [p.id]: e.target.value })} onKeyDown={(e) => e.key === 'Enter' && onClose()} placeholder={t('items.repositoryDefault')} /></div>
        ))}
        {shown.flat().length === 0 && !manual && loose.length === 0 && <p className="px-2.5 py-3 text-base text-faint">{empty}</p>}
      </div>
    </PickerCard>
  )
}

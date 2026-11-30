import { useEffect, useRef, useState } from 'react'
import { api } from '@/api'
import type { AuditFacets, AuditQuery, AuditRecord, AuditVerified } from '@/api/settingsContract'
import { errorText, useLoad } from '@/api/store'
import { useLocale, useT } from '@/i18n'
import { Button } from '@/ui/button'
import { Badge, EmptyState, ListSkeleton } from '@/ui/display'
import { Input, Select } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { pageTitleClass } from '@/ui/layout'
import { cn } from '@/ui/cn'

const ALL = '*'
const PAGE = 50
const DAY = 86_400_000

export interface AuditFilters {
  agent: string
  person: string
  action: string
  from: string
  to: string
}

const NONE: AuditFilters = { agent: ALL, person: ALL, action: ALL, from: '', to: '' }

function chosen(value: string): string | undefined {
  return value === ALL ? undefined : value
}

function moment(day: string, after = 0): number | undefined {
  if (!day) return undefined
  const at = new Date(`${day}T00:00:00`).getTime()
  return Number.isNaN(at) ? undefined : at + after
}

export function queryOf(filters: AuditFilters): AuditQuery {
  return {
    agent: chosen(filters.agent),
    person: chosen(filters.person),
    action: chosen(filters.action),
    from: moment(filters.from),
    to: moment(filters.to, DAY),
  }
}

function download(text: string) {
  const url = URL.createObjectURL(new Blob([text], { type: 'application/x-ndjson' }))
  const link = document.createElement('a')
  link.href = url
  link.download = `audit-${new Date().toISOString().slice(0, 10)}.jsonl`
  link.click()
  URL.revokeObjectURL(url)
}

function Verified({ verified }: { verified: AuditVerified | null }) {
  const t = useT()
  if (!verified) return null
  if (verified.broken !== null) return <Badge tone="danger" icon={<Icon name="alert" size={12} />}>{t('settings.audit_broken', { seq: verified.broken })}</Badge>
  return <Badge tone="success" icon={<Icon name="shield" size={12} />}>{t('settings.audit_intact', { n: verified.checked })}</Badge>
}

function outcomeTone(outcome: string | null): 'danger' | 'success' | 'neutral' {
  if (outcome === 'denied' || outcome === 'failure') return 'danger'
  return outcome === 'success' || outcome === 'allowed' ? 'success' : 'neutral'
}

const COLUMNS = 'grid grid-cols-[3.25rem_minmax(0,1fr)_auto] items-center gap-x-3 px-3 sm:grid-cols-[3.25rem_minmax(0,1fr)_minmax(0,7rem)_minmax(0,9rem)_5.5rem]'

function dayKey(at: number): string {
  const date = new Date(at)
  return `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`
}

function useDayLabel() {
  const t = useT()
  const locale = useLocale()
  return (at: number) => {
    const today = Date.now()
    if (dayKey(at) === dayKey(today)) return t('settings.audit_today')
    if (dayKey(at) === dayKey(today - DAY)) return t('settings.audit_yesterday')
    const sameYear = new Date(at).getFullYear() === new Date(today).getFullYear()
    return new Date(at).toLocaleDateString(locale, { weekday: 'short', day: 'numeric', month: 'short', year: sameYear ? undefined : 'numeric' })
  }
}

function Cell({ value, className }: { value: string | null; className?: string }) {
  if (!value) return <span className={cn('text-sm text-faint', className)}>—</span>
  return <span title={value} className={cn('min-w-0 truncate text-sm text-fg2', className)}>{value}</span>
}

function Row({ record }: { record: AuditRecord }) {
  const t = useT()
  const locale = useLocale()
  const [open, setOpen] = useState(false)
  const at = new Date(record.at)
  const time = at.toLocaleTimeString(locale, { hour: '2-digit', minute: '2-digit' })
  const full = at.toLocaleString(locale, { dateStyle: 'full', timeStyle: 'medium' })
  const who = [record.actor, record.subject].filter(Boolean).join(' · ')
  return (
    <li className="border-t border-line first:border-t-0">
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className={cn(COLUMNS, 'min-h-10 w-full gap-y-0.5 py-1.5 text-left transition-colors hover:bg-inset/60')}>
        <time dateTime={at.toISOString()} title={full} className="text-sm tabular-nums text-muted">{time}</time>
        <span title={record.action} className="min-w-0 truncate font-mono text-sm text-fg">{record.action}</span>
        <Cell value={record.actor} className="hidden sm:block" />
        <Cell value={record.subject} className="hidden sm:block" />
        <span className="flex justify-end">{record.outcome && <Badge tone={outcomeTone(record.outcome)}>{record.outcome}</Badge>}</span>
        {who && <span title={who} className="col-span-2 col-start-2 min-w-0 truncate text-xs text-muted sm:hidden">{who}</span>}
      </button>
      {open && (
        <div className="space-y-2 bg-inset/40 px-3 py-2.5 sm:pl-[4.75rem]">
          {record.policy && <p className="text-sm text-muted">{t('settings.audit_policy')}: <span className="font-mono text-fg2">{record.policy}</span></p>}
          {record.application && <p className="text-sm text-muted">{t('settings.audit_application')}: <span className="font-mono text-fg2">{record.application}</span></p>}
          <pre className="overflow-x-auto whitespace-pre-wrap break-all font-mono text-xs text-fg2">{JSON.stringify(record.detail, null, 2)}</pre>
          <p className="break-all font-mono text-xs text-faint">#{record.seq} · {t('settings.audit_hash')} {record.hash}</p>
        </div>
      )}
    </li>
  )
}

function Table({ records }: { records: AuditRecord[] }) {
  const t = useT()
  const dayLabel = useDayLabel()
  const days: { key: string; label: string; records: AuditRecord[] }[] = []
  for (const record of records) {
    const key = dayKey(record.at)
    const last = days[days.length - 1]
    if (last?.key === key) last.records.push(record)
    else days.push({ key, label: dayLabel(record.at), records: [record] })
  }
  return (
    <div className="overflow-hidden rounded-card bg-surface shadow-card">
      <div className={cn(COLUMNS, 'hidden border-b border-line py-2 text-xs text-muted sm:grid')}>
        <span>{t('settings.audit_time')}</span>
        <span>{t('settings.audit_action')}</span>
        <span>{t('settings.audit_agent')}</span>
        <span>{t('settings.audit_person')}</span>
        <span className="text-right">{t('settings.audit_outcome')}</span>
      </div>
      {days.map((day) => (
        <section key={day.key}>
          <h2 className="border-b border-line bg-inset/50 px-3 py-1.5 text-xs font-medium text-muted first-letter:uppercase">{day.label}</h2>
          <ul>{day.records.map((record) => <Row key={record.seq} record={record} />)}</ul>
        </section>
      ))}
    </div>
  )
}

function options(values: string[] | undefined, all: string) {
  return [{ value: ALL, label: all }, ...(values ?? []).map((value) => ({ value, label: value }))]
}

function Filters({ filters, facets, onChange }: { filters: AuditFilters; facets: AuditFacets | null; onChange: (next: AuditFilters) => void }) {
  const t = useT()
  const set = (next: Partial<AuditFilters>) => onChange({ ...filters, ...next })
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Select size="sm" label={t('settings.audit_agent')} value={filters.agent} options={options(facets?.actors, t('settings.audit_anyAgent'))} onValueChange={(agent) => set({ agent })} />
      <Select size="sm" label={t('settings.audit_person')} value={filters.person} options={options(facets?.subjects, t('settings.audit_anyPerson'))} onValueChange={(person) => set({ person })} />
      <Select size="sm" label={t('settings.audit_action')} value={filters.action} options={options(facets?.actions, t('settings.audit_anyAction'))} onValueChange={(action) => set({ action })} />
      <Input type="date" aria-label={t('settings.audit_from')} className="h-8 w-[9.5rem] text-sm" value={filters.from} onChange={(e) => set({ from: e.target.value })} />
      <Input type="date" aria-label={t('settings.audit_to')} className="h-8 w-[9.5rem] text-sm" value={filters.to} onChange={(e) => set({ to: e.target.value })} />
    </div>
  )
}

export function AuditView() {
  const t = useT()
  const [filters, setFilters] = useState<AuditFilters>(NONE)
  const [records, setRecords] = useState<AuditRecord[] | null>(null)
  const [next, setNext] = useState<number | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const failed = (err: unknown) => setError(errorText(err))
  const facets = useLoad(() => api().auditFacets(), [])
  const verified = useLoad(() => api().auditVerify(), [])
  const query = queryOf(filters)
  const key = JSON.stringify(query)
  const latest = useRef(key)
  latest.current = key
  useEffect(() => {
    let alive = true
    setRecords(null)
    setNext(null)
    setError(null)
    api().audit({ ...query, limit: PAGE }).then((page) => {
      if (!alive) return
      setRecords(page.records)
      setNext(page.next)
    }).catch((err: unknown) => {
      if (!alive) return
      setRecords([])
      failed(err)
    })
    return () => {
      alive = false
    }
  }, [key])
  const more = () => {
    if (next === null) return
    setBusy(true)
    api().audit({ ...query, limit: PAGE, before: next }).then((page) => {
      if (latest.current !== key) return
      setRecords((known) => [...(known ?? []), ...page.records])
      setNext(page.next)
    }).catch(failed).finally(() => setBusy(false))
  }
  const exported = () => {
    setBusy(true)
    api().auditExport(query).then(download).catch(failed).finally(() => setBusy(false))
  }
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div className="flex flex-wrap items-center gap-3">
          <h1 className={pageTitleClass}>{t('settings.audit_title')}</h1>
          <Verified verified={verified.data} />
        </div>
        <Button size="sm" icon={<Icon name="download" size={14} />} loading={busy} onClick={exported}>{t('settings.audit_export')}</Button>
      </div>
      <Filters filters={filters} facets={facets.data} onChange={setFilters} />
      {records === null && <ListSkeleton />}
      {error && <p role="alert" className="text-sm text-danger-fg">{error}</p>}
      {!error && records?.length === 0 && <EmptyState size="inline" icon={<Icon name="history" size={20} />} title={t('settings.audit_empty')} />}
      {records && records.length > 0 && <Table records={records} />}
      {next !== null && <Button size="sm" variant="ghost" loading={busy} onClick={more}>{t('settings.audit_more')}</Button>}
    </div>
  )
}

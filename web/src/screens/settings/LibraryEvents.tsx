import { useEffect, useState } from 'react'
import { api } from '@/api'
import type { EventCatalog, LibraryTrigger } from '@/api/contract'
import { useStore } from '@/api/store'
import { formatDate, useLanguage, useLocale, useT, type Language, type T } from '@/i18n'
import { whenOf, zoneName } from '@/i18n/when'
import { cn } from '@/ui/cn'
import { LogoTile } from '@/ui/domain'
import { Icon } from '@/ui/icon'

export const SCHEDULE = 'schedule'

export interface TriggerRow {
  key: string
  title: string
  detail: string
  connector: string | null
  timed: boolean
  code: boolean
  line: number | null
}

type Told = { t: T; language: Language; locale: string }

function scheduleRow(trigger: LibraryTrigger, { t, language, locale }: Told): Omit<TriggerRow, 'key'> {
  const said = trigger.cron ? whenOf(trigger.cron, trigger.businessDays === true, language, locale) : null
  const when = said?.text ?? trigger.cron ?? ''
  const until = trigger.until ? t('settings.when_until', { day: formatDate(`${trigger.until}T12:00:00`, { day: 'numeric', month: 'short', year: 'numeric' }, locale) }) : ''
  const business = trigger.businessDays && !said?.business ? t('settings.when_business_only') : ''
  const detail = [trigger.title ? when : '', business, zoneName(trigger.zone, locale), until].filter(Boolean).join(' · ')
  return { title: trigger.title || when || t('settings.when_computed'), detail, connector: null, timed: true, code: !trigger.title && !said && when !== '', line: trigger.line }
}

export function rowsOf(declared: LibraryTrigger[], catalog: EventCatalog | null, told: Told): TriggerRow[] {
  const rows = declared.map((trigger, at): TriggerRow => {
    const key = `${at}:${trigger.name}`
    if (trigger.name === SCHEDULE) return { key, ...scheduleRow(trigger, told) }
    for (const connector of catalog?.connectors ?? []) {
      const event = connector.events.find((one) => one.name === trigger.name || one.aliases?.includes(trigger.name))
      if (event) return { key, title: event.label, detail: connector.name, connector: connector.connector, timed: false, code: false, line: trigger.line }
    }
    return { key, title: trigger.name, detail: '', connector: null, timed: false, code: true, line: trigger.line }
  })
  return rows.filter((row, at) => rows.findIndex((other) => other.title === row.title && other.detail === row.detail) === at)
}

function useCatalog(wanted: boolean): { catalog: EventCatalog | null; settled: boolean } {
  const [found, setFound] = useState<{ catalog: EventCatalog | null; settled: boolean }>({ catalog: null, settled: false })
  useEffect(() => {
    if (!wanted) return
    let alive = true
    Promise.resolve()
      .then(() => api().events())
      .then((catalog) => alive && setFound({ catalog, settled: true }))
      .catch(() => alive && setFound({ catalog: null, settled: true }))
    return () => {
      alive = false
    }
  }, [wanted])
  return found
}

function Mark({ row }: { row: TriggerRow }) {
  const provider = useStore((s) => s.connections?.providers.find((one) => one.key === row.connector))
  if (provider?.logo) return <LogoTile logo={provider.logo} name={provider.name} size={24} />
  return (
    <span className="flex size-6 shrink-0 items-center justify-center rounded-full bg-surface text-muted shadow-card">
      <Icon name={row.timed ? 'clock' : 'bolt'} size={14} />
    </span>
  )
}

const ROW = 'flex min-h-10 w-full items-center gap-3 rounded-control-sm px-2 py-1.5 text-left'

export function LibraryEvents({ declared, onJump }: { declared: LibraryTrigger[]; onJump?: (line: number) => void }) {
  const t = useT()
  const language = useLanguage()
  const locale = useLocale()
  const { catalog, settled } = useCatalog(declared.some((trigger) => trigger.name !== SCHEDULE))
  if (declared.length === 0) return null
  const known = settled || declared.every((trigger) => trigger.name === SCHEDULE)
  return (
    <section aria-label={t('settings.lib_events')} aria-busy={!known} className="space-y-2">
      <p className="text-sm font-medium text-muted">{t('settings.lib_events')}</p>
      <ul className="-mx-2">
        {rowsOf(declared, catalog, { t, language, locale }).map((row) => {
          const { line } = row
          const body = (
            <>
              <Mark row={row} />
              <span className={cn('min-w-0 flex-1', !known && !row.timed && 'invisible')}>
                <span title={row.title} className={cn('block truncate font-medium text-fg', row.code ? 'font-mono text-sm' : 'text-base')}>{row.title}</span>
                {row.detail && <span title={row.detail} className="block truncate text-xs text-muted">{row.detail}</span>}
              </span>
            </>
          )
          return (
            <li key={row.key}>
              {line !== null && onJump ? <button type="button" onClick={() => onJump(line)} className={cn(ROW, 'transition-colors hover:bg-hover')}>{body}</button> : <div className={ROW}>{body}</div>}
            </li>
          )
        })}
      </ul>
    </section>
  )
}

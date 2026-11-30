import { useEffect, useState } from 'react'
import { api } from '@/api'
import type { EventCatalog } from '@/api/contract'
import { useT } from '@/i18n'

export interface TriggerGroup {
  key: string
  name: string | null
  labels: string[]
}

export function groupsOf(declared: string[], catalog: EventCatalog | null): TriggerGroup[] {
  const left = new Set(declared)
  const groups: TriggerGroup[] = []
  for (const connector of catalog?.connectors ?? []) {
    const labels: string[] = []
    for (const event of connector.events) {
      const names = [event.name, ...(event.aliases ?? [])].filter((name) => declared.includes(name))
      if (names.length === 0) continue
      labels.push(event.label)
      for (const name of names) left.delete(name)
    }
    if (labels.length > 0) groups.push({ key: connector.connector, name: connector.name, labels })
  }
  return left.size > 0 ? [...groups, { key: '', name: null, labels: [...left] }] : groups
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

export function LibraryEvents({ declared }: { declared: string[] }) {
  const t = useT()
  const { catalog, settled } = useCatalog(declared.length > 0)
  if (declared.length === 0 || !settled) return null
  return (
    <div className="space-y-2">
      <p className="text-sm font-medium text-muted">{t('settings.lib_events')}</p>
      {groupsOf(declared, catalog).map((group) => (
        <section key={group.key} aria-label={group.name ?? t('settings.lib_events')} className="space-y-1">
          {group.name && <p className="text-xs font-medium text-fg2">{group.name}</p>}
          <ul className="-mx-2">
            {group.labels.map((label) => <li key={label} className="truncate px-2 py-1 text-sm text-fg">{label}</li>)}
          </ul>
        </section>
      ))}
    </div>
  )
}

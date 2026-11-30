import { useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import type { DirectoryPage } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { Button } from '@/ui/button'
import { ChipPicker, type ChipOption } from '@/ui/chipPicker'
import { cn } from '@/ui/cn'
import { Spinner } from '@/ui/display'
import { Icon } from '@/ui/icon'

const DEBOUNCE_MS = 200
const NEAR_END_PX = 96

interface Entry {
  id: string
}

export type Load<T> = (ask: { q: string; cursor?: string }) => Promise<DirectoryPage<T>>

interface Kept<T> {
  source: string
  items: T[]
  next: string | null
}

export interface Paged<T> {
  items: T[]
  loading: boolean
  failed: boolean
  hasMore: boolean
  more: () => void
  retry: () => void
}

export function useDebounced(value: string, ms = DEBOUNCE_MS): string {
  const [settled, setSettled] = useState(value)
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), value === '' ? 0 : ms)
    return () => clearTimeout(timer)
  }, [value, ms])
  return settled
}

function joined<T extends Entry>(before: readonly T[], page: readonly T[]): T[] {
  const known = new Set(before.map((entry) => entry.id))
  return [...before, ...page.filter((entry) => !known.has(entry.id))]
}

async function upTo<T extends Entry>(load: Load<T>, q: string, count: number, current: () => boolean): Promise<Omit<Kept<T>, 'source'>> {
  let page = await load({ q })
  let items = page.items
  while (current() && page.next && items.length < count) {
    page = await load({ q, cursor: page.next })
    items = joined(items, page.items)
  }
  return { items, next: page.next }
}

export function usePaged<T extends Entry>(source: string, query: string, version: number, load: Load<T>, enabled = true): Paged<T> {
  const [kept, setKept] = useState<Kept<T>>({ source, items: [], next: null })
  const [loading, setLoading] = useState(enabled)
  const [failed, setFailed] = useState(false)
  const [tries, setTries] = useState(0)
  const turn = useRef(0)
  const latest = useRef({ kept, load, loading, q: query })
  latest.current = { ...latest.current, kept, load, loading }
  useEffect(() => {
    if (!enabled) return
    const mine = ++turn.current
    const current = () => mine === turn.current
    const same = latest.current.kept.source === source && latest.current.q === query
    const count = same ? latest.current.kept.items.length : 0
    latest.current.q = query
    setLoading(true)
    upTo(latest.current.load, query, count, current)
      .then((found) => {
        if (!current()) return
        setKept({ source, ...found })
        setFailed(false)
      })
      .catch(() => current() && setFailed(true))
      .finally(() => current() && setLoading(false))
    return () => {
      turn.current += 1
    }
  }, [source, query, version, enabled, tries])
  const more = useCallback(() => {
    const now = latest.current
    if (now.loading || !now.kept.next) return
    const mine = turn.current
    latest.current.loading = true
    setLoading(true)
    now
      .load({ q: now.q, cursor: now.kept.next })
      .then((page) => {
        if (mine !== turn.current) return
        setKept((before) => ({ ...before, items: joined(before.items, page.items), next: page.next }))
        setFailed(false)
      })
      .catch(() => mine === turn.current && setFailed(true))
      .finally(() => mine === turn.current && setLoading(false))
  }, [])
  const retry = useCallback(() => setTries((n) => n + 1), [])
  const items = kept.source === source ? kept.items : []
  return { items, loading, failed, hasMore: kept.source === source && kept.next !== null, more, retry }
}

function moveFocus(e: KeyboardEvent<HTMLElement>) {
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(e.key) || !(e.target instanceof HTMLElement) || !e.target.dataset.row) return
  const rows = [...e.currentTarget.querySelectorAll<HTMLElement>('[data-row]')]
  const at = rows.indexOf(e.target)
  const to = e.key === 'Home' ? 0 : e.key === 'End' ? rows.length - 1 : at + (e.key === 'ArrowDown' ? 1 : -1)
  if (!rows[to]) return
  e.preventDefault()
  rows[to].focus()
}

export function PagedList<T extends Entry>({ paged, label, none, className, row }: { paged: Paged<T>; label: string; none: string; className?: string; row: (item: T) => ReactNode }) {
  const t = useT()
  const ref = useRef<HTMLUListElement>(null)
  const { items, loading, failed, hasMore, more } = paged
  useLayoutEffect(() => {
    const el = ref.current
    if (el && hasMore && !loading && !failed && el.clientHeight > 0 && el.scrollHeight <= el.clientHeight + NEAR_END_PX) more()
  }, [items, hasMore, loading, failed, more])
  const scrolled = (el: HTMLElement) => {
    if (el.scrollHeight - el.scrollTop - el.clientHeight <= NEAR_END_PX) more()
  }
  return (
    <div>
      <ul ref={ref} aria-label={label} aria-busy={loading || undefined} onScroll={(e) => scrolled(e.currentTarget)} onKeyDown={moveFocus} className={cn('overflow-y-auto', items.length === 0 && 'hidden', className)}>
        {items.map((item) => (
          <li key={item.id} className="[contain-intrinsic-size:auto_2rem] [content-visibility:auto]">{row(item)}</li>
        ))}
      </ul>
      {items.length === 0 && loading && !failed && <p role="status" className="px-2 py-1 text-faint"><Spinner size={14} /></p>}
      {items.length === 0 && !loading && !failed && <p role="status" className="px-2 text-sm text-faint">{none}</p>}
      {failed && (
        <p role="alert" className="flex items-center gap-2 px-2 text-sm text-danger-fg">
          {t('directory.loadFailed')}
          <Button size="sm" variant="ghost" onClick={paged.retry}>{t('directory.retry')}</Button>
        </p>
      )}
    </div>
  )
}

export function PagedPicker<T extends Entry>({ source, label, version, load, option, onPick }: { source: string; label: string; version: number; load: Load<T>; option: (item: T) => ChipOption; onPick: (id: string) => void }) {
  const t = useT()
  const [asked, setAsked] = useState(false)
  const [query, setQuery] = useState('')
  const paged = usePaged(source, useDebounced(query), version, load, asked)
  const search = (text: string) => {
    setAsked(true)
    setQuery(text)
  }
  const hint = paged.failed ? t('directory.loadFailed') : !paged.loading && asked && paged.items.length === 0 ? t('directory.none') : undefined
  return <ChipPicker<string> value="" options={paged.items.map(option)} onChange={onPick} label={label} placeholder={label} empty={label} look="field" size="sm" leading={<Icon name="plus" size={13} />} onSearch={search} onMore={paged.more} hint={hint} />
}

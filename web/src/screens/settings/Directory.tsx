import { useCallback, useEffect, useState } from 'react'
import { api } from '@/api'
import { authMethods } from '@/api/auth'
import { ApiError } from '@/api/http'
import { useShared } from '@/api/me'
import type { DirectoryGroup, DirectoryPersonDetail } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { Card, EmptyState, ListSkeleton } from '@/ui/display'
import { refreshOwnGroups } from '@/api/store'
import { SearchInput } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { GroupPane } from './DirectoryGroup'
import { GroupList, PeopleList } from './DirectoryLists'
import { NewGroup, NewPerson } from './DirectoryNew'
import { PersonPane } from './DirectoryPerson'
import { useDebounced } from './directoryPaged'
import { messageOf, type Draft, type Ops, type Picked } from './directoryParts'

type Shown = { kind: 'group'; entry: DirectoryGroup } | { kind: 'person'; entry: DirectoryPersonDetail }

function found(picked: NonNullable<Picked>): Promise<Shown> {
  if (picked.kind === 'group') return api().directoryGroup(picked.id).then((entry) => ({ kind: 'group', entry }))
  return api().directoryPerson(picked.id).then((entry) => ({ kind: 'person', entry }))
}

function Selected({ picked, ops }: { picked: NonNullable<Picked>; ops: Ops }) {
  const t = useT()
  const [shown, setShown] = useState<Shown | null>(null)
  const [error, setError] = useState<string | null>(null)
  const { kind, id } = picked
  useEffect(() => {
    let current = true
    found({ kind, id })
      .then((next) => {
        if (!current) return
        setShown(next)
        setError(null)
      })
      .catch((err: unknown) => {
        if (!current) return
        if (err instanceof ApiError && err.status === 404) ops.pick(null)
        else setError(messageOf(err, t('directory.loadFailed')))
      })
    return () => {
      current = false
    }
  }, [kind, id, ops.version, ops.pick, t])
  if (error) return <p role="alert" className="text-sm text-danger-fg">{error}</p>
  if (!shown) return <ListSkeleton rows={3} />
  return shown.kind === 'group' ? <GroupPane group={shown.entry} ops={ops} /> : <PersonPane person={shown.entry} ops={ops} />
}

function Detail({ ops }: { ops: Ops }) {
  const t = useT()
  if (ops.draft === 'group') return <NewGroup ops={ops} />
  if (ops.draft === 'person') return <NewPerson ops={ops} />
  if (ops.picked) return <Selected key={`${ops.picked.kind}-${ops.picked.id}`} picked={ops.picked} ops={ops} />
  return <EmptyState size="inline" icon={<Icon name="users" size={20} />} title={t('directory.pick')} />
}

function useOps(): Ops & { error: string | null } {
  const t = useT()
  const shared = useShared()
  const [picked, setPicked] = useState<Picked>(null)
  const [draft, setDraft] = useState<Draft>(null)
  const [version, setVersion] = useState(0)
  const [error, setError] = useState<string | null>(null)
  const [passwords, setPasswords] = useState(false)
  useEffect(() => {
    authMethods()
      .then((offered) => setPasswords(offered.methods.includes('password')))
      .catch(() => undefined)
  }, [])
  const pick = useCallback((next: Picked) => {
    setPicked(next)
    setDraft(null)
    setError(null)
  }, [])
  const change = useCallback((next: Draft) => {
    setDraft(next)
    setError(null)
  }, [])
  const run = useCallback(
    <R,>(call: Promise<R>): Promise<R | null> =>
      call
        .then((done) => {
          setVersion((n) => n + 1)
          refreshOwnGroups()
          setError(null)
          return done
        })
        .catch((err: unknown) => {
          setError(messageOf(err, t('directory.failed')))
          return null
        }),
    [t],
  )
  return { shared, passwords, picked, pick, draft, setDraft: change, version, run, error }
}

export function DirectoryView() {
  const t = useT()
  const ops = useOps()
  const [query, setQuery] = useState('')
  const settled = useDebounced(query.trim())
  return (
    <section className="space-y-3">
      <h2 className="text-md font-medium text-fg">{t('directory.title')}</h2>
      {ops.error && <p role="alert" className="text-sm text-danger-fg">{ops.error}</p>}
      <div className="grid gap-5 md:grid-cols-[15rem_minmax(0,1fr)]">
        <div className="space-y-5">
          <SearchInput type="search" aria-label={t('directory.search')} placeholder={t('directory.search')} value={query} onChange={(e) => setQuery(e.target.value)} />
          <GroupList ops={ops} query={settled} />
          <PeopleList ops={ops} query={settled} />
        </div>
        <Card className="self-start px-4 py-4">
          <Detail ops={ops} />
        </Card>
      </div>
    </section>
  )
}

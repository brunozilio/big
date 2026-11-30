import { useCallback, useEffect, useState } from 'react'
import { api } from '@/api'
import { authMethods } from '@/api/auth'
import { useShared } from '@/api/me'
import type { Directory } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { Card, EmptyState, ListSkeleton } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { GroupPane } from './DirectoryGroup'
import { PersonPane } from './DirectoryPerson'
import { GroupList, PeopleList } from './DirectoryLists'
import { messageOf, type Ops, type Picked } from './directoryParts'

function Detail({ ops }: { ops: Ops }) {
  const t = useT()
  const { picked, directory } = ops
  const group = picked?.kind === 'group' ? directory.groups.find((entry) => entry.id === picked.id) : undefined
  const person = picked?.kind === 'person' ? directory.people.find((entry) => entry.id === picked.id) : undefined
  if (group) return <GroupPane group={group} ops={ops} />
  if (person) return <PersonPane person={person} ops={ops} />
  return <EmptyState size="inline" icon={<Icon name="users" size={20} />} title={t('directory.pick')} />
}

export function DirectoryView() {
  const t = useT()
  const shared = useShared()
  const [directory, setDirectory] = useState<Directory | null>(null)
  const [picked, setPicked] = useState<Picked>(null)
  const [error, setError] = useState<string | null>(null)
  const [passwords, setPasswords] = useState(false)
  useEffect(() => {
    authMethods()
      .then((offered) => setPasswords(offered.methods.includes('password')))
      .catch(() => undefined)
  }, [])
  useEffect(() => {
    api()
      .directory()
      .then(setDirectory)
      .catch((err: unknown) => setError(messageOf(err, t('directory.failed'))))
  }, [t])
  const run = useCallback(
    (call: Promise<Directory>) =>
      call
        .then((next) => {
          setDirectory(next)
          setError(null)
          return next
        })
        .catch((err: unknown) => {
          setError(messageOf(err, t('directory.failed')))
          return null
        }),
    [t],
  )
  if (!directory) return error ? <p className="text-sm text-danger-fg">{error}</p> : <ListSkeleton />
  const ops: Ops = { directory, shared, passwords, picked, pick: setPicked, run }
  return (
    <section className="space-y-3">
      <h2 className="text-md font-medium text-fg">{t('directory.title')}</h2>
      {error && <p role="alert" className="text-sm text-danger-fg">{error}</p>}
      <div className="grid gap-5 md:grid-cols-[15rem_minmax(0,1fr)]">
        <div className="space-y-5">
          <GroupList ops={ops} />
          <PeopleList ops={ops} />
        </div>
        <Card className="px-4 py-4">
          <Detail ops={ops} />
        </Card>
      </div>
    </section>
  )
}

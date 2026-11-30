import type { ReactNode } from 'react'
import { api } from '@/api'
import type { DirectoryGroup, DirectoryPerson } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { IconButton } from '@/ui/button'
import { cn } from '@/ui/cn'
import { Avatar } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { type Ops, personLabel } from './directoryParts'
import { PagedList, usePaged } from './directoryPaged'

const LIST = 'max-h-[min(20rem,38vh)] space-y-0.5'

function Row({ icon, label, picked, onPick }: { icon: ReactNode; label: string; picked: boolean; onPick: () => void }) {
  return (
    <button type="button" data-row="true" aria-current={picked || undefined} onClick={onPick} className={cn('flex h-8 w-full items-center gap-2 rounded-control-sm px-2 text-left text-base outline-none transition-colors focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-info', picked ? 'bg-hover text-fg' : 'text-fg2 hover:bg-hover hover:text-fg')}>
      {icon}
      <span className="min-w-0 flex-1 truncate">{label}</span>
    </button>
  )
}

function Heading({ title, add, onAdd }: { title: string; add: string; onAdd: () => void }) {
  return (
    <div className="flex items-center justify-between">
      <p className="text-sm font-medium text-muted">{title}</p>
      <IconButton size="sm" tooltip={add} aria-label={add} onClick={onAdd}>
        <Icon name="plus" size={14} />
      </IconButton>
    </div>
  )
}

export function GroupList({ ops, query }: { ops: Ops; query: string }) {
  const t = useT()
  const paged = usePaged<DirectoryGroup>('groups', query, ops.version, (ask) => api().directoryGroups(ask))
  const picked = (id: string) => !ops.draft && ops.picked?.kind === 'group' && ops.picked.id === id
  return (
    <div className="space-y-1.5">
      <Heading title={t('directory.groups')} add={t('directory.newGroup')} onAdd={() => ops.setDraft('group')} />
      <PagedList paged={paged} label={t('directory.groups')} none={query ? t('directory.none') : t('directory.noGroups')} className={LIST} row={(group) => <Row icon={<Icon name="users" size={14} className="shrink-0 text-muted" />} label={group.name} picked={picked(group.id)} onPick={() => ops.pick({ kind: 'group', id: group.id })} />} />
    </div>
  )
}

export function PeopleList({ ops, query }: { ops: Ops; query: string }) {
  const t = useT()
  const paged = usePaged<DirectoryPerson>('people', query, ops.version, (ask) => api().directoryPeople(ask))
  const picked = (id: string) => !ops.draft && ops.picked?.kind === 'person' && ops.picked.id === id
  return (
    <div className="space-y-1.5">
      <Heading title={t('directory.people')} add={t('directory.newPerson')} onAdd={() => ops.setDraft('person')} />
      <PagedList paged={paged} label={t('directory.people')} none={query ? t('directory.none') : t('directory.noPeople')} className={LIST} row={(person) => <Row icon={<Avatar name={personLabel(person, t)} size={18} />} label={personLabel(person, t)} picked={picked(person.id)} onPick={() => ops.pick({ kind: 'person', id: person.id })} />} />
    </div>
  )
}

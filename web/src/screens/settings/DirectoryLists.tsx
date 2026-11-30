import { useState, type FormEvent } from 'react'
import { api } from '@/api'
import { useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { cn } from '@/ui/cn'
import { Avatar } from '@/ui/display'
import { Input, SearchInput } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { NameForm, type Ops, personLabel } from './directoryParts'

function created(before: readonly { id: string }[], after: readonly { id: string }[]): string | undefined {
  return after.find((entry) => !before.some((known) => known.id === entry.id))?.id
}

export function GroupList({ ops }: { ops: Ops }) {
  const t = useT()
  const [adding, setAdding] = useState(false)
  const groups = [...ops.directory.groups].sort((a, b) => a.name.localeCompare(b.name))
  const add = (name: string) => {
    const before = ops.directory.groups
    void ops.run(api().createGroup(name)).then((next) => {
      if (!next) return
      setAdding(false)
      const id = created(before, next.groups)
      if (id) ops.pick({ kind: 'group', id })
    })
  }
  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between">
        <p className="text-sm font-medium text-muted">{t('directory.groups')}</p>
        <IconButton size="sm" tooltip={t('directory.newGroup')} aria-label={t('directory.newGroup')} onClick={() => setAdding(true)}>
          <Icon name="plus" size={14} />
        </IconButton>
      </div>
      {adding && <NameForm label={t('directory.newGroup')} submit={t('directory.create')} onCancel={() => setAdding(false)} onSave={add} />}
      {groups.length === 0 && !adding && <p className="px-2 text-sm text-faint">{t('directory.noGroups')}</p>}
      <ul aria-label={t('directory.groups')} className="space-y-0.5">
        {groups.map((group) => {
          const picked = ops.picked?.kind === 'group' && ops.picked.id === group.id
          return (
            <li key={group.id}>
              <button type="button" aria-current={picked || undefined} onClick={() => ops.pick({ kind: 'group', id: group.id })} className={cn('flex h-8 w-full items-center gap-2 rounded-control-sm px-2 text-left text-base transition-colors', picked ? 'bg-hover text-fg' : 'text-fg2 hover:bg-hover hover:text-fg')}>
                <Icon name="users" size={14} className="shrink-0 text-muted" />
                <span className="min-w-0 flex-1 truncate">{group.name}</span>
                <span className="text-xs tabular-nums text-faint">{group.people.length || ''}</span>
              </button>
            </li>
          )
        })}
      </ul>
    </div>
  )
}

function NewPerson({ ops, onDone }: { ops: Ops; onDone: () => void }) {
  const t = useT()
  const [name, setName] = useState('')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!name.trim()) return
    const before = ops.directory.people
    void ops.run(api().addDirectoryPerson({ name: name.trim(), email: email.trim(), ...(password ? { password } : {}) })).then((next) => {
      if (!next) return
      onDone()
      const id = created(before, next.people)
      if (id) ops.pick({ kind: 'person', id })
    })
  }
  return (
    <form onSubmit={submit} className="space-y-2 rounded-card bg-surface p-2.5 shadow-card">
      <Input aria-label={t('directory.name')} placeholder={t('directory.name')} autoFocus autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} />
      <Input aria-label={t('directory.email')} placeholder={t('directory.email')} autoComplete="off" autoCapitalize="none" spellCheck={false} value={email} onChange={(e) => setEmail(e.target.value)} />
      {ops.passwords && email.trim() && <Input aria-label={t('directory.password')} placeholder={t('directory.password')} type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />}
      <div className="flex gap-2">
        <Button type="submit" size="sm" variant="primary" disabled={!name.trim()}>{t('directory.create')}</Button>
        <Button type="button" size="sm" variant="ghost" onClick={onDone}>{t('directory.cancel')}</Button>
      </div>
    </form>
  )
}

export function PeopleList({ ops }: { ops: Ops }) {
  const t = useT()
  const [adding, setAdding] = useState(false)
  const [query, setQuery] = useState('')
  const me = ops.directory.me
  const wanted = query.trim().toLowerCase()
  const people = ops.directory.people
    .map((person) => ({ person, label: personLabel(person, me, t) }))
    .filter(({ person, label }) => !wanted || label.toLowerCase().includes(wanted) || person.email.toLowerCase().includes(wanted))
    .sort((a, b) => a.label.localeCompare(b.label))
  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between">
        <p className="text-sm font-medium text-muted">{t('directory.people')}</p>
        <IconButton size="sm" tooltip={t('directory.newPerson')} aria-label={t('directory.newPerson')} onClick={() => setAdding(true)}>
          <Icon name="plus" size={14} />
        </IconButton>
      </div>
      {adding && <NewPerson ops={ops} onDone={() => setAdding(false)} />}
      {ops.directory.people.length > 6 && <SearchInput aria-label={t('directory.search')} placeholder={t('directory.search')} value={query} onChange={(e) => setQuery(e.target.value)} />}
      {people.length === 0 && <p className="px-2 text-sm text-faint">{t('directory.noPeople')}</p>}
      <ul aria-label={t('directory.people')} className="space-y-0.5">
        {people.map(({ person, label }) => {
          const picked = ops.picked?.kind === 'person' && ops.picked.id === person.id
          return (
            <li key={person.id}>
              <button type="button" aria-current={picked || undefined} onClick={() => ops.pick({ kind: 'person', id: person.id })} className={cn('flex h-8 w-full items-center gap-2 rounded-control-sm px-2 text-left text-base transition-colors', picked ? 'bg-hover text-fg' : 'text-fg2 hover:bg-hover hover:text-fg')}>
                <Avatar name={label} size={18} />
                <span className="min-w-0 flex-1 truncate">{label}</span>
              </button>
            </li>
          )
        })}
      </ul>
    </div>
  )
}

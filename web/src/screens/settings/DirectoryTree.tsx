import { useState, type FormEvent } from 'react'
import { api } from '@/api'
import { childrenOf, rootsOf } from '@/api/directoryModel'
import type { DirectoryArea } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { cn } from '@/ui/cn'
import { Avatar } from '@/ui/display'
import { Input, SearchInput } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { NameForm, type Ops, personLabel } from './directoryParts'

function Node({ area, depth, seen, ops }: { area: DirectoryArea; depth: number; seen: readonly string[]; ops: Ops }) {
  const picked = ops.picked?.kind === 'area' && ops.picked.id === area.id
  const kids = childrenOf(ops.directory.areas, area.id).filter((kid) => !seen.includes(kid.id))
  return (
    <li role="treeitem" aria-selected={picked} aria-expanded={kids.length > 0 ? true : undefined}>
      <button
        type="button"
        onClick={() => ops.pick({ kind: 'area', id: area.id })}
        style={{ paddingLeft: `${0.5 + depth * 1}rem` }}
        className={cn('flex h-8 w-full items-center gap-2 rounded-control-sm pr-2 text-left text-base transition-colors', picked ? 'bg-hover text-fg' : 'text-fg2 hover:bg-hover hover:text-fg')}
      >
        <Icon name="folder" size={14} className="shrink-0 text-muted" />
        <span className="min-w-0 flex-1 truncate">{area.name}</span>
        <span className="text-xs tabular-nums text-faint">{area.people.length + area.areas.length || ''}</span>
      </button>
      {kids.length > 0 && (
        <ul role="group">
          {kids.map((kid) => (
            <Node key={kid.id} area={kid} depth={depth + 1} seen={[...seen, kid.id]} ops={ops} />
          ))}
        </ul>
      )}
    </li>
  )
}

function created(before: readonly { id: string }[], after: readonly { id: string }[]): string | undefined {
  return after.find((entry) => !before.some((known) => known.id === entry.id))?.id
}

export function AreaTree({ ops }: { ops: Ops }) {
  const t = useT()
  const [adding, setAdding] = useState(false)
  const roots = rootsOf(ops.directory.areas)
  const add = (name: string) => {
    const before = ops.directory.areas
    void ops.run(api().createArea(name, null)).then((next) => {
      if (!next) return
      setAdding(false)
      const id = created(before, next.areas)
      if (id) ops.pick({ kind: 'area', id })
    })
  }
  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between">
        <p className="text-sm font-medium text-muted">{t('directory.areas')}</p>
        <IconButton size="sm" tooltip={t('directory.newArea')} aria-label={t('directory.newArea')} onClick={() => setAdding(true)}>
          <Icon name="plus" size={14} />
        </IconButton>
      </div>
      {adding && <NameForm label={t('directory.newArea')} submit={t('directory.create')} onCancel={() => setAdding(false)} onSave={add} />}
      {roots.length === 0 && !adding && <p className="px-2 text-sm text-faint">{t('directory.noAreas')}</p>}
      <ul role="tree" aria-label={t('directory.areas')} className="space-y-0.5">
        {roots.map((area) => (
          <Node key={area.id} area={area} depth={0} seen={[area.id]} ops={ops} />
        ))}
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

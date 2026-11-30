import { useState, type FormEvent } from 'react'
import { api } from '@/api'
import type { DirectoryPerson } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { Avatar } from '@/ui/display'
import { Input } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { ConfirmRemove, messageOf, type Ops, personLabel, Picker, Section } from './directoryParts'

function EditPerson({ person, ops, onDone }: { person: DirectoryPerson; ops: Ops; onDone: () => void }) {
  const t = useT()
  const [name, setName] = useState(person.name)
  const [email, setEmail] = useState(person.email)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!name.trim()) return
    void ops.run(api().editDirectoryPerson(person.id, { name: name.trim(), email: email.trim() })).then((next) => next && onDone())
  }
  return (
    <form onSubmit={submit} className="grid gap-2 sm:grid-cols-[1fr_1fr_auto_auto]">
      <Input aria-label={t('directory.name')} placeholder={t('directory.name')} autoFocus autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} />
      <Input aria-label={t('directory.email')} placeholder={t('directory.email')} autoComplete="off" autoCapitalize="none" spellCheck={false} value={email} onChange={(e) => setEmail(e.target.value)} />
      <Button type="submit" size="sm" variant="primary" disabled={!name.trim()}>{t('directory.save')}</Button>
      <Button type="button" size="sm" variant="ghost" onClick={onDone}>{t('directory.cancel')}</Button>
    </form>
  )
}

function Heading({ person, ops }: { person: DirectoryPerson; ops: Ops }) {
  const t = useT()
  const [editing, setEditing] = useState(false)
  const label = personLabel(person, ops.directory.me, t)
  if (editing) return <EditPerson person={person} ops={ops} onDone={() => setEditing(false)} />
  return (
    <div className="flex flex-wrap items-center gap-2.5">
      <Avatar name={label} size={32} />
      <div className="min-w-0 flex-1">
        <h3 className="truncate text-md font-medium text-fg">{label}</h3>
        {person.email && person.email !== label && <p className="truncate text-sm text-muted">{person.email}</p>}
      </div>
      <Button size="sm" variant="ghost" icon={<Icon name="edit" size={13} />} onClick={() => setEditing(true)}>{t('directory.edit')}</Button>
      {person.id !== ops.directory.me && <ConfirmRemove name={label} onRemove={() => void ops.run(api().removeDirectoryPerson(person.id)).then((next) => next && ops.pick(null))} />}
    </div>
  )
}

function Groups({ person, ops }: { person: DirectoryPerson; ops: Ops }) {
  const t = useT()
  const byName = [...ops.directory.groups].sort((a, b) => a.name.localeCompare(b.name))
  const held = byName.filter((group) => person.groups.includes(group.id))
  const options = byName.filter((group) => !person.groups.includes(group.id)).map((group) => ({ value: group.id, label: group.name, icon: <Icon name="users" size={14} className="text-muted" /> }))
  return (
    <Section title={t('directory.personGroups')}>
      {held.length === 0 && <p className="text-sm text-faint">{t('directory.noGroups')}</p>}
      {held.length > 0 && (
        <ul aria-label={t('directory.personGroups')} className="divide-y rounded-control bg-surface shadow-card">
          {held.map((group) => (
            <li key={group.id} className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
              <Icon name="users" size={15} className="text-muted" />
              <button type="button" className="min-w-0 flex-1 truncate text-left text-sm text-fg hover:underline" onClick={() => ops.pick({ kind: 'group', id: group.id })}>{group.name}</button>
              <IconButton size="sm" tooltip={t('directory.takeOut', { name: group.name })} aria-label={t('directory.takeOut', { name: group.name })} onClick={() => void ops.run(api().removeGroupMember(group.id, person.id))}>
                <Icon name="close" size={13} />
              </IconButton>
            </li>
          ))}
        </ul>
      )}
      <Picker label={t('directory.addGroup')} options={options} onPick={(group) => void ops.run(api().setGroupMember(group, person.id, 'member'))} />
    </Section>
  )
}

function SignIn({ person, ops }: { person: DirectoryPerson; ops: Ops }) {
  const t = useT()
  const [setting, setSetting] = useState(false)
  const [password, setPassword] = useState('')
  const [error, setError] = useState<string | null>(null)
  const refreshed = (call: Promise<void>) =>
    call
      .then(() => ops.run(api().directory()))
      .then(() => {
        setSetting(false)
        setPassword('')
        setError(null)
      })
      .catch((err: unknown) => setError(messageOf(err, t('directory.failed'))))
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (password) void refreshed(api().setPersonPassword(person.id, password))
  }
  const settable = ops.passwords && !person.external && !!person.email
  if (!settable && person.sessions === 0) return null
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        {settable && !setting && <Button size="sm" variant="ghost" onClick={() => setSetting(true)}>{t('directory.setPassword')}</Button>}
        {person.sessions > 0 && <Button size="sm" variant="ghost" icon={<Icon name="logout" size={13} />} onClick={() => void refreshed(api().signOutPerson(person.id))}>{t('directory.signOut')}</Button>}
      </div>
      {settable && setting && (
        <form onSubmit={submit} className="flex flex-wrap gap-2">
          <Input aria-label={t('directory.newPassword')} placeholder={t('directory.newPassword')} type="password" autoComplete="new-password" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} className="min-w-0 flex-1" />
          <Button type="submit" size="sm" variant="primary" disabled={!password}>{t('directory.save')}</Button>
          <Button type="button" size="sm" variant="ghost" onClick={() => setSetting(false)}>{t('directory.cancel')}</Button>
        </form>
      )}
      {error && <p className="text-sm text-danger-fg">{error}</p>}
    </div>
  )
}

export function PersonPane({ person, ops }: { person: DirectoryPerson; ops: Ops }) {
  return (
    <div className="space-y-5">
      <Heading key={person.id} person={person} ops={ops} />
      <Groups person={person} ops={ops} />
      <SignIn key={`sign-${person.id}`} person={person} ops={ops} />
    </div>
  )
}

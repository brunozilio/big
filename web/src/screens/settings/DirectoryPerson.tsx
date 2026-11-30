import { useEffect, useState, type FormEvent } from 'react'
import { api } from '@/api'
import type { DirectoryGroup, DirectoryPersonDetail, RolesInfo, Standing } from '@/api/settingsContract'
import { type T, useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { Avatar } from '@/ui/display'
import { Input, Select } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { PagedList, PagedPicker, usePaged } from './directoryPaged'
import { ConfirmRemove, type Ops, personLabel, Section } from './directoryParts'

function EditPerson({ person, ops, onDone }: { person: DirectoryPersonDetail; ops: Ops; onDone: () => void }) {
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

function Heading({ person, ops }: { person: DirectoryPersonDetail; ops: Ops }) {
  const t = useT()
  const [editing, setEditing] = useState(false)
  const label = personLabel(person, t)
  if (editing) return <EditPerson person={person} ops={ops} onDone={() => setEditing(false)} />
  return (
    <div className="flex flex-wrap items-center gap-2.5">
      <Avatar name={label} size={32} />
      <div className="min-w-0 flex-1">
        <h3 className="truncate text-md font-medium text-fg">{label}</h3>
        {person.email && person.email !== label && <p className="truncate text-sm text-muted">{person.email}</p>}
      </div>
      <Button size="sm" variant="ghost" icon={<Icon name="edit" size={13} />} onClick={() => setEditing(true)}>{t('directory.edit')}</Button>
      {!person.self && <ConfirmRemove name={label} onRemove={() => void ops.run(api().removeDirectoryPerson(person.id)).then((gone) => gone !== null && ops.pick(null))} />}
    </div>
  )
}

function Groups({ person, ops }: { person: DirectoryPersonDetail; ops: Ops }) {
  const t = useT()
  const paged = usePaged<DirectoryGroup>(`of-${person.id}`, '', ops.version, (ask) => api().directoryGroups({ ...ask, person: person.id }))
  const row = (group: DirectoryGroup) => (
    <div className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
      <Icon name="users" size={15} className="text-muted" />
      <button type="button" data-row="true" className="min-w-0 flex-1 truncate text-left text-sm text-fg hover:underline" onClick={() => ops.pick({ kind: 'group', id: group.id })}>{group.name}</button>
      <IconButton size="sm" tooltip={t('directory.takeOut', { name: group.name })} aria-label={t('directory.takeOut', { name: group.name })} onClick={() => void ops.run(api().removeGroupMember(group.id, person.id))}>
        <Icon name="close" size={13} />
      </IconButton>
    </div>
  )
  return (
    <Section title={t('directory.personGroups')}>
      <PagedList paged={paged} label={t('directory.personGroups')} none={t('directory.noGroups')} className="max-h-96 divide-y rounded-control bg-surface shadow-card" row={row} />
      <PagedPicker<DirectoryGroup>
        source={`without-${person.id}`}
        label={t('directory.addGroup')}
        version={ops.version}
        load={(ask) => api().directoryGroups({ ...ask, without: person.id })}
        option={(group) => ({ value: group.id, label: group.name, icon: <Icon name="users" size={14} className="text-muted" /> })}
        onPick={(group) => void ops.run(api().setGroupMember(group, person.id, 'member'))}
      />
    </Section>
  )
}

const DEFAULT_ROLE = ''

const GRANT_NAMES: Record<string, Parameters<T>[0]> = { use: 'directory.grant_use', author: 'directory.grant_author', admin: 'directory.grant_admin' }

function RolePicker({ person, standing, ops }: { person: DirectoryPersonDetail; standing: Standing; ops: Ops }) {
  const t = useT()
  const [roles, setRoles] = useState<RolesInfo | null>(null)
  useEffect(() => {
    let current = true
    api().roles().then((found) => current && setRoles(found)).catch(() => undefined)
    return () => {
      current = false
    }
  }, [])
  if (!roles || roles.roles.length === 0) return null
  const named = (grant: string) => (GRANT_NAMES[grant] ? t(GRANT_NAMES[grant]) : grant)
  const options = [
    { value: DEFAULT_ROLE, label: t('directory.roleDefault', { role: roles.defaultRole }) },
    ...roles.roles.map((role) => ({ value: role.name, label: role.name, text: role.grants.map(named).join(', ') })),
  ]
  return <Select size="sm" label={t('directory.role')} value={standing.assigned[0] ?? DEFAULT_ROLE} options={options} onValueChange={(role) => void ops.run(api().assignRoles(person.id, role ? [role] : []))} />
}

function Role({ person, ops }: { person: DirectoryPersonDetail; ops: Ops }) {
  const t = useT()
  const { standing } = person
  if (!ops.shared || !standing) return null
  return (
    <Section title={t('directory.role')}>
      {person.external ? (
        <p className="text-sm">
          <span className="text-fg">{standing.roles.join(', ')}</span> <span className="text-muted">· SSO</span>
        </p>
      ) : (
        <RolePicker person={person} standing={standing} ops={ops} />
      )}
    </Section>
  )
}

function SignIn({ person, ops }: { person: DirectoryPersonDetail; ops: Ops }) {
  const t = useT()
  const [setting, setSetting] = useState(false)
  const [password, setPassword] = useState('')
  const sent = (call: Promise<void>) =>
    void ops.run(call).then((done) => {
      if (done === null) return
      setSetting(false)
      setPassword('')
    })
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (password) sent(api().setPersonPassword(person.id, password))
  }
  const settable = ops.passwords && !person.external && !!person.email
  if (!settable && person.sessions === 0) return null
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        {settable && !setting && <Button size="sm" variant="ghost" onClick={() => setSetting(true)}>{t('directory.setPassword')}</Button>}
        {person.sessions > 0 && <Button size="sm" variant="ghost" icon={<Icon name="logout" size={13} />} onClick={() => sent(api().signOutPerson(person.id))}>{t('directory.signOut')}</Button>}
      </div>
      {settable && setting && (
        <form onSubmit={submit} className="flex flex-wrap gap-2">
          <Input aria-label={t('directory.newPassword')} placeholder={t('directory.newPassword')} type="password" autoComplete="new-password" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} className="min-w-0 flex-1" />
          <Button type="submit" size="sm" variant="primary" disabled={!password}>{t('directory.save')}</Button>
          <Button type="button" size="sm" variant="ghost" onClick={() => setSetting(false)}>{t('directory.cancel')}</Button>
        </form>
      )}
    </div>
  )
}

export function PersonPane({ person, ops }: { person: DirectoryPersonDetail; ops: Ops }) {
  return (
    <div className="space-y-5">
      <Heading key={person.id} person={person} ops={ops} />
      <Groups person={person} ops={ops} />
      <Role person={person} ops={ops} />
      <SignIn key={`sign-${person.id}`} person={person} ops={ops} />
    </div>
  )
}

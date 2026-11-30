import { useState, type FormEvent } from 'react'
import { api } from '@/api'
import { areaPath } from '@/api/directoryModel'
import type { DirectoryPerson } from '@/api/settingsContract'
import { useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { Avatar, Badge } from '@/ui/display'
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

function Belongs({ person, ops }: { person: DirectoryPerson; ops: Ops }) {
  const t = useT()
  const areas = ops.directory.areas
  const direct = person.areas.filter((held) => held.via === null)
  const inherited = person.areas.filter((held) => held.via !== null)
  const options = areas.filter((area) => !direct.some((held) => held.area === area.id)).map((area) => ({ value: area.id, label: areaPath(areas, area.id), icon: <Icon name="folder" size={14} className="text-muted" /> })).sort((a, b) => a.label.localeCompare(b.label))
  const label = personLabel(person, ops.directory.me, t)
  return (
    <Section title={t('directory.belongsTo')}>
      {person.areas.length === 0 && <p className="text-sm text-faint">{t('directory.noAreas')}</p>}
      {person.areas.length > 0 && (
        <ul aria-label={t('directory.belongsTo')} className="divide-y rounded-control bg-surface shadow-card">
          {[...direct, ...inherited].map((held) => {
            const name = areaPath(areas, held.area)
            return (
              <li key={held.area} className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
                <Icon name="folder" size={15} className="text-muted" />
                <button type="button" className="min-w-0 flex-1 truncate text-left text-sm text-fg hover:underline" onClick={() => ops.pick({ kind: 'area', id: held.area })}>{name}</button>
                {held.via ? (
                  <span className="truncate text-sm text-muted">{t('directory.via', { name: areaPath(areas, held.via) })}</span>
                ) : (
                  <IconButton size="sm" tooltip={t('directory.takeOut', { name })} aria-label={t('directory.takeOut', { name })} onClick={() => void ops.run(api().removeAreaPerson(held.area, person.id))}>
                    <Icon name="close" size={13} />
                  </IconButton>
                )}
              </li>
            )
          })}
        </ul>
      )}
      <Picker label={t('directory.putInAreaNamed', { name: label })} options={options} onPick={(area) => void ops.run(api().addAreaPerson(area, person.id, 'member'))} />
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
  if (!person.email || (!ops.passwords && person.sessions === 0)) return null
  return (
    <Section title={t('directory.password')}>
      <div className="flex flex-wrap items-center gap-2">
        {person.password && <Badge icon={<Icon name="key" size={12} />}>{t('directory.hasPassword')}</Badge>}
        {ops.passwords && !setting && <Button size="sm" variant="ghost" onClick={() => setSetting(true)}>{t('directory.setPassword')}</Button>}
        {person.sessions > 0 && <Button size="sm" variant="ghost" icon={<Icon name="logout" size={13} />} onClick={() => void refreshed(api().signOutPerson(person.id))}>{t('directory.signOut')}</Button>}
      </div>
      {setting && (
        <form onSubmit={submit} className="flex flex-wrap gap-2">
          <Input aria-label={t('directory.newPassword')} placeholder={t('directory.newPassword')} type="password" autoComplete="new-password" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} className="min-w-0 flex-1" />
          <Button type="submit" size="sm" variant="primary" disabled={!password}>{t('directory.save')}</Button>
          <Button type="button" size="sm" variant="ghost" onClick={() => setSetting(false)}>{t('directory.cancel')}</Button>
        </form>
      )}
      {error && <p className="text-sm text-danger-fg">{error}</p>}
    </Section>
  )
}

export function PersonPane({ person, ops }: { person: DirectoryPerson; ops: Ops }) {
  return (
    <div className="space-y-5">
      <Heading key={person.id} person={person} ops={ops} />
      <Belongs person={person} ops={ops} />
      <SignIn key={`sign-${person.id}`} person={person} ops={ops} />
    </div>
  )
}

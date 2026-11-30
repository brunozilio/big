import { useState, type FormEvent } from 'react'
import { api } from '@/api'
import { useT } from '@/i18n'
import { Button } from '@/ui/button'
import { Input } from '@/ui/form'
import { NameForm, type Ops } from './directoryParts'

export function NewGroup({ ops }: { ops: Ops }) {
  const t = useT()
  const add = (name: string) => void ops.run(api().createGroup(name)).then((made) => made && ops.pick({ kind: 'group', id: made.id }))
  return (
    <div className="space-y-3">
      <h3 className="text-md font-medium text-fg">{t('directory.newGroup')}</h3>
      <NameForm label={t('directory.name')} submit={t('directory.create')} onCancel={() => ops.setDraft(null)} onSave={add} />
    </div>
  )
}

export function NewPerson({ ops }: { ops: Ops }) {
  const t = useT()
  const [name, setName] = useState('')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!name.trim()) return
    const person = { name: name.trim(), email: email.trim(), ...(password ? { password } : {}) }
    void ops.run(api().addDirectoryPerson(person)).then((made) => made && ops.pick({ kind: 'person', id: made.id }))
  }
  return (
    <form onSubmit={submit} className="space-y-3">
      <h3 className="text-md font-medium text-fg">{t('directory.newPerson')}</h3>
      <Input aria-label={t('directory.name')} placeholder={t('directory.name')} autoFocus autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} />
      <Input aria-label={t('directory.email')} placeholder={t('directory.email')} autoComplete="off" autoCapitalize="none" spellCheck={false} value={email} onChange={(e) => setEmail(e.target.value)} />
      {ops.passwords && email.trim() && <Input aria-label={t('directory.password')} placeholder={t('directory.password')} type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />}
      <div className="flex gap-2">
        <Button type="submit" size="sm" variant="primary" disabled={!name.trim()}>{t('directory.create')}</Button>
        <Button type="button" size="sm" variant="ghost" onClick={() => ops.setDraft(null)}>{t('directory.cancel')}</Button>
      </div>
    </form>
  )
}

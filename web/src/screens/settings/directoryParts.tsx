import { useState, type FormEvent, type ReactNode } from 'react'
import { ApiError } from '@/api/http'
import type { Directory, DirectoryPerson } from '@/api/settingsContract'
import { type T, useT } from '@/i18n'
import { Button } from '@/ui/button'
import { ChipPicker, type ChipOption } from '@/ui/chipPicker'
import { Input } from '@/ui/form'
import { Icon } from '@/ui/icon'

export type Picked = { kind: 'group' | 'person'; id: string } | null

export interface Ops {
  directory: Directory
  shared: boolean
  passwords: boolean
  picked: Picked
  pick: (picked: Picked) => void
  run: (call: Promise<Directory>) => Promise<Directory | null>
}

export function messageOf(error: unknown, fallback: string): string {
  return error instanceof ApiError && error.message ? error.message : fallback
}

export function personLabel(person: DirectoryPerson | undefined, me: string, t: T): string {
  if (!person) return t('directory.unnamed')
  return person.name.trim() || person.email.trim() || (person.id === me ? t('directory.you') : t('directory.unnamed'))
}

export function NameForm({ label, initial = '', submit, onCancel, onSave }: { label: string; initial?: string; submit: string; onCancel: () => void; onSave: (name: string) => void }) {
  const t = useT()
  const [name, setName] = useState(initial)
  const send = (e: FormEvent) => {
    e.preventDefault()
    if (name.trim()) onSave(name.trim())
  }
  return (
    <form onSubmit={send} className="flex flex-wrap items-center gap-2">
      <Input aria-label={label} placeholder={label} autoFocus autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} className="min-w-0 flex-1" />
      <Button type="submit" size="sm" variant="primary" disabled={!name.trim()}>{submit}</Button>
      <Button type="button" size="sm" variant="ghost" onClick={onCancel}>{t('directory.cancel')}</Button>
    </form>
  )
}

export function ConfirmRemove({ name, onRemove }: { name: string; onRemove: () => void }) {
  const t = useT()
  const [asking, setAsking] = useState(false)
  if (!asking) return <Button size="sm" variant="ghost" icon={<Icon name="trash" size={13} />} onClick={() => setAsking(true)}>{t('directory.remove')}</Button>
  return (
    <span className="flex items-center gap-1.5">
      <Button size="sm" variant="ghost" onClick={() => setAsking(false)}>{t('directory.cancel')}</Button>
      <Button size="sm" variant="danger" onClick={onRemove}>{t('directory.confirmRemove', { name })}</Button>
    </span>
  )
}

export function Picker({ label, options, onPick, leading }: { label: string; options: ChipOption[]; onPick: (value: string) => void; leading?: ReactNode }) {
  if (options.length === 0) return null
  return <ChipPicker<string> value="" options={options} onChange={onPick} label={label} placeholder={label} empty={label} look="field" size="sm" leading={leading ?? <Icon name="plus" size={13} />} />
}

export function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="space-y-2">
      <p className="text-sm font-medium text-muted">{title}</p>
      {children}
    </div>
  )
}

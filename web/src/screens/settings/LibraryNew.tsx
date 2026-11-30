import { type FormEvent, useState } from 'react'
import { errorText } from '@/api/store'
import { useT } from '@/i18n'
import { Button } from '@/ui/button'
import { Input, Textarea } from '@/ui/form'
import { askOnOpen, libraryApi, type LibraryItem } from './libraryData'

export function NewItemForm({ section, onCreated }: { section: string; onCreated: (item: LibraryItem) => void }) {
  const t = useT()
  const [name, setName] = useState('')
  const [wanted, setWanted] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    e.stopPropagation()
    if (!name.trim() || busy) return
    setBusy(true)
    setError(null)
    libraryApi
      .create(section, name.trim())
      .then((made) => {
        askOnOpen(made.path, wanted)
        onCreated(made)
      })
      .catch((failure: unknown) => setError(errorText(failure) || t('settings.lib_saveFailed')))
      .finally(() => setBusy(false))
  }
  return (
    <form onSubmit={submit} className="space-y-2.5">
      <Input autoFocus aria-label={t('settings.lib_name')} placeholder={t('settings.lib_name')} value={name} onChange={(e) => setName(e.target.value)} />
      <Textarea aria-label={t('settings.lib_describe')} placeholder={t('settings.lib_describe')} rows={3} value={wanted} onChange={(e) => setWanted(e.target.value)} className="resize-none text-sm" />
      {error && <p role="alert" className="text-sm text-danger-fg">{error}</p>}
      <Button type="submit" variant="primary" className="w-full" loading={busy} disabled={!name.trim()}>{t('settings.lib_create')}</Button>
    </form>
  )
}

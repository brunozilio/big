import { useState } from 'react'
import { api } from '@/api'
import type { ApplicationRepository, PlaceField, PlaceFound } from '@/api/contract'
import { errorText } from '@/api/store'
import { Button } from '@/ui/button'
import { Field, Input, Textarea } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { toast } from '@/ui/toast'
import { useT } from '@/i18n'
import { fieldText } from './applicationFacts'

type Edit = (change: (repository: ApplicationRepository) => ApplicationRepository) => void

const EDITABLE = ['lines', 'text', 'subfolder']

export function linesText(repository: ApplicationRepository, key: string): string {
  const value = repository[key]
  return Array.isArray(value) ? value.filter((line) => typeof line === 'string').join('\n') : fieldText(repository, key)
}

function blank(value: unknown): boolean {
  if (Array.isArray(value)) return value.every((line) => typeof line !== 'string' || line.trim() === '')
  return typeof value === 'string' ? value.trim() === '' : value === undefined || value === null
}

export function filledWith(repository: ApplicationRepository, found: PlaceFound): ApplicationRepository {
  const fresh = Object.entries(found.fields).filter(([key]) => blank(repository[key]))
  return { ...repository, ...Object.fromEntries(fresh), ...(found.kind ? { kind: found.kind } : {}) }
}

export function DeclaredInputs({ value, fields, edit }: { value: ApplicationRepository; fields: PlaceField[]; edit: Edit }) {
  const set = (key: string, next: unknown) => edit((r) => ({ ...r, [key]: next }))
  const shown = fields.filter((field) => EDITABLE.includes(field.type))
  if (shown.length === 0) return null
  return (
    <div className="grid gap-4 sm:grid-cols-2">
      {shown.map((field) => (
        <Field key={field.key} label={field.label}>
          {field.type === 'lines' ? (
            <Textarea aria-label={field.label} rows={2} className="font-mono text-sm" value={linesText(value, field.key)} onChange={(e) => set(field.key, e.target.value.split('\n'))} placeholder={field.placeholder} />
          ) : (
            <Input aria-label={field.label} className="font-mono text-sm" value={fieldText(value, field.key)} onChange={(e) => set(field.key, e.target.value)} placeholder={field.placeholder} />
          )}
        </Field>
      ))}
    </div>
  )
}

export function DiscoverButton({ directory, onFound }: { directory: string; onFound: (found: PlaceFound) => void }) {
  const t = useT()
  const [busy, setBusy] = useState(false)
  const run = () => {
    setBusy(true)
    api()
      .discoverPlace(directory)
      .then((found) => {
        const nothing = !found.kind && Object.keys(found.fields).length === 0 && found.variables.length === 0
        if (nothing) toast.success(t('settings.app_discoverNothing'))
        onFound(found)
      })
      .catch((e: unknown) => toast.error(errorText(e)))
      .finally(() => setBusy(false))
  }
  return <Button variant="secondary" size="sm" loading={busy} disabled={busy || !directory} icon={<Icon name="sparkles" size={15} />} onClick={run}>{t('settings.app_discover')}</Button>
}

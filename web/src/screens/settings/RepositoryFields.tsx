import { useEffect, useRef, useState, type ClipboardEvent } from 'react'
import { api } from '@/api'
import type { ApplicationRepository, RepositoryField, RepositoryFound } from '@/api/contract'
import { errorText } from '@/api/store'
import { Button, IconButton } from '@/ui/button'
import { Field, Input } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { toast } from '@/ui/toast'
import { useT } from '@/i18n'
import { fieldText } from './applicationFacts'

type Edit = (change: (repository: ApplicationRepository) => ApplicationRepository) => void

const EDITABLE = ['lines', 'text', 'subfolder']

export function linesOf(repository: ApplicationRepository, key: string): string[] {
  const value = repository[key]
  if (Array.isArray(value)) return value.filter((line) => typeof line === 'string')
  return fieldText(repository, key).split('\n').filter(Boolean)
}

function LinesField({ field, value, onChange }: { field: RepositoryField; value: string[]; onChange: (next: string[]) => void }) {
  const t = useT()
  const rows = value.length > 0 ? value : ['']
  const box = useRef<HTMLDivElement>(null)
  const [wanted, setWanted] = useState(-1)
  useEffect(() => {
    if (wanted < 0) return
    box.current?.querySelectorAll('input')[wanted]?.focus()
    setWanted(-1)
  }, [wanted])
  const add = (at: number) => {
    onChange([...rows.slice(0, at), '', ...rows.slice(at)])
    setWanted(at)
  }
  const pasted = (event: ClipboardEvent, at: number) => {
    const lines = event.clipboardData.getData('text').split('\n').map((line) => line.trim()).filter(Boolean)
    if (lines.length < 2) return
    event.preventDefault()
    onChange([...rows.slice(0, at), ...(rows[at].trim() ? [rows[at]] : []), ...lines, ...rows.slice(at + 1)])
  }
  return (
    <div ref={box} role="group" aria-label={field.label} className="space-y-2">
      <span className="block text-base font-medium text-fg">{field.label}</span>
      {rows.map((line, at) => (
        <div key={at} className="flex items-center gap-1.5">
          <Input
            aria-label={`${field.label} ${at + 1}`}
            className="min-w-0 flex-1 font-mono text-sm"
            value={line}
            placeholder={field.placeholder}
            onChange={(e) => onChange(rows.map((row, i) => (i === at ? e.target.value : row)))}
            onPaste={(e) => pasted(e, at)}
            onKeyDown={(e) => {
              if (e.key !== 'Enter' || e.nativeEvent.isComposing) return
              e.preventDefault()
              add(at + 1)
            }}
          />
          {(rows.length > 1 || line) && <IconButton tooltip={t('settings.app_removeLine')} size="sm" onClick={() => onChange(rows.filter((_, i) => i !== at))}><Icon name="trash" size={15} /></IconButton>}
        </div>
      ))}
      <Button variant="ghost" size="sm" icon={<Icon name="plus" size={15} />} onClick={() => add(rows.length)}>{t('settings.app_addLine')}</Button>
    </div>
  )
}

function blank(value: unknown): boolean {
  if (Array.isArray(value)) return value.every((line) => typeof line !== 'string' || line.trim() === '')
  return typeof value === 'string' ? value.trim() === '' : value === undefined || value === null
}

export function filledWith(repository: ApplicationRepository, found: RepositoryFound): ApplicationRepository {
  const fresh = Object.entries(found.fields).filter(([key]) => blank(repository[key]))
  return { ...repository, ...Object.fromEntries(fresh), ...(found.kind ? { kind: found.kind } : {}) }
}

export function DeclaredInputs({ value, fields, edit }: { value: ApplicationRepository; fields: RepositoryField[]; edit: Edit }) {
  const set = (key: string, next: unknown) => edit((r) => ({ ...r, [key]: next }))
  const shown = fields.filter((field) => EDITABLE.includes(field.type))
  if (shown.length === 0) return null
  return (
    <div className="grid gap-4 sm:grid-cols-2">
      {shown.map((field) =>
        field.type === 'lines' ? (
          <LinesField key={field.key} field={field} value={linesOf(value, field.key)} onChange={(next) => set(field.key, next)} />
        ) : (
          <Field key={field.key} label={field.label}>
            <Input aria-label={field.label} className="font-mono text-sm" value={fieldText(value, field.key)} onChange={(e) => set(field.key, e.target.value)} placeholder={field.placeholder} />
          </Field>
        ),
      )}
    </div>
  )
}

export function DiscoverButton({ directory, onFound }: { directory: string; onFound: (found: RepositoryFound) => void }) {
  const t = useT()
  const [busy, setBusy] = useState(false)
  const run = () => {
    setBusy(true)
    api()
      .discoverRepository(directory)
      .then((found) => {
        const nothing = !found.kind && Object.keys(found.fields).length === 0 && found.variables.length === 0
        if (nothing) toast.success(t('settings.app_discoverNothing'))
        onFound(found)
      })
      .catch((e: unknown) => toast.error(errorText(e)))
      .finally(() => setBusy(false))
  }
  return <Button variant="ghost" size="sm" loading={busy} disabled={busy || !directory} icon={<Icon name="sparkles" size={15} />} onClick={run}>{t('settings.app_discover')}</Button>
}

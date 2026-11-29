import { useState } from 'react'
import { api } from '@/api'
import { ApiError } from '@/api/http'
import type { AiPreview, AiRouting } from '@/api/settingsContract'
import { useStore } from '@/api/store'
import { Button } from '@/ui/button'
import { Card } from '@/ui/display'
import { Select } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { accountName, ALL_ROLES } from './aiRules'

const NO_APPLICATION = '*'

function Outcome({ preview, routing }: { preview: AiPreview; routing: AiRouting }) {
  const t = useT()
  const rule = preview.rule === null ? null : (routing.rules.find((r) => r.id === preview.rule)?.name ?? preview.rule)
  return (
    <div role="status" className="mt-4 space-y-3 border-t pt-4">
      {rule !== null && <p className="text-sm text-fg2">{t('routing.previewWinner')} <span className="font-medium text-fg">{rule}</span></p>}
      {preview.refusal && (
        <p className="flex items-start gap-1.5 rounded-control bg-warning-soft px-3 py-2 text-sm text-warning-fg">
          <Icon name="alert" size={14} className="mt-0.5 shrink-0" />
          {preview.refusal}
        </p>
      )}
      {preview.accounts.length > 0 && (
        <ol aria-label={t('routing.previewAccounts')} className="space-y-1">
          {preview.accounts.map((ref, at) => (
            <li key={ref} className="flex items-center gap-2.5 text-sm">
              <span className="w-16 shrink-0 text-xs font-medium text-muted">{at === 0 ? t('routing.primary') : t('routing.fallbackN', { n: at })}</span>
              <span className="min-w-0 truncate text-fg">{accountName(ref, routing)}</span>
            </li>
          ))}
        </ol>
      )}
      {preview.skipped.length > 0 && (
        <div>
          <p className="mb-1 text-xs font-medium text-muted">{t('routing.previewSkipped')}</p>
          <ul aria-label={t('routing.previewSkipped')} className="space-y-1">
            {preview.skipped.map((skip) => (
              <li key={skip.ref} className="text-sm text-muted">
                <span className="text-fg2 line-through decoration-faint">{accountName(skip.ref, routing)}</span>
                {' · '}
                {skip.reason}
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  )
}

export function AiPreviewPanel({ routing, dirty }: { routing: AiRouting; dirty: boolean }) {
  const t = useT()
  const applications = useStore((s) => s.applications ?? [])
  const [person, setPerson] = useState(routing.subjects.people[0]?.id ?? '')
  const [role, setRole] = useState(ALL_ROLES)
  const [application, setApplication] = useState(NO_APPLICATION)
  const [preview, setPreview] = useState<AiPreview | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const run = () => {
    setBusy(true)
    setError(null)
    api()
      .previewAiRouting({ person, role: role === ALL_ROLES ? null : role, ...(application === NO_APPLICATION ? {} : { application }) })
      .then(setPreview)
      .catch((e: unknown) => setError(e instanceof ApiError && e.status === 400 ? e.message : t('routing.previewFailed')))
      .finally(() => setBusy(false))
  }
  const people = routing.subjects.people.map((p) => ({ value: p.id, label: p.name }))
  const roles = [{ value: ALL_ROLES, label: t('routing.anyRole') }, ...routing.roles.map((r) => ({ value: r.key, label: r.label }))]
  const apps = [{ value: NO_APPLICATION, label: t('routing.anyApplication') }, ...applications.map((a) => ({ value: a.id, label: a.name }))]
  return (
    <section aria-labelledby="ai-preview" className="mt-10">
      <h2 id="ai-preview" className="mb-1 text-base font-medium text-fg">{t('routing.preview')}</h2>
      <p className="mb-3 text-sm text-muted text-pretty">{dirty ? t('routing.previewDirty') : t('routing.previewHint')}</p>
      <Card className="px-4 py-4">
        <div className="flex flex-wrap items-end gap-2.5">
          <Select size="sm" label={t('routing.previewPerson')} placeholder={t('routing.previewPerson')} value={person} options={people} onValueChange={setPerson} />
          <Select size="sm" label={t('routing.role')} value={role} options={roles} onValueChange={setRole} />
          <Select size="sm" label={t('routing.previewApplication')} value={application} options={apps} onValueChange={setApplication} />
          <Button size="sm" variant="primary" className="ml-auto" disabled={!person} loading={busy} onClick={run}>{t('routing.previewRun')}</Button>
        </div>
        {error && <p role="alert" className="mt-3 text-sm text-danger-fg">{error}</p>}
        {preview && <Outcome preview={preview} routing={routing} />}
      </Card>
    </section>
  )
}

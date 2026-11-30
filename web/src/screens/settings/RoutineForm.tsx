import { useState } from 'react'
import { api } from '@/api'
import { type Routine, type RoutineDraft, type RoutineStarter, draftOf, emptyRoutine, fromStarter } from '@/api/routines'
import { Button } from '@/ui/button'
import { Card } from '@/ui/display'
import { Field, Input } from '@/ui/form'
import { useT } from '@/i18n'

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e))

const dayOf = (ms: number | null) => (ms === null ? '' : new Date(ms).toISOString().slice(0, 10))

const msOf = (day: string, end: boolean) => (day ? Date.parse(`${day}T${end ? '23:59:59' : '00:00:00'}Z`) : null)

export function StarterList({ starters, onPick }: { starters: RoutineStarter[]; onPick: (starter: RoutineStarter) => void }) {
  const t = useT()
  if (starters.length === 0) return null
  return (
    <div className="mb-4">
      <p className="mb-2 text-sm text-muted">{t('settings.rt_starters')}</p>
      <div className="flex flex-wrap gap-2">
        {starters.map((starter) => (
          <Button key={starter.id} size="sm" variant="soft" title={starter.description} onClick={() => onPick(starter)}>
            {starter.title}
          </Button>
        ))}
      </div>
    </div>
  )
}

function useInterpret(setDraft: (change: (draft: RoutineDraft) => RoutineDraft) => void) {
  const [summary, setSummary] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const run = (text: string) => {
    setError(null)
    api()
      .interpretRoutine(text)
      .then(({ interpreted }) => {
        setSummary(interpreted.summary)
        setDraft((draft) => ({ ...draft, cron: interpreted.cron, zone: interpreted.zone ?? draft.zone, businessDays: interpreted.businessDays }))
      })
      .catch((e) => {
        setSummary(null)
        setError(errorText(e))
      })
  }
  return { summary, error, run, clear: () => setSummary(null) }
}

export function RoutineForm({ editing, starters, interprets, onSaved, onClose }: { editing: Routine | null; starters: RoutineStarter[]; interprets: boolean; onSaved: (routine: Routine) => void; onClose: () => void }) {
  const t = useT()
  const [draft, setDraft] = useState<RoutineDraft>(() => (editing ? draftOf(editing) : emptyRoutine()))
  const [text, setText] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const told = useInterpret(setDraft)
  const set = (change: Partial<RoutineDraft>) => setDraft((before) => ({ ...before, ...change }))
  const pick = (starter: RoutineStarter) => {
    setDraft(fromStarter(starter))
    setText(starter.text)
    told.clear()
  }
  const save = () => {
    setSaving(true)
    setError(null)
    const sent = editing ? api().saveRoutine(editing.id, editing.version, draft) : api().createRoutine(draft)
    sent.then(onSaved).catch((e) => setError(errorText(e))).finally(() => setSaving(false))
  }
  return (
    <Card className="mb-6 p-5">
      {!editing && <StarterList starters={starters} onPick={pick} />}
      {interprets && <div className="mb-4 flex items-end gap-2">
        <div className="flex-1">
          <Field label={t('settings.rt_when')}>
            <Input value={text} placeholder={t('settings.rt_whenHint')} onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && told.run(text)} />
          </Field>
        </div>
        <Button onClick={() => told.run(text)} disabled={!text.trim()}>{t('settings.rt_interpret')}</Button>
      </div>}
      {told.error && <p role="alert" className="-mt-2 mb-4 text-sm text-danger-fg">{told.error}</p>}
      {told.summary && <p className="-mt-2 mb-4 text-sm text-fg2">{t('settings.rt_confirm', { summary: told.summary })}</p>}
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label={t('settings.rt_cron')}><Input className="font-mono" value={draft.cron} onChange={(e) => set({ cron: e.target.value })} /></Field>
        <Field label={t('settings.rt_zone')}><Input value={draft.zone} onChange={(e) => set({ zone: e.target.value })} /></Field>
        <Field label={t('settings.rt_title')}><Input value={draft.title} onChange={(e) => set({ title: e.target.value })} /></Field>
        <Field label={t('settings.rt_workflow')}><Input value={draft.workflow} onChange={(e) => set({ workflow: e.target.value })} /></Field>
        <Field label={t('settings.rt_from')}><Input type="date" value={dayOf(draft.from)} onChange={(e) => set({ from: msOf(e.target.value, false) })} /></Field>
        <Field label={t('settings.rt_until')}><Input type="date" value={dayOf(draft.until)} onChange={(e) => set({ until: msOf(e.target.value, true) })} /></Field>
      </div>
      {draft.businessDays && <p className="mt-3 text-sm text-muted">{t('settings.rt_businessDays')}</p>}
      {error && <p role="alert" className="mt-3 text-sm text-danger-fg">{error}</p>}
      <div className="mt-5 flex justify-end gap-2">
        <Button variant="ghost" onClick={onClose}>{t('settings.rt_close')}</Button>
        <Button variant="primary" loading={saving} disabled={!draft.cron.trim() || !draft.workflow.trim()} onClick={save}>
          {editing ? t('settings.save') : t('settings.rt_create')}
        </Button>
      </div>
    </Card>
  )
}

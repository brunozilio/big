import { useState } from 'react'
import { api } from '@/api'
import type { Routine, RoutineStatus } from '@/api/routines'
import { useLoad } from '@/api/store'
import { Button } from '@/ui/button'
import { Badge, Card, EmptyState, ListSkeleton } from '@/ui/display'
import { pageTitleClass } from '@/ui/layout'
import { formatDate, useT } from '@/i18n'
import { RoutineForm } from './RoutineForm'

const TONES: Record<RoutineStatus, 'success' | 'neutral' | 'danger' | 'info' | 'outline'> = {
  active: 'success',
  fulfilled: 'info',
  failed: 'danger',
  canceled: 'neutral',
  updated: 'outline',
}

function StatusBadge({ status }: { status: RoutineStatus }) {
  const t = useT()
  return <Badge tone={TONES[status]}>{t(`settings.rt_status_${status}`)}</Badge>
}

function Row({ routine, onEdit, onCancel }: { routine: Routine; onEdit: () => void; onCancel: () => void }) {
  const t = useT()
  const closed = routine.status === 'canceled'
  return (
    <li className="px-4 py-3">
      <div className="flex flex-wrap items-center gap-2">
        <p className="min-w-0 flex-1 truncate font-medium text-fg">{routine.title || routine.workflow}</p>
        <StatusBadge status={routine.status} />
      </div>
      <p className="mt-1 text-sm text-fg2">
        <code className="font-mono">{routine.cron}</code> · {routine.zone} · {routine.workflow}
        {routine.until !== null && ` · ${t('settings.rt_untilDay', { day: formatDate(routine.until, { timeZone: 'UTC' }) })}`}
      </p>
      {routine.status === 'failed' && routine.reason && <p className="mt-1 text-sm text-danger-fg">{routine.reason}</p>}
      {!closed && (
        <div className="mt-2 flex gap-1">
          <Button size="sm" variant="ghost" onClick={onEdit}>{t('settings.rt_edit')}</Button>
          <Button size="sm" variant="ghost" onClick={onCancel}>{t('settings.rt_cancel')}</Button>
        </div>
      )}
    </li>
  )
}

export function RoutinesView() {
  const t = useT()
  const [nonce, setNonce] = useState(0)
  const [editing, setEditing] = useState<Routine | 'new' | null>(null)
  const [error, setError] = useState<string | null>(null)
  const listed = useLoad(() => api().routines(), [nonce])
  const start = useLoad(() => api().routineStart(), [])
  const refresh = () => setNonce((n) => n + 1)
  const cancel = (id: string) => api().cancelRoutine(id).then(refresh).catch((e) => setError(e instanceof Error ? e.message : String(e)))
  const routines = listed.data?.routines ?? []
  return (
    <div>
      <div className="mb-6 flex flex-wrap items-end justify-between gap-4">
        <h1 className={pageTitleClass}>{t('settings.rt_title_page')}</h1>
        {editing === null && <Button variant="primary" onClick={() => setEditing('new')}>{t('settings.rt_new')}</Button>}
      </div>
      {editing !== null && (
        <RoutineForm
          key={editing === 'new' ? 'new' : `${editing.id}:${editing.version}`}
          editing={editing === 'new' ? null : editing}
          starters={start.data?.starters ?? []}
          interprets={start.data?.interprets ?? false}
          onSaved={() => {
            setEditing(null)
            refresh()
          }}
          onClose={() => setEditing(null)}
        />
      )}
      {(error ?? listed.error) && <p role="alert" className="mb-4 text-sm text-danger-fg">{error ?? listed.error}</p>}
      {listed.loading && !listed.data ? (
        <ListSkeleton rows={3} label={t('settings.rt_title_page')} />
      ) : routines.length === 0 ? (
        <EmptyState size="inline" title={t('settings.rt_empty')} />
      ) : (
        <Card className="p-0">
          <ul aria-label={t('settings.rt_title_page')} className="divide-y">
            {routines.map((routine) => (
              <Row key={routine.id} routine={routine} onEdit={() => setEditing(routine)} onCancel={() => cancel(routine.id)} />
            ))}
          </ul>
        </Card>
      )}
    </div>
  )
}

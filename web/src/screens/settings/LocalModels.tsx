import { useCallback, useEffect, useState } from 'react'
import { api } from '@/api'
import type { Provider } from '@/api/contract'
import type { LocalModel } from '@/api/settingsContract'
import { errorText, useStore } from '@/api/store'
import { Button } from '@/ui/button'
import { cn } from '@/ui/cn'
import { ProgressBar } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { Dialog, Menu, MenuContent, MenuItem, MenuTrigger } from '@/ui/overlay'
import { type T, useLanguage, useT } from '@/i18n'

const REFRESH_MS = 1500
const RUNNING_MS = 5000

export interface LocalActions {
  resume: (model: LocalModel) => Promise<void>
  remove: (model: LocalModel) => Promise<void>
}

export function useLocalModels(): { locals: LocalModel[]; actions: LocalActions } {
  const connections = useStore((s) => s.connections)
  const [locals, setLocals] = useState<LocalModel[]>([])
  const load = useCallback(() => api().localModels().then((found) => setLocals(found.locals)), [])
  useEffect(() => {
    load().catch(() => setLocals([]))
  }, [connections, load])
  const any = locals.length > 0
  const installing = locals.some((m) => m.state === 'installing')
  useEffect(() => {
    if (!any) return
    const timer = setInterval(() => void load().catch(() => undefined), installing ? REFRESH_MS : RUNNING_MS)
    return () => clearInterval(timer)
  }, [any, installing, load])
  const resume = (m: LocalModel) => api().resumeLocalModel(m.provider, m.key).then((found) => setLocals(found.locals))
  const remove = (m: LocalModel) => api().removeLocalModel(m.provider, m.key).then(load)
  return { locals, actions: { resume, remove } }
}

export function percentOf(m: LocalModel): number {
  return m.total ? Math.min(100, Math.floor((100 * m.received) / m.total)) : 0
}

export function sizeText(bytes: number, language: string): string {
  const units = ['byte', 'kilobyte', 'megabyte', 'gigabyte', 'terabyte']
  const at = Math.min(units.length - 1, bytes > 0 ? Math.floor(Math.log10(bytes) / 3) : 0)
  return new Intl.NumberFormat(language, { style: 'unit', unit: units[at], unitDisplay: 'short', maximumFractionDigits: at > 1 ? 1 : 0 }).format(bytes / 1000 ** at)
}

function hintOf(m: LocalModel, t: T, language: string): string {
  const size = (bytes: number) => sizeText(bytes, language)
  if (m.state === 'installed') return [m.detail, m.bytes ? size(m.bytes) : ''].filter(Boolean).join(' · ')
  const got = m.total ? t('routing.local_sizeOf', { received: size(m.received), total: size(m.total) }) : size(m.received)
  return [m.detail, got].filter(Boolean).join(' · ')
}

function Running({ run }: { run: LocalModel['run'] }) {
  const t = useT()
  const dot = run === null ? 'bg-line-strong' : run === 'starting' ? 'bg-warning' : 'bg-success'
  return (
    <span className="flex shrink-0 items-center gap-1.5 text-sm text-muted">
      <span aria-hidden className={cn('size-1.5 rounded-full', dot)} />
      {t(run === null ? 'routing.local_off' : `routing.local_${run}`)}
    </span>
  )
}

function State({ model: m, busy, onResume }: { model: LocalModel; busy: boolean; onResume: () => void }) {
  const t = useT()
  if (m.state === 'installed') return <Running run={m.run} />
  if (m.state === 'installing') return <span className="shrink-0 text-sm tabular-nums text-muted">{t('routing.local_percent', { n: percentOf(m) })}</span>
  const again = m.state === 'failed' || m.reason !== null
  return (
    <Button size="sm" variant="secondary" loading={busy} aria-label={t(again ? 'routing.local_retryNamed' : 'routing.local_resumeNamed', { name: m.name })} onClick={onResume}>
      {t(again ? 'routing.local_retry' : 'routing.local_resume')}
    </Button>
  )
}

function RemoveDialog({ model: m, open, onOpen, onRemove }: { model: LocalModel; open: boolean; onOpen: (open: boolean) => void; onRemove: () => void }) {
  const t = useT()
  const installing = m.state === 'installing'
  const footer = (
    <>
      <Button variant="ghost" onClick={() => onOpen(false)}>{t('settings.cancel')}</Button>
      <Button variant="danger" onClick={onRemove}>{t('routing.remove')}</Button>
    </>
  )
  return (
    <Dialog open={open} onOpenChange={onOpen} size="sm" title={t(installing ? 'routing.local_cancelNamed' : 'routing.removeNamed', { name: m.name })} footer={footer}>
      <p className="text-base text-muted">{t('routing.local_removeText')}</p>
    </Dialog>
  )
}

function LocalRow({ model: m, actions }: { model: LocalModel; actions: LocalActions }) {
  const t = useT()
  const language = useLanguage()
  const [busy, setBusy] = useState(false)
  const [asking, setAsking] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const run = (work: Promise<void>) => {
    setBusy(true)
    setError(null)
    work.catch((e: unknown) => setError(errorText(e))).finally(() => setBusy(false))
  }
  const trouble = error ?? (m.state === 'installing' || m.state === 'installed' ? null : m.reason)
  const installing = m.state === 'installing'
  const unfinished = m.state !== 'installed'
  return (
    <li data-local={m.key} className="px-2 py-1.5">
      <div className="flex items-center gap-2.5">
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm text-fg">{m.name}</p>
          <p className="truncate text-xs text-muted">{hintOf(m, t, language)}</p>
        </div>
        <State model={m} busy={busy} onResume={() => run(actions.resume(m))} />
        <Menu>
          <MenuTrigger aria-label={t('routing.local_more', { name: m.name })} className="flex size-7 shrink-0 items-center justify-center rounded-control-sm text-muted hover:bg-active hover:text-fg"><Icon name="more" size={15} /></MenuTrigger>
          <MenuContent align="end">
            <MenuItem danger icon={<Icon name="trash" size={14} />} onSelect={() => setAsking(true)}>{t(installing ? 'routing.local_cancel' : 'routing.remove')}</MenuItem>
          </MenuContent>
        </Menu>
      </div>
      {unfinished && (
        <div role="progressbar" aria-label={t('routing.local_progressOf', { name: m.name })} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percentOf(m)} className={cn('mt-2', !installing && 'opacity-60')}>
          <ProgressBar value={percentOf(m)} tone="info" />
        </div>
      )}
      {trouble && <p data-trouble title={trouble} className="mt-1.5 line-clamp-2 text-xs text-danger-fg">{trouble}</p>}
      <RemoveDialog model={m} open={asking} onOpen={setAsking} onRemove={() => {
        setAsking(false)
        run(actions.remove(m))
      }} />
    </li>
  )
}

export function LocalRows({ provider, locals, actions }: { provider: Provider; locals: LocalModel[]; actions: LocalActions }) {
  const t = useT()
  if (locals.length === 0) return null
  return (
    <ul aria-label={t('routing.local_locals', { name: provider.name })} className="mt-1 border-t pt-1">
      {locals.map((m) => <LocalRow key={m.key} model={m} actions={actions} />)}
    </ul>
  )
}

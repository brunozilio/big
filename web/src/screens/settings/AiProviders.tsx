import { useEffect, useState } from 'react'
import { api } from '@/api'
import { ApiError } from '@/api/http'
import type { AiPool, AiRouting } from '@/api/settingsContract'
import { useStore } from '@/api/store'
import { Button } from '@/ui/button'
import { cn } from '@/ui/cn'
import { ListSkeleton } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { AccountsSection } from './AiAccounts'
import { PoolsSection } from './AiPools'
import { RuleList } from './AiRuleList'
import { blankRule, changeOf, type Draft, draftOf, isDirty } from './aiRules'

type Loaded = { state: 'loading' } | { state: 'denied' } | { state: 'failed' } | { state: 'ready'; routing: AiRouting }

function useRouting() {
  const connections = useStore((s) => s.connections)
  const [loaded, setLoaded] = useState<Loaded>({ state: 'loading' })
  useEffect(() => {
    let alive = true
    api()
      .aiRouting()
      .then((routing) => alive && setLoaded((before) => (before.state === 'ready' ? { state: 'ready', routing: { ...before.routing, accounts: routing.accounts } } : { state: 'ready', routing })))
      .catch((e: unknown) => alive && setLoaded((before) => (before.state === 'ready' ? before : { state: e instanceof ApiError && e.status === 403 ? 'denied' : 'failed' })))
    return () => {
      alive = false
    }
  }, [connections])
  const ready = loaded.state === 'ready'
  useEffect(() => {
    if (!ready) return
    let alive = true
    const refresh = async () => {
      await api().usageLimits()
      const { accounts } = await api().aiRouting()
      if (alive) setLoaded((before) => (before.state === 'ready' ? { state: 'ready', routing: { ...before.routing, accounts } } : before))
    }
    refresh().catch(() => undefined)
    return () => {
      alive = false
    }
  }, [ready])
  return { loaded, saved: (routing: AiRouting) => setLoaded({ state: 'ready', routing }) }
}

function failure(e: unknown, fallback: string): string {
  return e instanceof ApiError && (e.status === 400 || e.status === 409) ? e.message : fallback
}

function SaveBar({ dirty, busy, error, onDiscard, onSave }: { dirty: boolean; busy: boolean; error: string | null; onDiscard: () => void; onSave: () => void }) {
  const t = useT()
  return (
    <div className={cn('-mx-1 space-y-2 rounded-card px-4 py-3', (dirty || error) && 'sticky bottom-0 z-10 bg-surface shadow-pop')}>
      {error && <p role="alert" className="flex items-start gap-1.5 text-sm text-danger-fg"><Icon name="alert" size={14} className="mt-0.5 shrink-0" />{error}</p>}
      <div className="flex items-center justify-end gap-2">
        {dirty && <span className="mr-auto text-sm text-muted">{t('routing.unsaved')}</span>}
        <Button size="sm" variant="ghost" disabled={!dirty || busy} onClick={onDiscard}>{t('routing.discard')}</Button>
        <Button size="sm" variant="primary" disabled={!dirty} loading={busy} onClick={onSave}>{t('routing.save')}</Button>
      </div>
    </div>
  )
}

function RulesSection({ draft, routing, onChange }: { draft: Draft; routing: AiRouting; onChange: (draft: Draft) => void }) {
  const t = useT()
  const [open, setOpen] = useState<string | null>(null)
  const add = () => {
    const rule = blankRule(routing)
    onChange({ ...draft, rules: [rule, ...draft.rules] })
    setOpen(rule.id)
  }
  return (
    <section aria-labelledby="ai-rules">
      <div className="mb-3 flex items-center gap-3">
        <h2 id="ai-rules" className="flex-1 text-base font-medium text-fg">{t('routing.rules')}</h2>
        <Button size="sm" icon={<Icon name="plus" size={14} />} onClick={add}>{t('routing.addRule')}</Button>
      </div>
      <RuleList rules={draft.rules} routing={routing} pools={draft.pools} open={open} onOpen={setOpen} onChange={(rules) => onChange({ ...draft, rules })} />
    </section>
  )
}

function Routing({ routing, onSaved, onConnect }: { routing: AiRouting; onSaved: (routing: AiRouting) => void; onConnect: (provider: string) => void }) {
  const t = useT()
  const [draft, setDraft] = useState<Draft>(() => draftOf(routing))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const dirty = isDirty(draft, routing)
  const change = (next: Draft) => {
    setDraft(next)
    setError(null)
  }
  const pools = (next: AiPool[], dropped?: string) => change({ ...draft, pools: next, rules: dropped ? draft.rules.map((r) => ({ ...r, use: r.use.filter((ref) => !('pool' in ref) || ref.pool !== dropped) })) : draft.rules })
  const save = () => {
    setBusy(true)
    setError(null)
    api()
      .saveAiRouting({ ...changeOf(draft), version: routing.version })
      .then((next) => {
        onSaved(next)
        setDraft(draftOf(next))
      })
      .catch((e: unknown) => {
        setError(failure(e, t('routing.saveFailed')))
        if (e instanceof ApiError && e.status === 409) api().aiRouting().then(onSaved).catch(() => undefined)
      })
      .finally(() => setBusy(false))
  }
  return (
    <>
      <AccountsSection accounts={routing.accounts} onConnect={onConnect} />
      <PoolsSection pools={draft.pools} routing={routing} onChange={pools} />
      <RulesSection draft={draft} routing={routing} onChange={change} />
      <SaveBar dirty={dirty} busy={busy} error={error} onDiscard={() => change(draftOf(routing))} onSave={save} />
    </>
  )
}

export function AiProvidersView({ onConnect }: { onConnect: (provider: string) => void }) {
  const t = useT()
  const { loaded, saved } = useRouting()
  if (loaded.state === 'ready') {
    return (
      <div className="space-y-10">
        <Routing routing={loaded.routing} onSaved={saved} onConnect={onConnect} />
      </div>
    )
  }
  return (
    <div className="space-y-10">
      <AccountsSection accounts={null} onConnect={onConnect} />
      {loaded.state === 'loading' && <ListSkeleton rows={3} />}
      {loaded.state === 'denied' && <p role="alert" className="text-sm text-muted">{t('routing.denied')}</p>}
      {loaded.state === 'failed' && <p role="alert" className="text-sm text-danger-fg">{t('routing.loadFailed')}</p>}
    </div>
  )
}

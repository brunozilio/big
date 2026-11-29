import { useEffect, useState } from 'react'
import { api } from '@/api'
import type { Connection, Provider } from '@/api/contract'
import { ApiError } from '@/api/http'
import type { AiRouting, AiRule } from '@/api/settingsContract'
import { useStore } from '@/api/store'
import { Button } from '@/ui/button'
import { GridSkeleton, ListSkeleton } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { accountsOf, ConnectionCard } from './ConnectionCard'
import { AiPreviewPanel } from './AiPreview'
import { RuleList } from './AiRuleList'
import { blankRule } from './aiRules'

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
  return { loaded, saved: (routing: AiRouting) => setLoaded({ state: 'ready', routing }) }
}

function AccountNotes({ accounts }: { accounts: Connection[] }) {
  const t = useT()
  const noted = accounts.filter((a) => a.status !== 'ok')
  if (noted.length === 0) return null
  return (
    <ul className="mt-1.5 space-y-1 px-1">
      {noted.map((a) => (
        <li key={a.id} className="flex gap-1.5 text-sm text-muted">
          <Icon name="alert" size={14} className={a.status === 'blocked' ? 'mt-0.5 shrink-0 text-warning-fg' : 'mt-0.5 shrink-0 text-danger-fg'} />
          <span className="min-w-0">
            <span className="font-medium text-fg2">{a.label}</span>
            {' · '}
            {a.reason ?? (a.status === 'blocked' ? t('settings.notUsedHere') : t('routing.accountFailing'))}
          </span>
        </li>
      ))}
    </ul>
  )
}

function AccountsSection({ onConnect }: { onConnect: (provider: string) => void }) {
  const t = useT()
  const data = useStore((s) => s.connections)
  if (!data) return <GridSkeleton groups={1} />
  const providers = data.providers.filter((p: Provider) => p.ai)
  return (
    <section aria-labelledby="ai-accounts">
      <h2 id="ai-accounts" className="mb-1 text-base font-medium text-fg">{t('routing.accounts')}</h2>
      <p className="mb-3 text-sm text-muted text-pretty">{t('routing.accountsHint')}</p>
      {providers.length === 0 ? (
        <p className="text-sm text-muted">{t('routing.noProviders')}</p>
      ) : (
        <div className="grid gap-2.5 sm:grid-cols-2 md:grid-cols-1 lg:grid-cols-2">
          {providers.map((p) => {
            const accounts = accountsOf(p, data.connections)
            return (
              <div key={p.key} data-ai-provider={p.key}>
                <ConnectionCard provider={p} accounts={accounts} onConnect={onConnect} />
                <AccountNotes accounts={accounts} />
              </div>
            )
          })}
        </div>
      )}
    </section>
  )
}

function Precedence() {
  const t = useT()
  return (
    <div className="mb-3 flex gap-2.5 rounded-card bg-inset px-3.5 py-3 text-sm text-fg2">
      <Icon name="info" size={16} className="mt-0.5 shrink-0 text-muted" />
      <p className="text-pretty">{t('routing.precedence')}</p>
    </div>
  )
}

function failure(e: unknown, fallback: string): string {
  return e instanceof ApiError && e.status === 400 ? e.message : fallback
}

function RoutingSection({ routing, onSaved }: { routing: AiRouting; onSaved: (routing: AiRouting) => void }) {
  const t = useT()
  const [draft, setDraft] = useState<AiRule[]>(routing.rules)
  const [open, setOpen] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const dirty = JSON.stringify(draft) !== JSON.stringify(routing.rules)
  const change = (rules: AiRule[]) => {
    setDraft(rules)
    setError(null)
  }
  const add = () => {
    const rule = blankRule(t('routing.newRuleName', { n: draft.length + 1 }))
    change([rule, ...draft])
    setOpen(rule.id)
  }
  const save = () => {
    setBusy(true)
    setError(null)
    api()
      .saveAiRouting(draft)
      .then((next) => {
        onSaved(next)
        setDraft(next.rules)
      })
      .catch((e: unknown) => setError(failure(e, t('routing.saveFailed'))))
      .finally(() => setBusy(false))
  }
  return (
    <section aria-labelledby="ai-rules">
      <div className="mb-1 flex items-center gap-3">
        <h2 id="ai-rules" className="flex-1 text-base font-medium text-fg">{t('routing.rules')}</h2>
        <Button size="sm" icon={<Icon name="plus" size={14} />} onClick={add}>{t('routing.addRule')}</Button>
      </div>
      <p className="mb-3 text-sm text-muted text-pretty">{t('routing.rulesHint')}</p>
      <Precedence />
      <RuleList rules={draft} routing={routing} open={open} onOpen={setOpen} onChange={change} />
      {error && <p role="alert" className="mt-3 flex items-start gap-1.5 text-sm text-danger-fg"><Icon name="alert" size={14} className="mt-0.5 shrink-0" />{error}</p>}
      <div className="mt-3 flex items-center justify-end gap-2">
        {dirty && <span className="mr-auto text-sm text-muted">{t('routing.unsaved')}</span>}
        <Button size="sm" variant="ghost" disabled={!dirty || busy} onClick={() => change(routing.rules)}>{t('routing.discard')}</Button>
        <Button size="sm" variant="primary" disabled={!dirty} loading={busy} onClick={save}>{t('routing.save')}</Button>
      </div>
      <AiPreviewPanel routing={routing} dirty={dirty} />
    </section>
  )
}

export function AiProvidersView({ onConnect }: { onConnect: (provider: string) => void }) {
  const t = useT()
  const { loaded, saved } = useRouting()
  return (
    <div className="space-y-10">
      <AccountsSection onConnect={onConnect} />
      {loaded.state === 'loading' && <ListSkeleton rows={3} />}
      {loaded.state === 'denied' && <p role="alert" className="text-sm text-muted">{t('routing.denied')}</p>}
      {loaded.state === 'failed' && <p role="alert" className="text-sm text-danger-fg">{t('routing.loadFailed')}</p>}
      {loaded.state === 'ready' && <RoutingSection routing={loaded.routing} onSaved={saved} />}
    </div>
  )
}

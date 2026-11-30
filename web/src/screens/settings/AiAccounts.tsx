import type { Connection, Provider } from '@/api/contract'
import type { AiAccount, LocalModel } from '@/api/settingsContract'
import { useStore } from '@/api/store'
import { Button } from '@/ui/button'
import { cn } from '@/ui/cn'
import { GridSkeleton } from '@/ui/display'
import { LogoTile } from '@/ui/domain'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { usageOf } from './aiRules'
import { accountsOf } from './ConnectionCard'
import { type LocalActions, LocalRows, useLocalModels } from './LocalModels'

const ROW = 'flex w-full items-center gap-2.5 rounded-control-sm px-2 py-1.5 text-left transition-colors hover:bg-hover'

function AccountRow({ account, onOpen }: { account: AiAccount; onOpen: () => void }) {
  const t = useT()
  const usage = usageOf(account, null)
  const trouble = account.status === 'ok' ? null : (account.reason ?? (account.status === 'blocked' ? t('settings.notUsedHere') : t('routing.accountFailing')))
  return (
    <li data-account={account.id}>
      <button type="button" onClick={onOpen} className={ROW}>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-sm text-fg">{account.label}</span>
          {trouble && <span title={trouble} className={cn('block truncate text-xs', account.status === 'blocked' ? 'text-warning-fg' : 'text-danger-fg')}>{trouble}</span>}
        </span>
        {usage !== null && <span className={cn('shrink-0 text-sm tabular-nums', usage >= 100 ? 'text-warning-fg' : 'text-muted')}>{t('routing.used', { n: Math.round(usage) })}</span>}
      </button>
    </li>
  )
}

function HeaderAction({ connections, name, onOpen }: { connections: Connection[]; name: string; onOpen: () => void }) {
  const t = useT()
  if (connections.length === 0) return <Button size="sm" variant="secondary" onClick={onOpen}>{t('settings.connect')}</Button>
  if (connections.some((c) => c.status === 'error')) return <Button size="sm" variant="secondary" icon={<Icon name="alert" size={14} className="text-danger-fg" />} onClick={onOpen}>{t('settings.reconnect')}</Button>
  return <Button size="sm" variant="ghost" aria-label={t('routing.addTo', { name })} icon={<Icon name="plus" size={14} />} onClick={onOpen} />
}

interface CardProps {
  provider: Provider
  connections: Connection[]
  accounts: AiAccount[]
  locals: LocalModel[]
  actions: LocalActions
  onConnect: (provider: string) => void
}

function ProviderCard({ provider: p, connections, accounts, locals, actions, onConnect }: CardProps) {
  const t = useT()
  const open = () => onConnect(p.key)
  return (
    <div data-ai-provider={p.key} data-provider={p.key} className="rounded-card bg-surface p-2 shadow-card">
      <div className="flex h-10 items-center gap-3 pl-1 pr-1">
        <LogoTile logo={p.logo} name={p.name} size={32} />
        <p className="min-w-0 flex-1 truncate text-base font-medium text-fg">{p.name}</p>
        <HeaderAction connections={connections} name={p.name} onOpen={open} />
      </div>
      {accounts.length > 0 && (
        <ul aria-label={t('routing.accountsOf', { name: p.name })} className="mt-1">
          {accounts.map((a) => <AccountRow key={a.id} account={a} onOpen={open} />)}
        </ul>
      )}
      <LocalRows provider={p} locals={locals} actions={actions} />
    </div>
  )
}

export function AccountsSection({ accounts, onConnect }: { accounts: AiAccount[] | null; onConnect: (provider: string) => void }) {
  const t = useT()
  const data = useStore((s) => s.connections)
  const { locals, actions } = useLocalModels()
  if (!data) return <GridSkeleton groups={1} />
  const providers = data.providers.filter((p: Provider) => p.ai)
  return (
    <section aria-labelledby="ai-accounts">
      <h2 id="ai-accounts" className="mb-3 text-base font-medium text-fg">{t('routing.accounts')}</h2>
      {providers.length === 0 ? (
        <p className="text-sm text-muted">{t('routing.noProviders')}</p>
      ) : (
        <div className="grid items-start gap-3 lg:grid-cols-2">
          {providers.map((p) => (
            <ProviderCard
              key={p.key}
              provider={p}
              connections={accountsOf(p, data.connections)}
              accounts={(accounts ?? []).filter((a) => a.provider === p.key)}
              locals={locals.filter((m) => m.provider === p.key)}
              actions={actions}
              onConnect={onConnect}
            />
          ))}
        </div>
      )}
    </section>
  )
}

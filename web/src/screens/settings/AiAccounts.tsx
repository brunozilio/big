import { useState } from 'react'
import { api } from '@/api'
import type { Connection, Provider } from '@/api/contract'
import type { AiAccount, LocalModel } from '@/api/settingsContract'
import { errorText, useStore } from '@/api/store'
import { Button } from '@/ui/button'
import { cn } from '@/ui/cn'
import { GridSkeleton } from '@/ui/display'
import { LogoTile } from '@/ui/domain'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { usageOf } from './aiRules'
import { accountsOf } from './ConnectionCard'
import { RowMenu } from './RowMenu'
import { TroubleIcon } from './TroubleIcon'
import { type LocalActions, LocalRows, useLocalModels } from './LocalModels'

function AccountRow({ account, onOpen }: { account: AiAccount; onOpen: () => void }) {
  const t = useT()
  const usage = usageOf(account, null)
  const failing = account.status === 'error'
  const [error, setError] = useState<string | null>(null)
  const standing = account.status === 'ok' ? null : (account.reason ?? (failing ? t('routing.accountFailing') : t('settings.notUsedHere')))
  const trouble = error ?? standing
  const disconnect = () => {
    setError(null)
    api().disconnect(account.connection).catch((e: unknown) => setError(errorText(e)))
  }
  return (
    <li data-account={account.id} className="flex items-center gap-2 rounded-control-sm pr-2 transition-colors hover:bg-hover">
      <button type="button" onClick={onOpen} className="flex min-h-8 min-w-0 flex-1 items-center gap-2.5 rounded-control-sm px-2 py-1.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-info">
        <span className="min-w-0 flex-1 truncate text-sm text-fg">{account.label}</span>
        {usage !== null && <span className={cn('shrink-0 text-sm tabular-nums', usage >= 100 ? 'text-warning-fg' : 'text-muted')}>{t('routing.used', { n: Math.round(usage) })}</span>}
      </button>
      {trouble && <TroubleIcon text={trouble} tone={failing || error ? 'error' : 'warning'} />}
      {failing && <Button size="sm" variant="secondary" className="-my-0.5" aria-label={t('routing.reconnectNamed', { name: account.label })} onClick={onOpen}>{t('settings.reconnect')}</Button>}
      <RowMenu name={account.label} action={t('settings.signIn_disconnect')} title={t('routing.disconnectNamed', { name: account.label })} text={t('routing.disconnectText')} icon="close" onConfirm={disconnect} />
    </li>
  )
}

function HeaderAction({ connections, name, onOpen }: { connections: Connection[]; name: string; onOpen: () => void }) {
  const t = useT()
  if (connections.length === 0) return <Button size="sm" variant="secondary" onClick={onOpen}>{t('settings.connect')}</Button>
  return <Button size="sm" variant="ghost" aria-label={t('routing.addTo', { name })} icon={<Icon name="plus" size={14} />} onClick={onOpen} />
}

interface CardProps {
  provider: Provider
  connections: Connection[]
  accounts: AiAccount[]
  locals: LocalModel[]
  read: boolean
  actions: LocalActions
  onConnect: (provider: string) => void
}

function ProviderCard({ provider: p, connections, accounts, locals, read, actions, onConnect }: CardProps) {
  const t = useT()
  const open = () => onConnect(p.key)
  const shown = p.locals ? accounts.filter((a) => a.status !== 'ok') : accounts
  return (
    <div data-ai-provider={p.key} data-provider={p.key} className="rounded-card bg-surface p-2 shadow-card">
      <div className="flex h-10 items-center gap-3 pl-1 pr-1">
        <LogoTile logo={p.logo} name={p.name} size={32} />
        <p className="min-w-0 flex-1 truncate text-base font-medium text-fg">{p.name}</p>
        <HeaderAction connections={connections} name={p.name} onOpen={open} />
      </div>
      {shown.length > 0 && (
        <ul aria-label={t('routing.accountsOf', { name: p.name })} className="mt-1">
          {shown.map((a) => <AccountRow key={a.id} account={a} onOpen={open} />)}
        </ul>
      )}
      <LocalRows provider={p} locals={locals} actions={actions} />
      {p.locals && read && connections.length > 0 && locals.length === 0 && <p className="px-2 py-1.5 text-sm text-muted">{t('routing.local_none')}</p>}
    </div>
  )
}

export function AccountsSection({ accounts, onConnect }: { accounts: AiAccount[] | null; onConnect: (provider: string) => void }) {
  const t = useT()
  const data = useStore((s) => s.connections)
  const { locals, read, actions } = useLocalModels()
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
              read={read}
              actions={actions}
              onConnect={onConnect}
            />
          ))}
        </div>
      )}
    </section>
  )
}

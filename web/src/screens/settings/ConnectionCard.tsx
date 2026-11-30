import type { MouseEvent } from 'react'
import type { Connection, Provider } from '@/api/contract'
import { Button } from '@/ui/button'
import { LogoTile } from '@/ui/domain'
import { Icon } from '@/ui/icon'
import { Tooltip } from '@/ui/overlay'
import { useT } from '@/i18n'

export type OnConnect = (provider: string, account?: string) => void

function CardStatus({ accounts, onConnect }: { accounts: Connection[]; onConnect: () => void }) {
  const t = useT()
  const press = (e: MouseEvent) => {
    e.stopPropagation()
    onConnect()
  }
  const blocked = accounts.filter((c) => c.status === 'blocked')
  if (accounts.length > 0 && blocked.length === accounts.length) {
    return (
      <Tooltip content={blocked[0]?.reason ?? t('settings.notUsedHere')}>
        <Button size="sm" variant="secondary" icon={<Icon name="alert" size={14} className="text-warning-fg" />} onClick={press}>{t('settings.notUsedHere')}</Button>
      </Tooltip>
    )
  }
  if (accounts.some((c) => c.status === 'error')) return <Button size="sm" variant="secondary" icon={<Icon name="alert" size={14} className="text-danger-fg" />} onClick={press}>{t('settings.reconnect')}</Button>
  if (accounts.length === 0) return <Button size="sm" variant="secondary" onClick={press}>{t('settings.connect')}</Button>
  const label = accounts.length === 1 ? t('settings.connected') : t('settings.connectedCount', { n: accounts.length })
  return (
    <Tooltip content={label}>
      <span aria-label={label} className="flex size-6 items-center justify-center rounded-full bg-success-soft text-success-fg"><Icon name="check" size={13} strokeWidth={2.2} /></span>
    </Tooltip>
  )
}

export function ConnectionCard({ provider: p, accounts, account, onConnect }: { provider: Provider; accounts: Connection[]; account?: Connection; onConnect: OnConnect }) {
  const title = account ? account.label : p.name
  const hint = account ? accountDescription(p, account) : p.description
  const open = () => onConnect(p.key, account?.id)
  return (
    <div role="button" tabIndex={0} data-provider={p.key} data-account={account?.id} onClick={open} onKeyDown={(e) => e.key === 'Enter' && open()} className="flex h-14 cursor-pointer items-center gap-3 rounded-card bg-surface px-3 shadow-card transition-shadow hover:shadow-pop">
      <LogoTile logo={p.logo} name={title} size={32} />
      <div className="min-w-0 flex-1">
        <p className="truncate text-base font-medium text-fg">{title}</p>
        <p className="truncate text-sm text-muted">{hint}</p>
      </div>
      <CardStatus accounts={accounts} onConnect={open} />
    </div>
  )
}

export function accountDescription(provider: Provider, account: Connection) {
  return provider.accountDescription || account.account || provider.description
}

export function accountsOf(provider: Provider, connections: Connection[]) {
  return connections.filter((c) => c.provider === provider.key)
}

export function providerCards(p: Provider, connections: Connection[], onConnect: OnConnect) {
  const accounts = accountsOf(p, connections)
  if (!p.custom) return [<ConnectionCard key={p.key} provider={p} accounts={accounts} onConnect={onConnect} />]
  return [
    <ConnectionCard key={p.key} provider={p} accounts={[]} onConnect={onConnect} />,
    ...accounts.map((a) => <ConnectionCard key={`${p.key}:${a.id}`} provider={p} accounts={[a]} account={a} onConnect={onConnect} />),
  ]
}

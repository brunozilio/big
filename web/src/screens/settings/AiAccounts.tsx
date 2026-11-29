import type { Provider } from '@/api/contract'
import type { AiAccount } from '@/api/settingsContract'
import { useStore } from '@/api/store'
import { cn } from '@/ui/cn'
import { Badge, GridSkeleton } from '@/ui/display'
import { Input } from '@/ui/form'
import { useT } from '@/i18n'
import { accountName, parsedCap } from './aiRules'
import { accountsOf, ConnectionCard } from './ConnectionCard'

function AccountRow({ account, cap, onCap }: { account: AiAccount; cap: number | null; onCap: (cap: number | null) => void }) {
  const t = useT()
  const name = accountName(account)
  const over = account.usage !== null && cap !== null && account.usage >= cap
  const trouble = account.status === 'ok' ? null : (account.reason ?? (account.status === 'blocked' ? t('settings.notUsedHere') : t('routing.accountFailing')))
  return (
    <li data-account={account.ref} className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm text-fg">{account.label}</span>
        {trouble && <span title={trouble} className={cn('block truncate text-xs', account.status === 'blocked' ? 'text-warning-fg' : 'text-danger-fg')}>{trouble}</span>}
      </span>
      <Badge tone="outline">{account.way === 'api' ? t('routing.wayApi') : t('routing.waySubscription')}</Badge>
      {account.usage !== null && <span className={cn('shrink-0 text-sm tabular-nums', over ? 'text-warning-fg' : 'text-muted')}>{t('routing.used', { n: account.usage })}</span>}
      <Input
        aria-label={t('routing.limitOf', { name })}
        type="number"
        inputMode="numeric"
        min={1}
        max={100}
        placeholder={t('routing.noLimit')}
        className="h-8 w-40 shrink-0 px-2.5"
        leading={<span className="text-xs text-muted">{t('routing.limit')}</span>}
        value={cap ?? ''}
        trailing={cap !== null && <span className="text-sm text-muted">%</span>}
        onChange={(e) => onCap(parsedCap(e.target.value))}
      />
    </li>
  )
}

function ProviderAccounts({ provider, accounts, capOf, onCap }: { provider: Provider; accounts: AiAccount[]; capOf: (account: AiAccount) => number | null; onCap: (ref: string, cap: number | null) => void }) {
  const t = useT()
  if (accounts.length === 0) return null
  return (
    <div className="mt-1.5 rounded-control bg-surface shadow-card">
      <ul aria-label={t('routing.accountsOf', { name: provider.name })} className="divide-y">
        {accounts.map((a) => <AccountRow key={a.ref} account={a} cap={capOf(a)} onCap={(cap) => onCap(a.ref, cap)} />)}
      </ul>
    </div>
  )
}

interface Props {
  accounts: AiAccount[] | null
  capOf: (account: AiAccount) => number | null
  onCap: (ref: string, cap: number | null) => void
  onConnect: (provider: string) => void
}

export function AccountsSection({ accounts, capOf, onCap, onConnect }: Props) {
  const t = useT()
  const data = useStore((s) => s.connections)
  if (!data) return <GridSkeleton groups={1} />
  const providers = data.providers.filter((p: Provider) => p.ai)
  return (
    <section aria-labelledby="ai-accounts">
      <h2 id="ai-accounts" className="mb-3 text-base font-medium text-fg">{t('routing.accounts')}</h2>
      {providers.length === 0 ? (
        <p className="text-sm text-muted">{t('routing.noProviders')}</p>
      ) : (
        <div className="grid gap-3 lg:grid-cols-2">
          {providers.map((p) => (
            <div key={p.key} data-ai-provider={p.key}>
              <ConnectionCard provider={p} accounts={accountsOf(p, data.connections)} onConnect={onConnect} />
              <ProviderAccounts provider={p} accounts={(accounts ?? []).filter((a) => a.provider === p.key)} capOf={capOf} onCap={onCap} />
            </div>
          ))}
        </div>
      )}
    </section>
  )
}

import type { Provider } from '@/api/contract'
import type { AiAccount } from '@/api/settingsContract'
import { useStore } from '@/api/store'
import { cn } from '@/ui/cn'
import { GridSkeleton } from '@/ui/display'
import { Input, Select } from '@/ui/form'
import { useT } from '@/i18n'
import { accountName, BUSIEST, parsedCap, type Setting, usageOf } from './aiRules'
import { accountsOf, ConnectionCard } from './ConnectionCard'
import { LocalCards, useLocalModels } from './LocalModels'

function WindowPick({ account, setting, onSetting }: { account: AiAccount; setting: Setting; onSetting: (setting: Setting) => void }) {
  const t = useT()
  if (account.windows.length === 0) return null
  const options = [{ value: BUSIEST, label: t('routing.busiest') }, ...account.windows.map((w) => ({ value: w.id, label: w.label }))]
  const value = setting.window !== null && account.windows.some((w) => w.id === setting.window) ? setting.window : BUSIEST
  return <Select size="sm" label={t('routing.windowOf', { name: accountName(account) })} value={value} options={options} className="w-40 shrink-0" onValueChange={(v) => onSetting({ ...setting, window: v === BUSIEST ? null : v })} />
}

function AccountRow({ account, setting, onSetting }: { account: AiAccount; setting: Setting; onSetting: (setting: Setting) => void }) {
  const t = useT()
  const name = accountName(account)
  const cap = setting.usageCap
  const usage = usageOf(account, setting.window)
  const over = usage !== null && cap !== null && usage >= cap
  const trouble = account.status === 'ok' ? null : (account.reason ?? (account.status === 'blocked' ? t('settings.notUsedHere') : t('routing.accountFailing')))
  return (
    <li data-account={account.id} className="flex flex-wrap items-center gap-2.5 py-1.5 pl-3 pr-1.5">
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm text-fg">{account.label}</span>
        {trouble && <span title={trouble} className={cn('block truncate text-xs', account.status === 'blocked' ? 'text-warning-fg' : 'text-danger-fg')}>{trouble}</span>}
      </span>
      {usage !== null && <span className={cn('shrink-0 text-sm tabular-nums', over ? 'text-warning-fg' : 'text-muted')}>{t('routing.used', { n: Math.round(usage) })}</span>}
      <WindowPick account={account} setting={setting} onSetting={onSetting} />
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
        onChange={(e) => onSetting({ ...setting, usageCap: parsedCap(e.target.value) })}
      />
    </li>
  )
}

function ProviderAccounts({ provider, accounts, settingOf, onSetting }: { provider: Provider; accounts: AiAccount[]; settingOf: (account: AiAccount) => Setting; onSetting: (id: string, setting: Setting) => void }) {
  const t = useT()
  if (accounts.length === 0) return null
  return (
    <div className="mt-1.5 rounded-control bg-surface shadow-card">
      <ul aria-label={t('routing.accountsOf', { name: provider.name })} className="divide-y">
        {accounts.map((a) => <AccountRow key={a.id} account={a} setting={settingOf(a)} onSetting={(setting) => onSetting(a.id, setting)} />)}
      </ul>
    </div>
  )
}

interface Props {
  accounts: AiAccount[] | null
  settingOf: (account: AiAccount) => Setting
  onSetting: (id: string, setting: Setting) => void
  onConnect: (provider: string) => void
}

export function AccountsSection({ accounts, settingOf, onSetting, onConnect }: Props) {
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
        <div className="grid gap-3 lg:grid-cols-2">
          {providers.map((p) => (
            <div key={p.key} data-ai-provider={p.key}>
              <ConnectionCard provider={p} accounts={accountsOf(p, data.connections)} onConnect={onConnect} />
              <ProviderAccounts provider={p} accounts={(accounts ?? []).filter((a) => a.provider === p.key)} settingOf={settingOf} onSetting={onSetting} />
              <LocalCards provider={p} locals={locals} actions={actions} />
            </div>
          ))}
        </div>
      )}
    </section>
  )
}

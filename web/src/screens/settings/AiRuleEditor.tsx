import { useId, type ReactNode } from 'react'
import type { AiAccount, AiRouting, AiRule, AiSpread } from '@/api/settingsContract'
import { useStore } from '@/api/store'
import { IconButton } from '@/ui/button'
import { Badge } from '@/ui/display'
import { ProviderLogo } from '@/ui/domain'
import { Input, MultiSelect, SegmentedControl, Select, Switch } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { accountName, ALL_ROLES, capApplies, cappedPercent, DEFAULT_MODEL, modelsFor, moved, subjectKey, toggleSubject } from './aiRules'

function Labeled({ label, hint, children, id }: { label: string; hint?: ReactNode; children: ReactNode; id?: string }) {
  return (
    <div className="space-y-1.5">
      <label htmlFor={id} className="block text-sm font-medium text-fg">{label}</label>
      {children}
      {hint && <p className="text-xs text-muted text-pretty">{hint}</p>}
    </div>
  )
}

function useLogo() {
  const providers = useStore((s) => s.connections?.providers ?? [])
  return (provider: string) => providers.find((p) => p.key === provider)?.logo ?? provider
}

function AccountStatus({ account }: { account: AiAccount | undefined }) {
  const t = useT()
  if (!account) return <Badge tone="danger">{t('routing.accountGone')}</Badge>
  if (account.status === 'blocked') return <Badge tone="warning" icon={<Icon name="alert" size={12} />}>{t('settings.notUsedHere')}</Badge>
  if (account.status === 'error') return <Badge tone="danger" icon={<Icon name="alert" size={12} />}>{t('routing.accountFailing')}</Badge>
  return <Badge tone="outline">{account.way === 'api' ? t('routing.wayApi') : t('routing.waySubscription')}</Badge>
}

function AccountChain({ rule, routing, onChange }: { rule: AiRule; routing: AiRouting; onChange: (accounts: string[]) => void }) {
  const t = useT()
  const logo = useLogo()
  const left = routing.accounts.filter((a) => !rule.accounts.includes(a.ref))
  const options = left.map((a) => ({ value: a.ref, label: `${a.providerName} · ${a.label}`, icon: <ProviderLogo logo={logo(a.provider)} name={a.providerName} size={15} /> }))
  return (
    <div className="space-y-2">
      {rule.accounts.length > 0 && (
        <ol aria-label={t('routing.accountsOf', { name: rule.name })} className="divide-y rounded-control bg-surface shadow-card">
          {rule.accounts.map((ref, at) => {
            const account = routing.accounts.find((a) => a.ref === ref)
            const name = accountName(ref, routing)
            return (
              <li key={ref} className="flex items-center gap-2.5 px-3 py-2">
                <span className="w-16 shrink-0 text-xs font-medium text-muted">{at === 0 ? t('routing.primary') : t('routing.fallbackN', { n: at })}</span>
                {account && <ProviderLogo logo={logo(account.provider)} name={account.providerName} size={16} />}
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-sm text-fg">{name}</span>
                  {account?.reason && <span className="block text-xs text-muted text-pretty">{account.reason}</span>}
                </span>
                <AccountStatus account={account} />
                <IconButton size="sm" tooltip={t('routing.moveUp')} aria-label={t('routing.moveUpNamed', { name })} disabled={at === 0} onClick={() => onChange(moved(rule.accounts, at, at - 1))}>
                  <Icon name="up" size={13} />
                </IconButton>
                <IconButton size="sm" tooltip={t('routing.moveDown')} aria-label={t('routing.moveDownNamed', { name })} disabled={at === rule.accounts.length - 1} onClick={() => onChange(moved(rule.accounts, at, at + 1))}>
                  <Icon name="down" size={13} />
                </IconButton>
                <IconButton size="sm" tooltip={t('routing.remove')} aria-label={t('routing.removeNamed', { name })} onClick={() => onChange(rule.accounts.filter((x) => x !== ref))}>
                  <Icon name="close" size={13} />
                </IconButton>
              </li>
            )
          })}
        </ol>
      )}
      {left.length > 0 && <Select label={t('routing.addAccount')} placeholder={t('routing.addAccount')} value="" options={options} onValueChange={(ref) => onChange([...rule.accounts, ref])} />}
      {routing.accounts.length === 0 && <p className="text-sm text-muted">{t('routing.noAccountsYet')}</p>}
    </div>
  )
}

function Who({ rule, routing, onChange }: { rule: AiRule; routing: AiRouting; onChange: (rule: AiRule) => void }) {
  const t = useT()
  const options = [
    { value: 'org', label: t('routing.organization'), icon: <Icon name="building" size={14} /> },
    ...routing.subjects.teams.map((team) => ({ value: `team:${team.id}`, label: team.name, text: team.name, icon: <Icon name="users" size={14} /> })),
    ...routing.subjects.people.map((person) => ({ value: `person:${person.id}`, label: person.name, text: person.name, icon: <Icon name="user" size={14} /> })),
  ]
  return <MultiSelect label={t('routing.who')} placeholder={t('routing.whoPlaceholder')} values={rule.subjects.map(subjectKey)} options={options} onToggle={(key) => onChange({ ...rule, subjects: toggleSubject(rule.subjects, key) })} />
}

function Spread({ rule, onChange }: { rule: AiRule; onChange: (rule: AiRule) => void }) {
  const t = useT()
  return (
    <SegmentedControl<AiSpread>
      size="sm"
      value={rule.spread}
      onChange={(spread) => onChange({ ...rule, spread })}
      options={[
        { value: 'order', label: t('routing.spreadOrder') },
        { value: 'rotate', label: t('routing.spreadRotate') },
      ]}
    />
  )
}

export function RuleEditor({ rule, routing, onChange }: { rule: AiRule; routing: AiRouting; onChange: (rule: AiRule) => void }) {
  const t = useT()
  const id = useId()
  const models = modelsFor(rule, routing.accounts, useStore((s) => s.models?.models ?? []))
  const roleOptions = [{ value: ALL_ROLES, label: t('routing.allRoles') }, ...routing.roles.map((r) => ({ value: r.key, label: r.label }))]
  const modelOptions = [{ value: DEFAULT_MODEL, label: t('routing.defaultModel') }, ...models.map((m) => ({ value: m.id, label: m.name }))]
  const capped = capApplies(rule, routing.accounts)
  return (
    <div className="grid gap-4 border-t bg-inset/40 px-4 py-4 sm:grid-cols-2">
      <Labeled label={t('routing.name')} id={`${id}-name`}>
        <Input id={`${id}-name`} value={rule.name} placeholder={t('routing.namePlaceholder')} onChange={(e) => onChange({ ...rule, name: e.target.value })} />
      </Labeled>
      <Labeled label={t('routing.who')} hint={t('routing.whoHint')}>
        <Who rule={rule} routing={routing} onChange={onChange} />
      </Labeled>
      <Labeled label={t('routing.role')}>
        <Select label={t('routing.role')} value={rule.role ?? ALL_ROLES} options={roleOptions} onValueChange={(v) => onChange({ ...rule, role: v === ALL_ROLES ? null : v })} />
      </Labeled>
      <Labeled label={t('routing.model')} hint={t('routing.modelHint')}>
        <Select label={t('routing.model')} value={rule.model ?? DEFAULT_MODEL} options={modelOptions} onValueChange={(v) => onChange({ ...rule, model: v === DEFAULT_MODEL ? null : v })} />
      </Labeled>
      <div className="sm:col-span-2">
        <Labeled label={t('routing.chain')} hint={t('routing.chainHint')}>
          <AccountChain rule={rule} routing={routing} onChange={(accounts) => onChange({ ...rule, accounts })} />
        </Labeled>
      </div>
      <Labeled label={t('routing.spread')} hint={rule.spread === 'order' ? t('routing.spreadOrderHint') : t('routing.spreadRotateHint')}>
        <div><Spread rule={rule} onChange={onChange} /></div>
      </Labeled>
      <Labeled label={t('routing.cap')} id={`${id}-cap`} hint={capped ? t('routing.capHint') : t('routing.capUnused')}>
        <Input id={`${id}-cap`} type="number" inputMode="numeric" min={1} max={100} className="w-28" value={rule.usageCap} trailing={<span className="text-sm text-muted">%</span>} onChange={(e) => onChange({ ...rule, usageCap: cappedPercent(e.target.value) })} />
      </Labeled>
      <div className="flex items-start gap-3 sm:col-span-2">
        <Switch label={t('routing.fallsBack')} checked={rule.fallsBack} onCheckedChange={(fallsBack) => onChange({ ...rule, fallsBack })} />
        <div className="min-w-0">
          <p className="text-sm font-medium text-fg">{t('routing.fallsBack')}</p>
          <p className="text-xs text-muted text-pretty">{t('routing.fallsBackHint')}</p>
        </div>
      </div>
    </div>
  )
}

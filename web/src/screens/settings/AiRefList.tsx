import type { ReactNode } from 'react'
import type { AiChoice, AiPool, AiRouting, AiUse } from '@/api/settingsContract'
import { useStore } from '@/api/store'
import { IconButton } from '@/ui/button'
import { ProviderLogo } from '@/ui/domain'
import { Select, type SelectOption } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { AiLimitPick } from './AiLimitPick'
import { accountName, accountUse, moved, refName, useKey, useOf, windowsFor } from './aiRules'

export function useRefLook(routing: AiRouting, pools: AiPool[]) {
  const t = useT()
  const logos = useStore((s) => s.connections?.providers ?? [])
  const icon = (use: AiUse): ReactNode => {
    if ('pool' in use) return <Icon name="layers" size={15} className="text-muted" />
    const account = routing.accounts.find((a) => a.id === use.account)
    if (!account) return <Icon name="alert" size={15} className="text-danger-fg" />
    return <ProviderLogo logo={logos.find((p) => p.key === account.provider)?.logo ?? ''} name={account.providerName} size={15} />
  }
  const name = (use: AiUse) => refName(use, routing, pools, t)
  const option = (use: AiUse, label: string): SelectOption => ({ value: useKey(use), label, icon: icon(use) })
  const poolOptions = pools.map((p) => option({ pool: p.id }, name({ pool: p.id })))
  const accountOptions = routing.accounts.map((a) => option(accountUse(a.id), accountName(a)))
  const windows = (use: AiUse) => windowsFor(use, pools, routing.accounts)
  return { icon, name, windows, poolOptions, accountOptions }
}

interface Props {
  label: string
  refs: AiUse[]
  options: SelectOption[]
  addLabel: string
  limited?: boolean
  look: { icon: (use: AiUse) => ReactNode; name: (use: AiUse) => string; windows: (use: AiUse) => AiChoice[] }
  onChange: (refs: AiUse[]) => void
}

export function RefList({ label, refs, options, addLabel, limited, look, onChange }: Props) {
  const t = useT()
  const keys = refs.map(useKey)
  const left = options.filter((o) => !keys.includes(o.value))
  return (
    <div className="space-y-2">
      {refs.length > 0 && (
        <ol aria-label={label} className="divide-y rounded-control bg-surface shadow-card">
          {refs.map((ref, at) => {
            const name = look.name(ref)
            return (
              <li key={keys[at]} className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
                <span className="w-4 shrink-0 text-center text-xs tabular-nums text-faint">{at + 1}</span>
                {look.icon(ref)}
                <span className="min-w-0 flex-1 truncate text-sm text-fg">{name}</span>
                {limited && <AiLimitPick name={name} use={ref} windows={look.windows(ref)} onChange={(next) => onChange(refs.map((r, i) => (i === at ? next : r)))} />}
                <IconButton size="sm" tooltip={t('routing.moveUp')} aria-label={t('routing.moveUpNamed', { name })} disabled={at === 0} onClick={() => onChange(moved(refs, at, at - 1))}>
                  <Icon name="up" size={13} />
                </IconButton>
                <IconButton size="sm" tooltip={t('routing.moveDown')} aria-label={t('routing.moveDownNamed', { name })} disabled={at === refs.length - 1} onClick={() => onChange(moved(refs, at, at + 1))}>
                  <Icon name="down" size={13} />
                </IconButton>
                <IconButton size="sm" tooltip={t('routing.remove')} aria-label={t('routing.removeNamed', { name })} onClick={() => onChange(refs.filter((_, i) => i !== at))}>
                  <Icon name="close" size={13} />
                </IconButton>
              </li>
            )
          })}
        </ol>
      )}
      {left.length > 0 && <Select size="sm" label={addLabel} placeholder={addLabel} value="" options={left} leading={<Icon name="plus" size={13} />} onValueChange={(key) => onChange([...refs, useOf(key)])} />}
    </div>
  )
}

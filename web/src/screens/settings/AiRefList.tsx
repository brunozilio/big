import type { ReactNode } from 'react'
import type { AiPool, AiRouting } from '@/api/settingsContract'
import { useStore } from '@/api/store'
import { IconButton } from '@/ui/button'
import { ProviderLogo } from '@/ui/domain'
import { Select, type SelectOption } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { accountName, moved, POOL, refName } from './aiRules'

export function useRefLook(routing: AiRouting, pools: AiPool[]) {
  const t = useT()
  const logos = useStore((s) => s.connections?.providers ?? [])
  const icon = (ref: string): ReactNode => {
    if (ref.startsWith(POOL)) return <Icon name="layers" size={15} className="text-muted" />
    const account = routing.accounts.find((a) => a.ref === ref)
    if (!account) return <Icon name="alert" size={15} className="text-danger-fg" />
    return <ProviderLogo logo={logos.find((p) => p.key === account.provider)?.logo ?? account.provider} name={account.providerName} size={15} />
  }
  const name = (ref: string) => refName(ref, routing, pools, t)
  const poolOptions: SelectOption[] = pools.map((p) => ({ value: `${POOL}${p.id}`, label: name(`${POOL}${p.id}`), icon: icon(`${POOL}${p.id}`) }))
  const accountOptions: SelectOption[] = routing.accounts.map((a) => ({ value: a.ref, label: accountName(a), icon: icon(a.ref) }))
  return { icon, name, poolOptions, accountOptions }
}

interface Props {
  label: string
  refs: string[]
  options: SelectOption[]
  addLabel: string
  look: { icon: (ref: string) => ReactNode; name: (ref: string) => string }
  extra?: (ref: string) => ReactNode
  onChange: (refs: string[]) => void
}

export function RefList({ label, refs, options, addLabel, look, extra, onChange }: Props) {
  const t = useT()
  const left = options.filter((o) => !refs.includes(o.value))
  return (
    <div className="space-y-2">
      {refs.length > 0 && (
        <ol aria-label={label} className="divide-y rounded-control bg-surface shadow-card">
          {refs.map((ref, at) => {
            const name = look.name(ref)
            return (
              <li key={ref} className="flex items-center gap-2.5 py-1.5 pl-3 pr-1.5">
                <span className="w-4 shrink-0 text-center text-xs tabular-nums text-faint">{at + 1}</span>
                {look.icon(ref)}
                <span className="min-w-0 flex-1 truncate text-sm text-fg">{name}</span>
                {extra?.(ref)}
                <IconButton size="sm" tooltip={t('routing.moveUp')} aria-label={t('routing.moveUpNamed', { name })} disabled={at === 0} onClick={() => onChange(moved(refs, at, at - 1))}>
                  <Icon name="up" size={13} />
                </IconButton>
                <IconButton size="sm" tooltip={t('routing.moveDown')} aria-label={t('routing.moveDownNamed', { name })} disabled={at === refs.length - 1} onClick={() => onChange(moved(refs, at, at + 1))}>
                  <Icon name="down" size={13} />
                </IconButton>
                <IconButton size="sm" tooltip={t('routing.remove')} aria-label={t('routing.removeNamed', { name })} onClick={() => onChange(refs.filter((x) => x !== ref))}>
                  <Icon name="close" size={13} />
                </IconButton>
              </li>
            )
          })}
        </ol>
      )}
      {left.length > 0 && <Select size="sm" label={addLabel} placeholder={addLabel} value="" options={left} leading={<Icon name="plus" size={13} />} onValueChange={(ref) => onChange([...refs, ref])} />}
    </div>
  )
}

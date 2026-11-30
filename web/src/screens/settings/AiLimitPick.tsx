import type { AiChoice, AiUse } from '@/api/settingsContract'
import { cn } from '@/ui/cn'
import { Input, Select } from '@/ui/form'
import { Popover } from '@/ui/overlay'
import { useT } from '@/i18n'
import { BUSIEST, parsedCap } from './aiRules'

interface Props {
  name: string
  use: AiUse
  windows: AiChoice[]
  onChange: (use: AiUse) => void
}

export function AiLimitPick({ name, use, windows, onChange }: Props) {
  const t = useT()
  const cap = use.cap ?? null
  const window = windows.find((w) => w.id === use.window)
  const options = [{ value: BUSIEST, label: t('routing.busiest') }, ...windows.map((w) => ({ value: w.id, label: w.label }))]
  const shown = cap === null ? t('routing.limit') : [t('routing.upTo', { n: cap }), window?.label].filter(Boolean).join(' · ')
  const trigger = (
    <button type="button" aria-label={t('routing.limitOf', { name })} className={cn('shrink-0 rounded-control-sm px-2 py-1 text-xs tabular-nums transition-colors hover:bg-hover', cap === null ? 'text-faint hover:text-fg' : 'bg-inset text-fg2')}>
      {shown}
    </button>
  )
  return (
    <Popover trigger={trigger} align="end" className="w-60 space-y-2 p-3">
      <Input
        aria-label={t('routing.limitValueOf', { name })}
        type="number"
        inputMode="numeric"
        min={1}
        max={100}
        placeholder={t('routing.noLimit')}
        className="h-9"
        leading={<span className="text-xs text-muted">{t('routing.limit')}</span>}
        trailing={cap !== null && <span className="text-sm text-muted">%</span>}
        value={cap ?? ''}
        onChange={(e) => onChange({ ...use, cap: parsedCap(e.target.value) })}
      />
      {windows.length > 0 && <Select size="sm" label={t('routing.windowOf', { name })} value={window?.id ?? BUSIEST} options={options} className="w-full" onValueChange={(v) => onChange({ ...use, window: v === BUSIEST ? null : v })} />}
    </Popover>
  )
}

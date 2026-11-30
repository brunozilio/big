import type { Sensitivity } from '@/api/contract'
import { useT } from '@/i18n'
import { cn } from '@/ui/cn'
import { Card } from '@/ui/display'
import { Icon } from '@/ui/icon'

function tone(rank: number, levels: number): string {
  if (levels <= 1 || rank === levels - 1) return 'bg-danger'
  return rank >= levels / 2 ? 'bg-warning' : 'bg-fg2'
}

export function SensitivityBand({ band }: { band: Sensitivity }) {
  const t = useT()
  const rank = band.rank ?? -1
  return (
    <Card variant="inset" className="space-y-2 p-3" aria-label={t('items.sensitivityTitle')}>
      <div className="flex items-baseline justify-between gap-2 text-sm">
        <span className="text-fg2">{t('items.sensitivityTitle')}</span>
        <span className="flex min-w-0 items-baseline gap-1.5">
          {band.mode === 'shadow' && <span className="text-xs text-faint">{t('items.sensitivityShadow')}</span>}
          {band.label && <span className="truncate font-medium text-fg">{band.label}</span>}
        </span>
      </div>
      {band.levels.length > 0 && (
        <div className="flex gap-0.5" aria-hidden>
          {band.levels.map((level, i) => (
            <span key={level} title={level} className={cn('h-[5px] flex-1 rounded-full', i <= rank ? tone(rank, band.levels.length) : 'bg-line')} />
          ))}
        </div>
      )}
      {band.from && <p className="truncate text-xs text-faint" title={band.from}>{t('items.sensitivityFrom', { source: band.from })}</p>}
      {band.external.length > 0 && (
        <p className="flex items-center gap-1 text-xs text-fg2" title={band.external.join(', ')}>
          <Icon name="globe" size={14} className="shrink-0" />
          <span className="truncate">{t('items.sensitivityExternal', { sources: band.external.join(', ') })}</span>
        </p>
      )}
    </Card>
  )
}

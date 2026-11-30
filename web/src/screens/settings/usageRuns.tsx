import { motion } from 'framer-motion'
import { useState } from 'react'
import type { UsageRun, UsageShare } from '@/api/contract'
import { formatNumber, useT } from '@/i18n'
import { Card } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { SectionTitle } from '@/ui/layout'
import { tween } from '@/ui/motion'
import { usd, withUnpriced } from './usageCards'

const SHOWN = 8

export function hitRate(rate: number | null | undefined): string | null {
  return typeof rate === 'number' && Number.isFinite(rate) ? formatNumber(rate, { style: 'percent', maximumFractionDigits: 0 }) : null
}

export function runName(run: UsageRun): string {
  return run.title?.trim() || run.item || run.agent || run.id
}

export function runDetail(run: UsageRun): string | undefined {
  const parts = [run.agent, run.step].filter((part): part is string => Boolean(part) && part !== runName(run))
  return parts.length ? parts.join(' · ') : undefined
}

function Cost({ share }: { share: UsageShare }) {
  return <span className="w-24 shrink-0 text-right tabular-nums text-fg">{withUnpriced(usd(share.costUsd), share.unpricedCalls)}</span>
}

function Hit({ share }: { share: UsageShare }) {
  const t = useT()
  const rate = hitRate(share.cacheHitRate)
  return <span className="w-24 shrink-0 text-right text-sm tabular-nums text-muted">{rate ? t('settings.usage_hitRate', { p: rate }) : '—'}</span>
}

function Lane({ name, detail, share, max }: { name: string; detail?: string; share: UsageShare; max: number }) {
  return (
    <li className="space-y-1">
      <div className="flex items-center gap-2.5 text-sm">
        <span className="min-w-0 flex-1 truncate text-fg2" title={detail ? `${name} · ${detail}` : name}>
          {name}
          {detail && <span className="ml-1.5 text-faint">{detail}</span>}
        </span>
        <Hit share={share} />
        <Cost share={share} />
      </div>
      <div className="h-0.5 overflow-hidden rounded-full bg-inset">
        <motion.div className="h-full origin-left rounded-full bg-fg/50" initial={false} animate={{ scaleX: share.costUsd / max }} transition={tween} />
      </div>
    </li>
  )
}

function Run({ run }: { run: UsageRun }) {
  const t = useT()
  const [open, setOpen] = useState(false)
  const lanes = run.subagents.length
  const max = Math.max(run.costUsd, 0.01)
  const detail = runDetail(run)
  return (
    <li className="border-t py-3 first:border-t-0 first:pt-0 last:pb-0">
      <button type="button" disabled={lanes === 0} aria-expanded={lanes ? open : undefined} onClick={() => setOpen((was) => !was)} className="flex w-full items-center gap-2.5 rounded-md text-left text-base disabled:cursor-default">
        <Icon name={lanes ? 'chevronUpDown' : 'dashedCircle'} size={16} className="shrink-0 text-faint" />
        <span className="min-w-0 flex-1 truncate text-fg2" title={runName(run)}>
          {runName(run)}
          {detail && <span className="ml-1.5 text-sm text-faint">{detail}</span>}
        </span>
        <Hit share={run} />
        <Cost share={run} />
      </button>
      {open && lanes > 0 && (
        <ul className="mt-3 space-y-2.5 pl-6">
          <Lane name={t('settings.usage_lead')} share={run.lead} max={max} />
          {run.subagents.map((lane) => (
            <Lane key={lane.index} name={lane.kind || `#${lane.index}`} detail={lane.summary || undefined} share={lane} max={max} />
          ))}
        </ul>
      )}
    </li>
  )
}

export function RunsCard({ runs }: { runs: UsageRun[] }) {
  const t = useT()
  if (runs.length === 0) return null
  return (
    <Card className="mt-4 p-5">
      <SectionTitle className="mb-4">{t('settings.usage_byRun')}</SectionTitle>
      <ul>
        {runs.slice(0, SHOWN).map((run) => (
          <Run key={run.id} run={run} />
        ))}
      </ul>
    </Card>
  )
}

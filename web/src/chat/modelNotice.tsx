import { useT } from '@/i18n'
import { Icon } from '@/ui/icon'
import { Tooltip } from '@/ui/overlay'

const rail = 'flex h-6 w-[22px] shrink-0 items-center justify-center'

export type ModelNotice = { kind: 'switched'; model: string } | { kind: 'skipped'; model: string; why: string }

const SWITCHED = /^The model call failed; going on with (\S+)\.$/
const SKIPPED = /^Skipped (\S+): (.+)\.$/

export function modelNotice(text: string): ModelNotice | null {
  const line = text.trim()
  const switched = SWITCHED.exec(line)
  if (switched) return { kind: 'switched', model: switched[1] }
  const skipped = SKIPPED.exec(line)
  if (skipped) return { kind: 'skipped', model: skipped[1], why: skipped[2] }
  return null
}

export function ModelLine({ notice }: { notice: ModelNotice }) {
  const t = useT()
  const model = <code className="min-w-0 truncate rounded-[5px] bg-inset px-1.5 py-0.5 font-mono text-xs text-fg2">{notice.model}</code>
  if (notice.kind === 'switched') {
    return (
      <p className="flex min-w-0 items-center gap-3.5 text-sm text-muted">
        <span className={rail}><Icon name="repeat" size={16} /></span>
        <span className="shrink-0">{t('plan.model_switched')}</span>
        {model}
      </p>
    )
  }
  return (
    <p className="flex min-w-0 items-center gap-3.5 text-sm text-muted">
      <span className={rail}><Icon name="skip" size={16} /></span>
      <span className="shrink-0">{t('plan.model_skipped')}</span>
      <Tooltip content={notice.why}>{model}</Tooltip>
    </p>
  )
}

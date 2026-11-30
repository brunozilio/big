import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { Tooltip } from '@/ui/overlay'

export function TroubleIcon({ text, tone }: { text: string; tone: 'error' | 'warning' }) {
  return (
    <Tooltip content={<span className="block max-w-xs">{text}</span>}>
      <span role="img" tabIndex={0} aria-label={text} data-trouble={tone} className={cn('flex size-6 shrink-0 items-center justify-center rounded-control-sm outline-none focus-visible:ring-2 focus-visible:ring-info', tone === 'error' ? 'text-danger-fg' : 'text-warning-fg')}>
        <Icon name="alert" size={15} />
      </span>
    </Tooltip>
  )
}

import { memo, useEffect, useState } from 'react'
import { api } from '@/api'
import type { LiveScreen, ScreenEvent } from '@/api/contract'
import { errorText } from '@/api/store'
import { useT } from '@/i18n'
import { Spinner } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { AnimatePresence, motion, tween, tweenClose } from '@/ui/motion'
import { toast } from '@/ui/toast'
import { LiveDot } from './jobs'

function useScreen(session: string, screen: string): ScreenEvent {
  const [shown, setShown] = useState<ScreenEvent>({})
  useEffect(() => {
    setShown({})
    return api().watchScreen(session, screen, (event) => setShown((before) => ({ ...before, ...event })))
  }, [session, screen])
  return shown
}

function Card({ session, screen }: { session: string; screen: LiveScreen }) {
  const t = useT()
  const { frame, title, place, pointer } = useScreen(session, screen.id)
  const [asking, setAsking] = useState(false)
  const focus = () => {
    setAsking(true)
    api()
      .focusScreen(session, screen.id)
      .catch((e: unknown) => toast.error(errorText(e)))
      .finally(() => setAsking(false))
  }
  return (
    <motion.button
      type="button"
      initial={{ opacity: 0, y: 8 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, transition: tweenClose }}
      transition={tween}
      onClick={focus}
      disabled={asking}
      aria-label={[t('plan.screenFocus'), title].filter(Boolean).join(' · ')}
      className="group block w-full max-w-[340px] overflow-hidden rounded-card bg-surface text-left shadow-card transition-shadow hover:shadow-pop"
    >
      <span className="relative block aspect-[4/3] bg-inset">
        {frame ? <img src={`data:${frame.mime};base64,${frame.data}`} alt="" draggable={false} className="absolute inset-0 size-full object-contain" /> : <span className="absolute inset-0 flex items-center justify-center gap-2 text-sm text-muted"><Spinner size={14} />{t('plan.screenWaiting')}</span>}
        {frame && pointer && <Touch key={pointer.count} x={pointer.x} y={pointer.y} width={frame.width} height={frame.height} />}
        <span className="absolute left-2 top-2 inline-flex items-center gap-1.5 rounded-control-sm bg-surface px-2 py-0.5 text-xs text-fg2 shadow-card"><LiveDot />{t('plan.screenLive')}</span>
      </span>
      <span className="flex items-center gap-2 px-3 py-2 text-sm">
        <span className="min-w-0 flex-1">
          <span className="block truncate text-fg">{title || place || t('plan.screenLive')}</span>
          {title && place && <span className="block truncate text-xs text-muted">{place}</span>}
        </span>
        <Icon name="external" size={15} className="shrink-0 text-faint group-hover:text-fg" />
      </span>
    </motion.button>
  )
}

export function placed(x: number, y: number, width: number, height: number, box = 4 / 3): { left: number; top: number } {
  const ratio = width > 0 && height > 0 ? width / height : box
  const across = Math.min(1, ratio / box)
  const down = Math.min(1, box / ratio)
  return { left: ((1 - across) / 2 + x * across) * 100, top: ((1 - down) / 2 + y * down) * 100 }
}

function Touch({ x, y, width, height }: { x: number; y: number; width: number; height: number }) {
  const at = placed(x, y, width, height)
  return (
    <motion.span
      aria-hidden
      initial={{ opacity: 0.9, scale: 0.4 }}
      animate={{ opacity: 0, scale: 1.6 }}
      transition={{ duration: 1.2 }}
      style={{ left: `${at.left}%`, top: `${at.top}%` }}
      className="pointer-events-none absolute -ml-3 -mt-3 size-6 rounded-full border-2 border-accent bg-accent/25"
    />
  )
}

export const LiveScreens = memo(function LiveScreens({ session, screens }: { session: string; screens: LiveScreen[] }) {
  return (
    <AnimatePresence initial={false}>
      {screens.map((screen) => (
        <div key={screen.id} className="mb-8"><Card session={session} screen={screen} /></div>
      ))}
    </AnimatePresence>
  )
})

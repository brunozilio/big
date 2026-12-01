import { useCallback, useEffect, useRef, useState } from 'react'
import { encode } from 'uqr'
import { devices, pairDevice, unpairDevice, type DeviceInfo, type DevicePairing } from '@/api/auth'
import { errorText } from '@/api/store'
import { useT } from '@/i18n'
import { Button } from '@/ui/button'
import { Spinner } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { FadeIn } from '@/ui/motion'
import { Dialog } from '@/ui/overlay'

const ASK_EVERY = 2000
const RENEWALS = 4
const QUIET = 2

function QrCode({ text, label }: { text: string; label: string }) {
  const { data, size } = encode(text, { border: 0, ecc: 'M' })
  const path = data.flatMap((row, y) => row.map((on, x) => (on ? `M${x} ${y}h1v1h-1z` : ''))).join('')
  const side = size + QUIET * 2
  return (
    <svg role="img" aria-label={label} viewBox={`${-QUIET} ${-QUIET} ${side} ${side}`} shapeRendering="crispEdges" className="block w-full rounded-card bg-white">
      <path d={path} fill="#000" />
    </svg>
  )
}

type Shown = { at: 'loading' } | { at: 'code'; pairing: DevicePairing; until: number } | { at: 'ended' } | { at: 'failed'; text: string } | { at: 'connected'; device: DeviceInfo }

function usePairing(open: boolean) {
  const [shown, setShown] = useState<Shown>({ at: 'loading' })
  const known = useRef<Set<string> | null>(null)
  const round = useRef(0)
  const issue = useCallback(() => {
    const mine = ++round.current
    setShown({ at: 'loading' })
    const before = known.current ? Promise.resolve() : devices().then((found) => void (known.current = new Set(found.map((one) => one.id))))
    before
      .then(pairDevice)
      .then((pairing) => mine === round.current && setShown({ at: 'code', pairing, until: Date.now() + pairing.expiresIn * 1000 }))
      .catch((e: unknown) => mine === round.current && setShown({ at: 'failed', text: errorText(e) }))
  }, [])
  const renewed = useRef(0)
  useEffect(() => {
    if (!open) return
    known.current = null
    renewed.current = 0
    issue()
    return () => {
      round.current++
      void unpairDevice().catch(() => undefined)
    }
  }, [open, issue])
  useEffect(() => {
    if (shown.at !== 'code' || !shown.pairing.secure) return
    const mine = round.current
    const look = () => devices().then((found) => {
      const device = found.find((one) => one.kind === 'mobile' && !known.current?.has(one.id))
      if (device && mine === round.current) setShown({ at: 'connected', device })
    }).catch(() => undefined)
    const asking = setInterval(look, ASK_EVERY)
    const ending = setTimeout(() => {
      renewed.current += 1
      if (renewed.current <= RENEWALS) issue()
      else setShown({ at: 'ended' })
    }, shown.until - Date.now())
    return () => {
      clearInterval(asking)
      clearTimeout(ending)
    }
  }, [shown, issue])
  const again = () => {
    renewed.current = 0
    issue()
  }
  return { shown, again }
}

function Connected({ device, onClose }: { device: DeviceInfo; onClose: () => void }) {
  const t = useT()
  return (
    <FadeIn className="flex flex-col items-center gap-4 py-8 text-center">
      <span className="flex size-14 items-center justify-center rounded-full bg-success-soft text-success-fg"><Icon name="check" size={28} strokeWidth={2} /></span>
      <p className="text-lg font-medium text-fg">{t('auth.phoneConnected', { name: device.name })}</p>
      <Button variant="primary" onClick={onClose}>{t('auth.phoneDone')}</Button>
    </FadeIn>
  )
}

function Body({ shown, again, onClose }: { shown: Shown; again: () => void; onClose: () => void }) {
  const t = useT()
  if (shown.at === 'connected') return <Connected device={shown.device} onClose={onClose} />
  if (shown.at === 'failed' || shown.at === 'ended') {
    return (
      <div className="flex aspect-square flex-col items-center justify-center gap-4 rounded-card bg-inset px-6 text-center">
        <p className="text-base text-fg2">{shown.at === 'failed' ? shown.text : t('auth.phoneExpired')}</p>
        <Button icon={<Icon name="refresh" size={15} />} onClick={again}>{t('auth.phoneAgain')}</Button>
      </div>
    )
  }
  if (shown.at === 'code' && !shown.pairing.secure) return <p className="flex gap-2 rounded-card bg-warning-soft px-4 py-3 text-base text-warning-fg"><Icon name="alert" size={18} className="mt-0.5" />{t('auth.phoneNeedsHttps')}</p>
  return (
    <div className="space-y-4">
      <div className="relative mx-auto aspect-square w-full max-w-[280px]">
        {shown.at === 'code' ? <FadeIn key={shown.pairing.url}><QrCode text={shown.pairing.url} label={t('auth.phoneCode')} /></FadeIn> : <div className="flex size-full items-center justify-center rounded-card bg-inset"><Spinner size={22} /></div>}
      </div>
      <p className="text-center text-base text-muted">{t('auth.phoneScan')}</p>
    </div>
  )
}

export function PairPhone({ onConnected }: { onConnected: () => void }) {
  const t = useT()
  const [open, setOpen] = useState(false)
  const { shown, again } = usePairing(open)
  const connected = shown.at === 'connected'
  useEffect(() => {
    if (connected) onConnected()
  }, [connected, onConnected])
  return (
    <>
      <Button variant="primary" size="sm" icon={<Icon name="qr" size={15} />} onClick={() => setOpen(true)}>{t('auth.connectPhone')}</Button>
      <Dialog open={open} onOpenChange={setOpen} size="sm" title={t('auth.connectPhone')}>
        {open && <Body shown={shown} again={again} onClose={() => setOpen(false)} />}
      </Dialog>
    </>
  )
}

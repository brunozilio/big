import { useEffect, useState } from 'react'
import { api } from '@/api'
import { offerPairing } from '@/api/devices'
import type { DevicePairing, DeviceStatus, PairedDevice } from '@/api/settingsContract'
import { Button } from '@/ui/button'
import { Card } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'

type Loaded = { state: 'loading' } | { state: 'failed' } | { state: 'ready'; status: DeviceStatus }

function useDevices() {
  const [loaded, setLoaded] = useState<Loaded>({ state: 'loading' })
  const reload = () =>
    api()
      .devices()
      .then((status) => setLoaded({ state: 'ready', status }))
      .catch(() => setLoaded({ state: 'failed' }))
  useEffect(() => {
    let alive = true
    const load = () =>
      api()
        .devices()
        .then((status) => alive && setLoaded({ state: 'ready', status }))
        .catch(() => alive && setLoaded({ state: 'failed' }))
    void load()
    const timer = setInterval(load, 3000)
    return () => {
      alive = false
      clearInterval(timer)
    }
  }, [])
  return { loaded, reload }
}

function StatusBadge({ connected }: { connected: boolean }) {
  const t = useT()
  return connected ? (
    <span className="inline-flex items-center gap-1.5 rounded-full bg-success-soft px-2 py-0.5 text-xs font-medium text-success-fg">
      <Icon name="check" size={12} />
      {t('settings.connected')}
    </span>
  ) : (
    <span className="rounded-full bg-secondary px-2 py-0.5 text-xs font-medium text-muted">{t('settings.devices_notConnected')}</span>
  )
}

function DeviceRow({ device, onForget }: { device: PairedDevice; onForget: (device: string) => void }) {
  const t = useT()
  const detail = [device.kind, device.platform].filter(Boolean).join(' · ')
  return (
    <div className="flex items-center gap-3 px-4 py-3">
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm text-fg">{device.name}</p>
        {detail && <p className="truncate text-xs text-muted">{detail}</p>}
      </div>
      <StatusBadge connected={device.connected} />
      <Button size="sm" variant="ghost" onClick={() => onForget(device.device)}>{t('settings.devices_forget')}</Button>
    </div>
  )
}

function CodeShown({ pairing }: { pairing: DevicePairing }) {
  const t = useT()
  return (
    <div className="space-y-2">
      <p className="text-sm text-fg">{t('settings.devices_code')}</p>
      <code className="block truncate rounded-md bg-secondary px-2.5 py-1.5 text-sm text-fg" title={pairing.code}>{pairing.code}</code>
      <code className="block truncate rounded-md bg-secondary px-2.5 py-1.5 text-sm text-muted" title={pairing.server}>{pairing.server}</code>
    </div>
  )
}

type Pairing = { state: 'idle' } | { state: 'busy' } | { state: 'done' } | { state: 'shown'; pairing: DevicePairing } | { state: 'failed'; declined: boolean }

function PairCard({ onPaired }: { onPaired: () => void }) {
  const t = useT()
  const [pairing, setPairing] = useState<Pairing>({ state: 'idle' })
  const pair = async () => {
    setPairing({ state: 'busy' })
    try {
      const made = await api().pairDevice()
      const answer = await offerPairing(made.server, made.code)
      if (answer.ok) setPairing({ state: 'done' })
      else if (answer.reason === 'missing') setPairing({ state: 'shown', pairing: made })
      else setPairing({ state: 'failed', declined: answer.reason === 'declined' })
      onPaired()
    } catch {
      setPairing({ state: 'failed', declined: false })
    }
  }
  return (
    <Card className="space-y-3 px-4 py-4">
      <div className="flex justify-end">
        <Button size="sm" variant="primary" loading={pairing.state === 'busy'} disabled={pairing.state === 'busy'} onClick={() => void pair()}>{t('settings.devices_pair')}</Button>
      </div>
      {pairing.state === 'shown' && <CodeShown pairing={pairing.pairing} />}
      {pairing.state === 'done' && <p className="text-sm text-success-fg">{t('settings.devices_paired')}</p>}
      {pairing.state === 'failed' && <p role="alert" className="text-sm text-danger-fg">{pairing.declined ? t('settings.devices_declined') : t('settings.devices_pairFailed')}</p>}
    </Card>
  )
}

export function DevicesView() {
  const t = useT()
  const { loaded, reload } = useDevices()
  if (loaded.state === 'loading') return null
  if (loaded.state === 'failed') return <p role="alert" className="text-sm text-danger-fg">{t('settings.devices_failed')}</p>
  const { devices, kinds } = loaded.status
  const forget = (device: string) => void api().forgetDevice(device).finally(() => void reload())
  return (
    <section className="space-y-3">
      {kinds.length === 0 && <p className="text-sm text-muted">{t('settings.devices_noKinds')}</p>}
      {devices.length === 0 ? (
        <Card className="px-4 py-4"><p className="text-sm text-muted">{t('settings.devices_none')}</p></Card>
      ) : (
        <Card className="divide-y divide-border">
          {devices.map((device) => <DeviceRow key={device.device} device={device} onForget={forget} />)}
        </Card>
      )}
      <PairCard onPaired={() => void reload()} />
    </section>
  )
}

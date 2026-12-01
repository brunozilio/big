import { useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { api } from '@/api'
import { decideDevice, deviceRequest, dropTerminalCode, heldTerminalCode, whoAmI, type DeviceRequest, type Me } from '@/api/auth'
import { ApiError } from '@/api/http'
import { getState, setBranding } from '@/api/store'
import { useT } from '@/i18n'
import { Button } from '@/ui/button'
import { ProductMark } from '@/ui/domain'
import { Input } from '@/ui/form'
import { Icon } from '@/ui/icon'

type Outcome = { name: string; approved: boolean }

function Page({ children }: { children: ReactNode }) {
  return (
    <div className="flex min-h-dvh flex-col bg-bg px-4">
      <main className="mx-auto flex w-full max-w-[392px] flex-1 flex-col justify-center py-16">
        <ProductMark className="mb-6 self-center" />
        {children}
      </main>
    </div>
  )
}

function Asking({ code, request, me, onDecided }: { code: string; request: DeviceRequest; me: Me; onDecided: (outcome: Outcome) => void }) {
  const t = useT()
  const [busy, setBusy] = useState<boolean | null>(null)
  const [error, setError] = useState<string | null>(null)
  const decide = (approve: boolean) => {
    setBusy(approve)
    setError(null)
    decideDevice(code, approve)
      .then(() => {
        dropTerminalCode()
        onDecided({ name: request.name, approved: approve })
      })
      .catch((err: unknown) => setError(err instanceof ApiError ? err.message : t('auth.terminalFailed')))
      .finally(() => setBusy(null))
  }
  return (
    <>
      <h1 className="text-center text-xl font-semibold text-fg">{t('auth.terminalTitle')}</h1>
      <p className="mb-6 text-center text-base text-muted">{t('auth.terminalAs', { email: me.user.email })}</p>
      <div className="rounded-card bg-surface px-4 py-5 text-center shadow-card">
        <p className="flex items-center justify-center gap-2 text-base text-fg2">
          <Icon name="terminal" size={16} className="text-muted" />
          <span className="truncate">{request.name}</span>
        </p>
        <p className="mt-3 font-mono text-2xl font-semibold tracking-widest text-fg">{code}</p>
        <p className="mt-2 text-sm text-muted">{t('auth.terminalCompare')}</p>
      </div>
      {error && <p className="mt-3 text-center text-sm text-danger-fg">{error}</p>}
      <div className="mt-6 grid grid-cols-2 gap-3">
        <Button loading={busy === false} disabled={busy !== null} onClick={() => decide(false)}>{t('auth.terminalDeny')}</Button>
        <Button variant="primary" loading={busy === true} disabled={busy !== null} onClick={() => decide(true)}>{t('auth.terminalAllow')}</Button>
      </div>
    </>
  )
}

function Typing({ error, onCode }: { error: string | null; onCode: (code: string) => void }) {
  const t = useT()
  const [typed, setTyped] = useState('')
  const submit = (e: FormEvent) => {
    e.preventDefault()
    onCode(spelled(typed))
  }
  return (
    <form onSubmit={submit} className="space-y-3">
      <label className="block">
        <span className="mb-1.5 block text-sm font-medium text-fg2">{t('auth.terminalCode')}</span>
        <Input autoFocus autoComplete="off" spellCheck={false} value={typed} onChange={(e) => setTyped(e.target.value.toUpperCase())} placeholder="XXXX-XXXX" className="font-mono" />
      </label>
      {error && <p className="text-sm text-danger-fg">{error}</p>}
      <Button type="submit" variant="primary" className="w-full" disabled={plain(typed).length !== 8}>{t('auth.continue')}</Button>
    </form>
  )
}

function plain(code: string): string {
  return code.replace(/[^a-z0-9]/gi, '').toUpperCase()
}

function spelled(code: string): string {
  const letters = plain(code)
  return `${letters.slice(0, 4)}-${letters.slice(4)}`
}

function Done({ outcome }: { outcome: Outcome }) {
  const t = useT()
  return (
    <div className="flex flex-col items-center text-center" role="status">
      <Icon name={outcome.approved ? 'checkCircle' : 'close'} size={28} className={outcome.approved ? 'text-success' : 'text-muted'} />
      <h1 className="mt-3 text-xl font-semibold text-fg">{outcome.approved ? t('auth.terminalConnected', { name: outcome.name }) : t('auth.terminalDenied')}</h1>
      <p className="text-base text-muted">{t('auth.terminalClose')}</p>
    </div>
  )
}

export function Terminal() {
  const t = useT()
  const [code, setCode] = useState(() => heldTerminalCode())
  const [me, setMe] = useState<Me | null>(null)
  const [request, setRequest] = useState<DeviceRequest | null>(null)
  const [outcome, setOutcome] = useState<Outcome | null>(null)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    if (!getState().branding) api().branding().then(setBranding).catch(() => undefined)
    whoAmI().then(setMe).catch(() => undefined)
  }, [])
  useEffect(() => {
    if (!code) return
    setError(null)
    deviceRequest(code)
      .then(setRequest)
      .catch((err: unknown) => {
        dropTerminalCode()
        setCode('')
        setError(err instanceof ApiError ? err.message : t('auth.terminalFailed'))
      })
  }, [code, t])
  if (!me) return <Page>{null}</Page>
  if (me.mode === 'local') return <Page><p className="text-center text-base text-muted">{t('auth.terminalLocal')}</p></Page>
  if (outcome) return <Page><Done outcome={outcome} /></Page>
  if (code && request) return <Page><Asking code={spelled(code)} request={request} me={me} onDecided={setOutcome} /></Page>
  return <Page>{code ? null : <Typing error={error} onCode={setCode} />}</Page>
}

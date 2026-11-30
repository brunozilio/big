import { motion } from 'framer-motion'
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { api, isMock } from '@/api'
import type { Connection, FormField, Provider, SignInPoll, WayOffers } from '@/api/contract'
import { askSignIn, describeAgent, type AgentTexts } from '@/api/devices'
import { errorText, useStore } from '@/api/store'
import { Button } from '@/ui/button'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { tweenClose } from '@/ui/motion'
import { Dialog } from '@/ui/overlay'
import { type T, useLanguage, useT } from '@/i18n'
import { accountDescription } from './ConnectionCard'
import {
  AccountChoice,
  BrowserWait,
  ConnectHeader,
  ConnectedAccounts,
  DeviceCode,
  Resuming,
  SignedIn,
  SignInError,
  SignInFields,
  usePolling,
  type ChoosePoll,
  type DeviceStart,
  type RedirectStart,
} from './SignInSteps'

type Step =
  | { kind: 'start' }
  | { kind: 'resume'; flow: string }
  | { kind: 'device'; start: DeviceStart }
  | { kind: 'browser'; start: RedirectStart; relaying?: boolean; texts?: AgentTexts }
  | { kind: 'choose'; flow: string; poll: ChoosePoll }
  | { kind: 'done'; connection: Connection }

interface Way {
  method?: string
  fields: FormField[]
  button: string
  site: string
  offers?: WayOffers
}

function wayOf(provider: Provider, method: string | null, t: T): Way {
  const alternative = provider.alternatives?.find((a) => a.key === method)
  if (method && alternative) return { method, fields: alternative.fields, button: alternative.button, site: alternative.site, offers: alternative.offers }
  return { method: provider.method, fields: provider.fields, button: provider.button ?? t('settings.signIn_with', { name: provider.name }), site: provider.site ?? t('settings.signIn_site', { name: provider.name }), offers: provider.offers }
}

function offersText(offers: WayOffers, t: T): string {
  const capabilities = offers.capabilities.join(', ')
  if (offers.actions === 1) return t('settings.signIn_offersOne', { capabilities })
  return t('settings.signIn_offers', { capabilities, count: offers.actions })
}

function flowOf(step: Step): string | null {
  if (step.kind === 'resume') return step.flow
  if (step.kind === 'device') return step.start.flow
  if (step.kind === 'browser' && (!step.start.paste || step.start.relay)) return step.start.flow
  return null
}

interface Primary {
  label: string
  onClick?: () => void
  disabled?: boolean
  loading?: boolean
  icon?: boolean
}

function firstStep(resume: string | null): Step {
  return resume ? { kind: 'resume', flow: resume } : { kind: 'start' }
}

function useSignIn(provider: Provider | null, way: Way | null, fields: Record<string, string>, account: Connection | null, resume: string | null, onClose: () => void) {
  const [step, setStep] = useState<Step>(() => firstStep(resume))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [choice, setChoice] = useState<string | null>(null)
  const [pasted, setPasted] = useState('')
  const opened = useRef<Window | null>(null)
  const current = useRef<string | null>(null)
  const language = useLanguage()
  const key = provider?.key
  useEffect(() => {
    current.current = null
    setStep(firstStep(resume))
    setBusy(false)
    setError(null)
    setChoice(null)
    setPasted('')
  }, [key, resume])
  const fail = (message: string) => {
    setError(message)
    setStep({ kind: 'start' })
  }
  const answered = (flow: string) => (answer: SignInPoll) => {
    if (answer.state === 'done') comeBack(opened)
    if (answer.state === 'done' && resume) onClose()
    else if (answer.state === 'done') setStep({ kind: 'done', connection: answer.connection })
    else if (answer.state === 'failed') fail(answer.message)
    else if (answer.state === 'choose') setStep({ kind: 'choose', flow, poll: answer })
  }
  const flow = flowOf(step)
  usePolling(flow, step.kind === 'device' ? step.start.interval : 1, answered(flow ?? ''), fail)
  const run = (work: Promise<void>) => {
    setBusy(true)
    work.catch((e: unknown) => setError(errorText(e))).finally(() => setBusy(false))
  }
  const begin = () => {
    if (!provider || !way) return
    setError(null)
    setPasted('')
    setChoice(null)
    run(api().startSignIn(provider.key, fields, way.method, account?.id).then((start) => {
      current.current = start.flow
      if (start.kind === 'token') return setStep({ kind: 'resume', flow: start.flow })
      if (start.kind === 'redirect' && start.relay) return relayThenLeave(start, start.relay)
      if (start.kind === 'redirect' && !start.paste && !start.opened && !isMock()) leave(start, opened)
      if (start.kind === 'device' && !start.code && !start.opened && !isMock()) opened.current = openApart(start.url)
      setStep(start.kind === 'device' ? { kind: 'device', start } : { kind: 'browser', start })
    }))
  }
  const relayThenLeave = (start: RedirectStart, relay: NonNullable<RedirectStart['relay']>) => {
    setStep({ kind: 'browser', start, relaying: true })
    void describeAgent(language).then(async (described) => {
      const texts = described?.texts
      const offered = described?.offers.includes('sign-in') === true
      if (offered && current.current === start.flow) setStep({ kind: 'browser', start, relaying: true, texts })
      const answer = offered ? await askSignIn(relay, start.url) : { ok: false, opened: false }
      if (current.current !== start.flow) return
      setStep({ kind: 'browser', start, texts })
      if (!answer.opened && !isMock()) leave(start, opened)
    })
  }
  const send = (flowId: string, extra: { code?: string; choice?: string }) => {
    setError(null)
    run(api().pollSignIn({ flow: flowId, ...extra }).then(answered(flowId)))
  }
  const disconnect = (id: string, after?: () => void) => {
    setError(null)
    run(api().disconnect(id).then(() => after?.()))
  }
  return { step, busy, error, choice, setChoice, pasted, setPasted, begin, send, disconnect }
}

function openApart(url: string): Window | null {
  try {
    const tab = globalThis.open?.(url, '_blank') ?? null
    if (tab) tab.opener = null
    return tab
  } catch {
    return null
  }
}

function comeBack(opened: { current: Window | null }) {
  opened.current?.close()
  opened.current = null
  globalThis.focus?.()
}

function leave(start: RedirectStart, opened: { current: Window | null }) {
  if (start.returns) globalThis.location.assign(start.url)
  else opened.current = openApart(start.url)
}

function primaryOf(signIn: ReturnType<typeof useSignIn>, way: Way, ready: boolean, held: Connection[], onClose: () => void, t: T): Primary {
  const { step, busy } = signIn
  const lapsed = held.some((c) => c.status === 'error')
  const start = lapsed ? t('settings.reconnect') : held.length > 0 ? t('settings.addAccount') : way.button
  if (step.kind === 'start') return { label: start, onClick: signIn.begin, disabled: !ready, loading: busy, icon: true }
  if (step.kind === 'browser' && step.start.paste) return { label: t('settings.signIn_finish'), onClick: () => signIn.send(step.start.flow, { code: signIn.pasted.trim() }), disabled: !signIn.pasted.trim(), loading: busy }
  if (step.kind === 'choose') return { label: t('settings.save'), onClick: () => signIn.choice && signIn.send(step.flow, { choice: signIn.choice }), disabled: !signIn.choice, loading: busy }
  if (step.kind === 'done') return { label: t('settings.signIn_finish'), onClick: onClose }
  return { label: t('settings.signIn_waiting'), loading: true }
}

function customDialog(accounts: Connection[], id: string | null | undefined, custom: boolean | undefined) {
  if (!custom) return { account: null, gone: false, listed: accounts }
  const account = accounts.find((c) => c.id === id) ?? null
  return { account, gone: !!id && !account, listed: [] }
}

function Body({ signIn, way, accounts, fields, onField, toggle }: { signIn: ReturnType<typeof useSignIn>; way: Way; accounts: Connection[]; fields: Record<string, string>; onField: (name: string, value: string) => void; toggle: ReactNode }) {
  const { step } = signIn
  if (step.kind === 'resume') return <Resuming />
  if (step.kind === 'device') return <DeviceCode site={way.site} start={step.start} />
  if (step.kind === 'browser') return <BrowserWait site={way.site} start={step.start} relaying={step.relaying} texts={step.texts} pasted={signIn.pasted} onPasted={signIn.setPasted} />
  if (step.kind === 'choose') return <AccountChoice poll={step.poll} choice={signIn.choice} onChoice={signIn.setChoice} />
  if (step.kind === 'done') return <SignedIn connection={step.connection} />
  return (
    <div className="space-y-4">
      <ConnectedAccounts accounts={accounts} onDisconnect={(id) => signIn.disconnect(id)} />
      <SignInFields fields={way.fields} values={fields} onChange={onField} />
      {toggle}
    </div>
  )
}

export function ConnectDialog({ provider: key, account: accountId, resume, onClose }: { provider: string | null; account?: string | null; resume?: string | null; onClose: () => void }) {
  const t = useT()
  const provider = useStore((s) => s.connections?.providers.find((p) => p.key === key) ?? null)
  const all = useStore((s) => s.connections?.connections)
  const accounts = (all ?? []).filter((c) => c.provider === key)
  const { account, gone, listed } = customDialog(accounts, accountId, provider?.custom)
  const [method, setMethod] = useState<string | null>(null)
  const [fields, setFields] = useState<Record<string, string>>({})
  const way = provider ? wayOf(provider, method, t) : null
  const signIn = useSignIn(provider, way, fields, account, resume ?? null, onClose)
  useEffect(() => setMethod(null), [key])
  useEffect(() => {
    setFields(Object.fromEntries((way?.fields ?? []).map((f) => [f.name, account?.fields?.[f.name] ?? f.value ?? ''])))
  }, [way?.fields, account?.id])
  const ready = !way?.fields.some((f) => !f.optional && !fields[f.name]?.trim())
  const primary = way ? primaryOf(signIn, way, ready, account ? [account] : listed, onClose, t) : null
  const held = account && signIn.step.kind === 'start' ? account : null
  const settled = held && held.status !== 'error'
  const leaveAccount = held && <Button variant="ghost" className="mr-auto" loading={signIn.busy} onClick={() => signIn.disconnect(held.id, onClose)}>{t('settings.signIn_disconnect')}</Button>
  const footer = settled ? (
    <>
      {leaveAccount}
      <Button variant="primary" onClick={onClose}>{t('settings.close')}</Button>
    </>
  ) : primary && (
    <>
      {leaveAccount}
      {signIn.step.kind !== 'done' && <Button variant="ghost" onClick={onClose}>{t('settings.cancel')}</Button>}
      <Button variant="primary" className="min-w-[132px]" loading={primary.loading} disabled={primary.disabled} onClick={primary.onClick}>
        {primary.label}
        {primary.icon && !primary.loading && <Icon name="arrowUpRight" size={15} />}
      </Button>
    </>
  )
  const ways = [
    ...(method && provider ? [{ key: null, label: provider.label ?? t('settings.signIn_withAccount', { name: provider.name }) }] : []),
    ...(provider?.alternatives ?? []).filter((a) => a.key !== method).map((a) => ({ key: a.key, label: a.label })),
  ]
  const offers = ways.length > 0 && signIn.step.kind === 'start' && way?.offers && (
    <p className="text-sm text-muted">{offersText(way.offers, t)}</p>
  )
  const toggle = ways.length > 0 && (
    <div className="flex flex-col gap-2">
      {offers}
      <div className="flex flex-wrap gap-x-4 gap-y-1">
      {ways.map((w) => (
        <button key={w.key ?? ''} type="button" onClick={() => setMethod(w.key)} className="text-sm text-muted underline decoration-line-strong underline-offset-4 transition-colors hover:text-fg">
          {w.label}
        </button>
      ))}
      </div>
    </div>
  )
  return (
    <Dialog open={!!provider && !gone} onOpenChange={(o) => !o && !signIn.busy && onClose()} title={settled ? t('settings.connected') : provider ? t('settings.signIn_title', { name: account?.label ?? provider.name }) : ''} footer={footer}>
      {provider && way && (
        <div className={cn('flex flex-col gap-4', !settled && 'min-h-[242px]')}>
          <ConnectHeader logo={provider.logo} name={account?.label ?? provider.name} description={account ? accountDescription(provider, account) : provider.description} />
          {settled ? held.reason && <p className="text-sm text-muted">{held.reason}</p> : (
            <motion.div key={`${signIn.step.kind}-${method ?? ''}`} initial={{ opacity: 0, y: 4 }} animate={{ opacity: 1, y: 0 }} transition={tweenClose}>
              <Body signIn={signIn} way={way} accounts={listed} fields={fields} onField={(name, value) => setFields((v) => ({ ...v, [name]: value }))} toggle={toggle} />
            </motion.div>
          )}
          <SignInError message={signIn.error} />
        </div>
      )}
    </Dialog>
  )
}

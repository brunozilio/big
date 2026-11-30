import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { Button } from '@/ui/button'
import { ChatMarkdown } from '@/ui/chatMarkdown'
import { cn } from '@/ui/cn'
import { ProviderLogo } from '@/ui/domain'
import { Textarea } from '@/ui/form'
import { Icon, isIconName } from '@/ui/icon'
import { Collapse, motion, tween } from '@/ui/motion'
import { useLanguage, useT, type T } from '@/i18n'
import { ResolvedCheck, useSend, type Respond } from './actionBlocks'
import { AgentMark, type Ev } from './events'
import { parsePlan, structured, type ParsedSection } from './planDoc'

export interface PlanDestination {
  name: string
  logo?: string
}

export const PlanTarget = createContext<PlanDestination | null>(null)

function Md({ text, className }: { text: string; className?: string }) {
  return (
    <div className={cn('prose-chat min-w-0 [&>*:last-child]:mb-0', className)}>
      <ChatMarkdown text={text} />
    </div>
  )
}

function Heading({ section }: { section: ParsedSection }) {
  const language = useLanguage()
  const icon = section.known?.icon
  return (
    <p className="mb-2.5 flex items-center gap-2 text-base font-semibold text-fg">
      <Icon name={icon && isIconName(icon) ? icon : 'document'} size={16} className="text-muted" />
      {section.known?.label?.(language) ?? section.heading}
    </p>
  )
}

function Steps({ items }: { items: string[] }) {
  return (
    <ol className="space-y-3">
      {items.map((item, i) => (
        <li key={i} className="flex gap-3">
          <span className="mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-full bg-subtle text-sm font-medium tabular-nums text-fg2 shadow-[0_0_0_1px_rgb(var(--border))]">{i + 1}</span>
          <Md text={item} className="flex-1" />
        </li>
      ))}
    </ol>
  )
}

const numbered = (body: string) => /^\s{0,3}\d+[.)]\s/.test(body)

function SectionBody({ section }: { section: ParsedSection }) {
  const View = section.known?.view
  if (View) return <View section={section} />
  if (section.items.length > 0 && numbered(section.body)) return <Steps items={section.items} />
  return <Md text={section.body} />
}

function PlanBody({ text }: { text: string }) {
  const doc = useMemo(() => parsePlan(text), [text])
  if (!structured(doc)) return <div className="px-5 py-4"><Md text={text} /></div>
  return (
    <div className="space-y-6 px-5 py-5">
      {doc.intro && <Md text={doc.intro} />}
      {doc.sections.filter((s) => s.body).map((s, i) => (
        <section key={`${i}-${s.heading}`}>
          <Heading section={s} />
          <SectionBody section={s} />
        </section>
      ))}
    </div>
  )
}

const titleOf = (text: string, t: T) => parsePlan(text).title ?? t('plan.defaultTitle')

const statusTone = { pending: 'bg-info-soft text-info-fg', approved: 'bg-success-soft text-success-fg', revised: 'bg-subtle text-muted' } as const

function Header({ event }: { event: Ev<'plan'> }) {
  const t = useT()
  const label = t(`plan.status_${event.resolution}`)
  const tone = statusTone[event.resolution]
  return (
    <div className="flex items-center gap-3 border-b px-5 py-4">
      <AgentMark size={20} agent={event.agent} />
      <div className="min-w-0 flex-1">
        <p className="truncate text-lg font-medium tracking-tightish text-fg">{titleOf(event.text, t)}</p>
      </div>
      <span className={cn('shrink-0 rounded-full px-2.5 py-1 text-sm font-medium', tone)}>{label}</span>
    </div>
  )
}

function Decide({ event, readOnly, respond }: { event: Ev<'plan'>; readOnly?: boolean; respond: Respond }) {
  const t = useT()
  const target = useContext(PlanTarget)
  const { busy, error, send } = useSend(respond)
  const [revising, setRevising] = useState(false)
  const [feedback, setFeedback] = useState('')
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!revising) return
    const timer = setTimeout(() => box.current?.scrollIntoView({ behavior: 'smooth', block: 'end' }), 250)
    return () => clearTimeout(timer)
  }, [revising])
  const approve: ReactNode = target ? t('plan.createIn', { name: target.name }) : t('plan.approve')
  const icon = target?.logo ? <ProviderLogo logo={target.logo} name={target.name} size={15} /> : <Icon name="check" size={15} />
  return (
    <div ref={box} className="border-t bg-subtle px-5 py-4">
      <Collapse open={revising}>
        <Textarea rows={3} value={feedback} onChange={(e) => setFeedback(e.target.value)} placeholder={t('plan.feedbackPlaceholder')} className="mb-3 bg-surface" />
      </Collapse>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
        {error ? (
          <p role="alert" className="flex min-w-0 flex-1 items-center gap-1.5 text-md text-danger-fg">
            <Icon name="alert" size={14} className="shrink-0" />
            {error}
          </p>
        ) : (
          <p className="min-w-0 flex-1 text-md text-muted">
            {revising ? t('plan.revisingHint') : target ? null : t('plan.approveHint')}
          </p>
        )}
        <div className="flex shrink-0 gap-2">
          {revising ? (
            <>
              <Button size="sm" variant="ghost" onClick={() => setRevising(false)}>{t('plan.cancel')}</Button>
              <Button size="sm" variant="primary" disabled={readOnly || busy || !feedback.trim()} onClick={() => send(event.id, { kind: 'plan', decision: 'revise', feedback: feedback.trim() })}>{t('plan.sendChanges')}</Button>
            </>
          ) : (
            <>
              <Button size="sm" disabled={readOnly || busy} onClick={() => setRevising(true)}>{t('plan.requestChanges')}</Button>
              <Button size="sm" variant="primary" icon={icon} loading={busy} disabled={readOnly} onClick={() => send(event.id, { kind: 'plan', decision: 'approve' })}>{approve}</Button>
            </>
          )}
        </div>
      </div>
    </div>
  )
}

export function PlanBlock({ event, readOnly, respond }: { event: Ev<'plan'>; readOnly?: boolean; respond: Respond }) {
  const t = useT()
  return (
    <motion.div initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} transition={tween} className={cn('overflow-hidden rounded-card bg-surface shadow-card', event.resolution === 'revised' && 'opacity-60')}>
      <Header event={event} />
      <PlanBody text={event.text} />
      {event.resolution === 'pending' ? (
        <Decide event={event} readOnly={readOnly} respond={respond} />
      ) : (
        <p className="flex items-center gap-2 border-t px-5 py-3 text-md text-muted">
          <ResolvedCheck tone={event.resolution === 'approved' ? 'success' : 'danger'} />
          {event.resolution === 'approved' ? t('plan.approved') : event.feedback ? t('plan.changesRequestedWith', { feedback: event.feedback }) : t('plan.changesRequested')}
        </p>
      )}
    </motion.div>
  )
}

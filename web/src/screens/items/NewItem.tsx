import { AnimatePresence, motion } from 'framer-motion'
import { forwardRef, useEffect, useMemo, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { useNavigate } from 'react-router-dom'
import { api } from '@/api'
import type { Application, Item, NewGit } from '@/api/contract'
import { errorText, setItems, useStore } from '@/api/store'
import { Composer, type ComposerImport } from '@/chat/Composer'
import { useRememberedModel, useRememberedTuning } from '@/chat/remembered'
import { currentLanguage, translate, useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { CHIP } from '@/ui/chipPicker'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { tween } from '@/ui/motion'
import { Popover } from '@/ui/overlay'
import { offersOf, PickIcon, PickPanel, sourcesOf, type Chosen, type Offer, type Place } from './picks'
import { rememberApplication, rememberedApplication } from './projects'

function ApplicationList({ applications, chosen, onChoose, onAdd }: { applications: Application[]; chosen: Application | null; onChoose: (application: Application) => void; onAdd: () => void }) {
  const t = useT()
  const row = 'flex h-9 w-full items-center gap-2.5 rounded-control-sm px-2.5 text-left text-base text-fg2 transition-colors hover:bg-hover hover:text-fg'
  return (
    <div role="dialog" aria-label={t('items.application')}>
      <ul>
        {applications.map((a) => (
          <li key={a.id}>
            <button onClick={() => onChoose(a)} className={row}>
              <Icon name="apps" size={14} className="shrink-0 text-muted" />
              <span className="min-w-0 flex-1 truncate">{a.name}</span>
              {a.id === chosen?.id && <Icon name="check" size={15} className="shrink-0 text-fg" />}
            </button>
          </li>
        ))}
        <li>
          <button onClick={onAdd} className={row}>
            <Icon name="plus" size={15} className="shrink-0 text-muted" />
            <span className="min-w-0 flex-1 truncate">{t('items.addApplication')}</span>
          </button>
        </li>
      </ul>
    </div>
  )
}

function InlinePick({ open, onOpenChange, trigger, children }: { open: boolean; onOpenChange: (open: boolean) => void; trigger: ReactNode; children: ReactNode }) {
  return (
    <Popover open={open} onOpenChange={onOpenChange} side="top" align="start" className="w-[360px] max-w-[calc(100vw-24px)]" trigger={trigger}>
      {children}
    </Popover>
  )
}

const ChipButton = forwardRef<HTMLButtonElement, { icon: ReactNode; label: string } & ButtonHTMLAttributes<HTMLButtonElement>>(function ChipButton({ icon, label, ...rest }, ref) {
  return (
    <button ref={ref} {...rest} className={cn(CHIP, 'max-w-[220px]')}>
      {icon}
      <span className="truncate">{label}</span>
    </button>
  )
})

export function placesOf(application: Application | null): Place[] {
  if (!application) return [{ id: '', name: translate(currentLanguage(), 'items.repository') }]
  return application.repositories.map((r) => ({ id: r.id, name: Object.values(r.bindings ?? {})[0]?.value ?? r.directory.split('/').filter(Boolean).pop() ?? r.directory }))
}

export function gitOf(bases: Record<string, string>, places: Place[]): NewGit | undefined {
  const entries = places.flatMap((p) => {
    const base = bases[p.id]?.trim()
    return base ? [[p.id, { base }] as const] : []
  })
  return entries.length ? Object.fromEntries(entries) : undefined
}

export function chosenBranches(bases: Record<string, string>, places: Place[]): string[] {
  return [...new Set(places.map((p) => bases[p.id]?.trim()).filter((name): name is string => !!name))]
}

export function excludedBy(chosen: Chosen[]): Set<string> {
  return new Set(chosen.flatMap((c) => c.offer.spec.excludes))
}

function BranchChip({ offer, names, open, onOpenChange, onClear, children }: { offer: Offer; names: string[]; open: boolean; onOpenChange: (open: boolean) => void; onClear: () => void; children: ReactNode }) {
  const t = useT()
  const label = names.length > 1 ? t('items.source_branch') : names[0] ?? offer.spec.label
  const trigger = (
    <button aria-label={names.length ? t('items.baseBranch', { name: names.join(', ') }) : offer.spec.label} className="flex min-w-0 items-center gap-1.5 outline-none">
      <PickIcon offer={offer} size={14} className="shrink-0 text-muted" />
      <span className="truncate">{label}</span>
    </button>
  )
  return (
    <span className={cn(CHIP, 'max-w-[220px] gap-1', names.length > 0 && 'pr-1')}>
      <InlinePick open={open} onOpenChange={onOpenChange} trigger={trigger}>{children}</InlinePick>
      {names.length > 0 && <IconButton tooltip={t('items.removeBranch')} size="sm" onClick={onClear}><Icon name="close" size={13} /></IconButton>}
    </span>
  )
}

function ChosenCards({ chosen, busy, onStart, onRemove }: { chosen: Chosen[]; busy: boolean; onStart: () => void; onRemove: (c: Chosen) => void }) {
  const t = useT()
  return (
    <AnimatePresence initial={false}>
      {chosen.map((c) => (
        <motion.div key={c.offer.id} initial={{ opacity: 0, y: -4 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: -4 }} transition={tween} className="flex items-center gap-2.5 rounded-card bg-surface px-3 py-2 shadow-card">
          <PickIcon offer={c.offer} className="shrink-0 text-fg2" />
          <span className="shrink-0 whitespace-nowrap text-base text-fg2">{c.row.key}</span>
          <span className="min-w-0 flex-1 truncate text-base text-fg">{c.row.title}</span>
          <Button size="sm" variant="primary" loading={busy} onClick={onStart}>{c.offer.spec.start ?? t('items.start')}</Button>
          <IconButton tooltip={t('items.removePick', { subject: c.row.key })} size="sm" onClick={() => onRemove(c)}><Icon name="close" size={15} /></IconButton>
        </motion.div>
      ))}
    </AnimatePresence>
  )
}

function importsOf(offers: Offer[], hidden: Set<string>, onPick: (offer: Offer) => void): ComposerImport[] {
  return offers
    .filter((o) => !hidden.has(o.spec.key))
    .map((o) => ({ key: o.id, label: o.spec.label, icon: <PickIcon offer={o} size={16} />, onSelect: () => onPick(o) }))
}

type Picking = Offer | 'application' | null

function useApplication(): [Application | null, Application[], (next: Application) => void] {
  const applications = useStore((s) => s.applications)
  const [chosenId, setChosenId] = useState<string | null>(() => rememberedApplication())
  const chosen = useMemo(() => {
    const listed = applications ?? []
    return listed.find((a) => a.id === chosenId) ?? listed[0] ?? null
  }, [applications, chosenId])
  const choose = (next: Application) => {
    setChosenId(next.id)
    rememberApplication(next.id)
  }
  return [chosen, applications ?? [], choose]
}

function useComposerModel() {
  const [remembered, setModel] = useRememberedModel()
  const models = useStore((s) => s.models)
  const defaultModel = models?.default ?? null
  const model = remembered && models?.models.some((m) => m.id === remembered) ? remembered : null
  const [tuning, setTuning] = useRememberedTuning({ effort: 'medium', fast: false })
  return { model, setModel, defaultModel, tuning, setTuning }
}

interface LeadingProps {
  picking: Picking
  onPicking: (next: Picking) => void
  panel: (offer: Offer) => ReactNode
  baseOffer: Offer | undefined
  branchNames: string[]
  onClearBases: () => void
  application: Application | null
  applications: Application[]
  onApplication: (next: Application) => void
  onAddApplication: () => void
}

const SETTLE_MS = 300

function Leading({ picking, onPicking, panel, baseOffer, branchNames, onClearBases, application, applications, onApplication, onAddApplication }: LeadingProps) {
  const t = useT()
  const opened = useRef(0)
  useEffect(() => {
    if (picking) opened.current = Date.now()
  }, [picking])
  const closing = (open: boolean) => !open && Date.now() - opened.current > SETTLE_MS && onPicking(null)
  const offer = picking && picking !== 'application' ? picking : null
  const onBase = !!offer && offer === baseOffer
  return (
    <>
      {picking === 'application' && (
        <InlinePick open onOpenChange={closing} trigger={<ChipButton icon={<Icon name="apps" size={14} className="shrink-0 text-muted" />} label={application?.name ?? t('items.application')} />}>
          <ApplicationList applications={applications} chosen={application} onChoose={(next) => (onApplication(next), onPicking(null))} onAdd={onAddApplication} />
        </InlinePick>
      )}
      {offer && !onBase && (
        <InlinePick open onOpenChange={closing} trigger={<ChipButton icon={<PickIcon offer={offer} size={14} className="shrink-0 text-muted" />} label={offer.spec.label} />}>
          {panel(offer)}
        </InlinePick>
      )}
      {baseOffer && (branchNames.length > 0 || onBase) && (
        <BranchChip offer={baseOffer} names={branchNames} open={onBase} onOpenChange={(open) => (open ? onPicking(baseOffer) : closing(false))} onClear={onClearBases}>
          {panel(baseOffer)}
        </BranchChip>
      )}
    </>
  )
}

export function NewItem({ onCreated, onAsked }: { onCreated: (it: Item) => void; onAsked?: (it: Item) => void }) {
  const [busy, setBusy] = useState(false)
  const [chosen, setChosen] = useState<Chosen[]>([])
  const [picking, setPicking] = useState<Picking>(null)
  const [bases, setBases] = useState<Record<string, string>>({})
  const [error, setError] = useState<string | null>(null)
  const navigate = useNavigate()
  const t = useT()
  const { model, setModel, defaultModel, tuning, setTuning } = useComposerModel()
  const connections = useStore((s) => s.connections)
  const offers = useMemo(() => offersOf(connections), [connections])
  const [application, applications, chooseApplication] = useApplication()
  const places = useMemo(() => placesOf(application), [application])
  const hidden = excludedBy(chosen)
  const baseOffer = offers.find((o) => o.spec.becomes === 'base' && !hidden.has(o.spec.key))
  const branchNames = baseOffer ? chosenBranches(bases, places) : []
  const applicationItem: ComposerImport = { key: 'application', label: application ? t('items.applicationNamed', { name: application.name }) : t('items.application'), icon: <Icon name="apps" size={16} />, onSelect: () => setPicking('application') }
  const imports = [applicationItem, ...importsOf(offers, hidden, setPicking)]
  const reset = () => (setChosen([]), setBases({}))
  const pick = (next: Chosen) => {
    setChosen((had) => [...had.filter((c) => c.offer.spec.key !== next.offer.spec.key), next])
    if (next.offer.spec.excludes.length > 0) setBases({})
    setPicking(null)
  }
  const switchTo = (next: Application) => {
    chooseApplication(next)
    setBases({})
    setChosen((had) => had.filter((c) => c.offer.spec.scope !== 'repository'))
  }
  const done = (it: Item) => setItems((items) => (items.some((x) => x.id === it.id) ? items : [it, ...items]))
  const start = (text: string, attachments: string[]) => {
    const chosenModel = model ?? defaultModel
    if ((chosen.length === 0 && !text) || !chosenModel) return
    setBusy(true)
    setError(null)
    const git = baseOffer ? gitOf(bases, places) : undefined
    api()
      .createItem({ application: application?.id ?? null, text, issue: null, sources: sourcesOf(chosen), git, model: chosenModel, ...tuning, attachments })
      .then((it) => (done(it), reset(), onCreated(it)))
      .catch((e: unknown) => setError(errorText(e)))
      .finally(() => setBusy(false))
  }
  const ask = (text: string) => {
    setBusy(true)
    setError(null)
    api()
      .btw({ text, application: application?.id ?? null, model: model ?? defaultModel })
      .then((it) => (done(it), onCreated(it), onAsked?.(it)))
      .catch((e: unknown) => setError(errorText(e)))
      .finally(() => setBusy(false))
  }
  const panel = (offer: Offer) => <PickPanel key={offer.id} offer={offer} application={application} places={places} bases={bases} onPick={pick} onBases={setBases} onClose={() => setPicking(null)} />
  const last = chosen[chosen.length - 1]
  return (
    <div className="mb-8 space-y-2">
      <ChosenCards chosen={chosen} busy={busy} onStart={() => start('', [])} onRemove={(c) => setChosen((had) => had.filter((x) => x !== c))} />
      <Composer
        autoFocus
        placeholder={last ? t('items.instructionsFor', { subject: last.row.key }) : t('items.whatToDo')}
        disabled={busy}
        allowEmpty={chosen.length > 0}
        model={model}
        onModel={setModel}
        tuning={tuning}
        onTuning={setTuning}
        imports={imports}
        leading={<Leading picking={picking} onPicking={setPicking} panel={panel} baseOffer={baseOffer} branchNames={branchNames} onClearBases={() => setBases({})} application={application} applications={applications} onApplication={switchTo} onAddApplication={() => navigate('/settings/applications?edit=new')} />}
        onSubmit={(input) => start(input.text, input.attachments)}
        onBtw={ask}
      />
      {error && <p role="alert" className="px-2 text-sm text-danger-fg">{error}</p>}
    </div>
  )
}

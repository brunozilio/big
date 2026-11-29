import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { useNavigate } from 'react-router-dom'
import { api } from '@/api'
import type { Application, Item, NewGit } from '@/api/contract'
import { errorText, setItems, useStore } from '@/api/store'
import { Composer, type ComposerImport } from '@/chat/Composer'
import { useRememberedModel, useRememberedTuning } from '@/chat/remembered'
import { currentLanguage, translate, useT } from '@/i18n'
import { IconButton } from '@/ui/button'
import { CHIP } from '@/ui/chipPicker'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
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
    <Popover open={open} onOpenChange={onOpenChange} side="bottom" align="start" className="w-[360px] max-w-[calc(100vw-24px)]" trigger={trigger}>
      {children}
    </Popover>
  )
}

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

function OfferChip({ offer, names, described, removeLabel, open, onOpenChange, onClear, children }: { offer: Offer; names: string[]; described: string; removeLabel: string; open: boolean; onOpenChange: (open: boolean) => void; onClear: () => void; children: ReactNode }) {
  const label = names.length > 1 ? `${names[0]} +${names.length - 1}` : names[0] ?? offer.spec.label
  const trigger = (
    <button aria-label={names.length ? described : offer.spec.label} title={names.join(', ') || undefined} className="flex min-w-0 items-center gap-1.5 outline-none">
      <PickIcon offer={offer} size={14} className="shrink-0 text-muted" />
      <span className="truncate">{label}</span>
    </button>
  )
  return (
    <span className={cn(CHIP, 'max-w-[220px] gap-1', names.length > 0 && 'pr-1')}>
      <InlinePick open={open} onOpenChange={onOpenChange} trigger={trigger}>{children}</InlinePick>
      {names.length > 0 && <IconButton tooltip={removeLabel} size="sm" onClick={onClear}><Icon name="close" size={13} /></IconButton>}
    </span>
  )
}

function importsOf(offers: Offer[], hidden: Set<string>, onPick: (offer: Offer) => void): ComposerImport[] {
  return offers
    .filter((o) => !hidden.has(o.spec.key))
    .map((o) => ({ key: o.id, label: o.spec.label, icon: <PickIcon offer={o} size={16} />, onSelect: () => onPick(o) }))
}

type Picking = Offer | 'application' | null

function useApplication(): [Application | null, Application[], (next: Application | null) => void] {
  const applications = useStore((s) => s.applications)
  const [chosenId, setChosenId] = useState<string | null>(() => rememberedApplication())
  const chosen = useMemo(() => (applications ?? []).find((a) => a.id === chosenId) ?? null, [applications, chosenId])
  const choose = (next: Application | null) => {
    setChosenId(next?.id ?? null)
    rememberApplication(next?.id ?? null)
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
  offers: Offer[]
  chosen: Chosen[]
  onUnchoose: (offer: Offer) => void
  branchNames: string[]
  onClearBases: () => void
  application: Application | null
  applications: Application[]
  onApplication: (next: Application | null) => void
  onAddApplication: () => void
}

const SETTLE_MS = 300

function Leading({ picking, onPicking, panel, offers, chosen, onUnchoose, branchNames, onClearBases, application, applications, onApplication, onAddApplication }: LeadingProps) {
  const t = useT()
  const opened = useRef(0)
  useEffect(() => {
    if (picking) opened.current = Date.now()
  }, [picking])
  const closing = () => Date.now() - opened.current > SETTLE_MS && onPicking(null)
  const namesOf = (offer: Offer) => (offer.spec.becomes === 'base' ? branchNames : chosen.filter((c) => c.offer.id === offer.id).map((c) => c.row.key))
  return (
    <>
      {(picking === 'application' || application) && (
        <span className={cn(CHIP, 'max-w-[220px] gap-1', application && 'pr-1')}>
          <InlinePick open={picking === 'application'} onOpenChange={(open) => (open ? onPicking('application') : closing())} trigger={<button aria-label={application ? t('items.applicationNamed', { name: application.name }) : t('items.selectApplication')} className="flex min-w-0 items-center gap-1.5 outline-none"><Icon name="apps" size={14} className="shrink-0 text-muted" /><span className="truncate">{application?.name ?? t('items.selectApplication')}</span></button>}>
            <ApplicationList applications={applications} chosen={application} onChoose={(next) => (onApplication(next), onPicking(null))} onAdd={onAddApplication} />
          </InlinePick>
          {application && <IconButton tooltip={t('items.removePick', { subject: application.name })} size="sm" onClick={() => onApplication(null)}><Icon name="close" size={13} /></IconButton>}
        </span>
      )}
      {offers.map((offer) => {
        const names = namesOf(offer)
        const open = picking === offer
        if (!open && names.length === 0) return null
        const base = offer.spec.becomes === 'base'
        return (
          <OfferChip
            key={offer.id}
            offer={offer}
            names={names}
            described={base ? t('items.baseBranch', { name: names.join(', ') }) : `${offer.spec.label}: ${names.join(', ')}`}
            removeLabel={t('items.removePick', { subject: names.join(', ') })}
            open={open}
            onOpenChange={(next) => (next ? onPicking(offer) : closing())}
            onClear={() => (base ? onClearBases() : onUnchoose(offer))}
          >
            {panel(offer)}
          </OfferChip>
        )
      })}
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
  const applicationItem: ComposerImport = { key: 'application', label: t('items.selectApplication'), icon: <Icon name="apps" size={16} />, onSelect: () => setPicking('application') }
  const imports = [applicationItem, ...importsOf(offers, hidden, setPicking)]
  const reset = () => (setChosen([]), setBases({}))
  const pick = (next: Chosen) => {
    setChosen((had) => [...had.filter((c) => c.offer.spec.key !== next.offer.spec.key), next])
    if (next.offer.spec.excludes.length > 0) setBases({})
    setPicking(null)
  }
  const switchTo = (next: Application | null) => {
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
  return (
    <div className="mb-8 space-y-2">
      <Composer
        autoFocus
        placeholder={t('items.whatToDo')}
        disabled={busy}
        allowEmpty={chosen.length > 0}
        model={model}
        onModel={setModel}
        tuning={tuning}
        onTuning={setTuning}
        imports={imports}
        leading={<Leading picking={picking} onPicking={setPicking} panel={panel} offers={offers.filter((o) => !hidden.has(o.spec.key))} chosen={chosen} onUnchoose={(offer) => setChosen((had) => had.filter((c) => c.offer.id !== offer.id))} branchNames={branchNames} onClearBases={() => setBases({})} application={application} applications={applications} onApplication={switchTo} onAddApplication={() => navigate('/settings/applications?edit=new')} />}
        onSubmit={(input) => start(input.text, input.attachments)}
        onBtw={ask}
      />
      {error && <p role="alert" className="px-2 text-sm text-danger-fg">{error}</p>}
    </div>
  )
}

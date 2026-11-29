import { AnimatePresence, motion } from 'framer-motion'
import { useMemo, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { api } from '@/api'
import type { Application, Item, NewGit } from '@/api/contract'
import { errorText, setItems, useStore } from '@/api/store'
import { Composer, type ComposerImport } from '@/chat/Composer'
import { useRememberedModel, useRememberedTuning } from '@/chat/remembered'
import { currentLanguage, translate, useT } from '@/i18n'
import { Button, IconButton } from '@/ui/button'
import { CHIP, ChipPicker } from '@/ui/chipPicker'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { tween } from '@/ui/motion'
import { offersOf, PickIcon, PickPanel, sourcesOf, type Chosen, type Offer, type Place } from './picks'
import { rememberApplication, rememberedApplication } from './projects'

function ApplicationMenu({ applications, chosen, onChoose, onAdd }: { applications: Application[]; chosen: Application | null; onChoose: (application: Application) => void; onAdd: () => void }) {
  const t = useT()
  const options = applications.map((a) => ({ value: a.id, label: a.name, icon: <Icon name="apps" size={14} className="text-muted" /> }))
  const add = { key: 'add', label: t('items.addApplication'), icon: <Icon name="plus" size={15} />, shortcut: 'N', onSelect: onAdd }
  return (
    <ChipPicker
      label={chosen ? t('items.applicationNamed', { name: chosen.name }) : t('items.application')}
      placeholder={`${t('items.application')}…`}
      empty={t('items.application')}
      leading={<Icon name="apps" size={14} className="text-muted" />}
      className="max-w-[200px]"
      value={chosen?.id ?? ''}
      options={options}
      actions={[add]}
      onChange={(id) => {
        const picked = applications.find((a) => a.id === id)
        if (picked) onChoose(picked)
      }}
    />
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

function BranchChip({ names, onOpen, onClear }: { names: string[]; onOpen: () => void; onClear: () => void }) {
  const t = useT()
  const label = names.length > 1 ? t('items.source_branch') : names[0]
  return (
    <span className={cn(CHIP, 'max-w-[220px] gap-1 pr-1')}>
      <button onClick={onOpen} aria-label={t('items.baseBranch', { name: names.join(', ') })} className="flex min-w-0 items-center gap-1.5 outline-none">
        <Icon name="branch" size={14} className="shrink-0 text-muted" />
        <span className="truncate">{label}</span>
      </button>
      <IconButton tooltip={t('items.removeBranch')} size="sm" onClick={onClear}><Icon name="close" size={13} /></IconButton>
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

export function NewItem({ onCreated, onAsked }: { onCreated: (it: Item) => void; onAsked?: (it: Item) => void }) {
  const [busy, setBusy] = useState(false)
  const [chosen, setChosen] = useState<Chosen[]>([])
  const [picking, setPicking] = useState<Offer | null>(null)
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
  const imports = importsOf(offers, hidden, setPicking)
  const reset = () => (setChosen([]), setBases({}))
  const pick = (next: Chosen) => {
    setChosen((had) => [...had.filter((c) => c.offer.spec.key !== next.offer.spec.key), next])
    if (next.offer.spec.excludes.length > 0) setBases({})
    setPicking(null)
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
  const last = chosen[chosen.length - 1]
  return (
    <div className="mb-8 space-y-2">
      <ChosenCards chosen={chosen} busy={busy} onStart={() => start('', [])} onRemove={(c) => setChosen((had) => had.filter((x) => x !== c))} />
      <AnimatePresence initial={false}>
        {picking && <PickPanel key={picking.id} offer={picking} application={application} places={places} bases={bases} onPick={pick} onBases={setBases} onClose={() => setPicking(null)} />}
      </AnimatePresence>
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
        leading={
          <>
            <ApplicationMenu applications={applications} chosen={application} onChoose={(next) => (chooseApplication(next), setBases({}), setChosen((had) => had.filter((c) => c.offer.spec.scope !== 'repository')))} onAdd={() => navigate('/settings/applications?edit=new')} />
            {baseOffer && branchNames.length > 0 && <BranchChip names={branchNames} onOpen={() => setPicking(baseOffer)} onClear={() => setBases({})} />}
          </>
        }
        onSubmit={(input) => start(input.text, input.attachments)}
        onBtw={ask}
      />
      {error && <p role="alert" className="px-2 text-sm text-danger-fg">{error}</p>}
    </div>
  )
}

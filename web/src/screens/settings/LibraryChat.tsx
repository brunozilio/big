import { useEffect, useRef, useState } from 'react'
import type { Effort } from '@/api/contract'
import { errorText } from '@/api/store'
import { Composer, type ComposerSubmit } from '@/chat/Composer'
import { DEFAULT_EFFORT } from '@/chat/ModelPicker'
import { useRememberedTuning } from '@/chat/remembered'
import { useT } from '@/i18n'
import { AgentAvatar } from '@/ui/agentAvatar'
import { CHIP } from '@/ui/chipPicker'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/icon'
import { Tooltip } from '@/ui/overlay'
import { type ChatTurn, type Draft, type LibraryItem, applied, askedOnOpen, chooseModel, chosenModel, keepTalk, libraryApi, talkOf, touches } from './libraryData'
import { type LibraryRef, RefChips, refKey, useRefs } from './libraryRefs'

type Turn = ChatTurn

interface Props {
  item: LibraryItem
  draft: Draft
  onDraft: (draft: Draft) => void
}

const LOOK = { shape: 'circle' as const, color: '#8b5cf6' }

function Said({ turn, onUndo }: { turn: Turn; onUndo: () => void }) {
  const t = useT()
  if (turn.role === 'user') {
    return (
      <li className="ml-8 flex flex-col items-end gap-1.5 self-end">
        <p className="whitespace-pre-wrap rounded-card bg-inset px-3 py-2 text-base text-fg">{turn.text}</p>
        {(turn.refs || turn.files) && (
          <div className="flex flex-wrap justify-end gap-1">
            <RefChips refs={turn.refs ?? []} />
            {turn.files?.map((file) => <span key={file.id} title={file.name} className={cn(CHIP, 'max-w-[220px]')}><Icon name="attach" size={13} className="shrink-0 text-muted" /><span className="truncate">{file.name}</span></span>)}
          </div>
        )}
      </li>
    )
  }
  return (
    <li className="flex gap-2.5">
      <AgentAvatar look={LOOK} size={20} className="mt-0.5" />
      <div className="min-w-0 flex-1 space-y-2">
        <p className="whitespace-pre-wrap text-base text-fg">{turn.text}</p>
        {turn.before && (
          <p className="flex items-center gap-2 text-sm text-muted">
            <Icon name={turn.undone ? 'undo' : 'check'} size={13} />
            <span>{t(turn.undone ? 'settings.lib_chatUndone' : 'settings.lib_chatApplied')}</span>
            {!turn.undone && <button type="button" onClick={onUndo} className="font-medium text-fg2 underline-offset-2 hover:text-fg hover:underline">{t('settings.lib_chatUndo')}</button>}
          </p>
        )}
      </div>
    </li>
  )
}

function Thinking({ live }: { live: string }) {
  const t = useT()
  return (
    <li role="status" className="flex gap-2.5 text-base">
      <AgentAvatar look={LOOK} size={20} working className="mt-0.5" />
      {live ? <p className="min-w-0 flex-1 whitespace-pre-wrap text-fg">{live}</p> : <span className="text-muted">{t('settings.lib_chatThinking')}</span>}
    </li>
  )
}

function Ideas({ ideas, onPick }: { ideas: string[]; onPick: (idea: string) => void }) {
  const t = useT()
  return (
    <div className="flex flex-1 flex-col justify-end gap-3 pb-1">
      <AgentAvatar look={LOOK} size={28} />
      <p className="text-md font-medium text-fg">{t('settings.lib_chatHello')}</p>
      <ul className="space-y-1.5">
        {ideas.map((idea) => (
          <li key={idea}>
            <button type="button" onClick={() => onPick(idea)} className="w-full rounded-control bg-surface px-3 py-2 text-left text-base text-fg2 shadow-card transition-colors hover:bg-hover hover:text-fg">{idea}</button>
          </li>
        ))}
      </ul>
    </div>
  )
}

function referred(turns: Turn[]): LibraryRef[] {
  const known = new Map(turns.flatMap((turn) => turn.refs ?? []).map((ref) => [refKey(ref), ref]))
  return [...known.values()]
}

const DEFAULT: Asked = { text: '', files: [], refs: [], model: null, effort: undefined }

interface Asked {
  text: string
  files: { id: string; name: string }[]
  refs: LibraryRef[]
  model: string | null
  effort: Effort | undefined
}

function useTalk({ item, draft, onDraft }: Props) {
  const t = useT()
  const [turns, setTurns] = useState<Turn[]>(() => talkOf(item.item))
  const [busy, setBusy] = useState(false)
  const [live, setLive] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [queued, setQueued] = useState<Asked | null>(null)
  const stopping = useRef<AbortController | null>(null)
  const latest = useRef({ draft, onDraft })
  latest.current = { draft, onDraft }

  useEffect(() => () => stopping.current?.abort(), [])

  const keep = (next: Turn[]) => {
    setTurns(next)
    keepTalk(item.item, next)
  }

  const send = (asked: Asked) => {
    const wanted = asked.text.trim()
    if (!wanted) return
    if (busy) return setQueued(asked)
    const said: Turn[] = [...turns, { role: 'user', text: wanted, ...(asked.refs.length > 0 && { refs: asked.refs }), ...(asked.files.length > 0 && { files: asked.files }) }]
    const refs = referred(said)
    const control = new AbortController()
    stopping.current = control
    keep(said)
    setBusy(true)
    setLive('')
    setError(null)
    libraryApi
      .assist(item.path, draft, said.map(({ role, text }) => ({ role, text })), {
        model: asked.model,
        effort: asked.effort,
        attachments: said.flatMap((turn) => (turn.files ?? []).map((file) => file.id)),
        sources: refs.flatMap((ref) => (ref.kind === 'source' ? [ref.source] : [])),
        items: refs.flatMap((ref) => (ref.kind === 'item' ? [ref.id] : [])),
        signal: control.signal,
        onReply: setLive,
      })
      .then((answer) => {
        if (control.signal.aborted) return
        const changes = touches(answer)
        const before = latest.current.draft
        keep([...said, { role: 'assistant', text: answer.reply || t('settings.lib_chatApplied'), before: changes ? before : undefined }])
        if (changes) latest.current.onDraft(applied(before, answer))
      })
      .catch((failure: unknown) => !control.signal.aborted && setError(errorText(failure)))
      .finally(() => setBusy(false))
  }

  useEffect(() => {
    if (busy || !queued) return
    setQueued(null)
    send(queued)
  })

  const undo = (at: number) => {
    const turn = turns[at]
    if (!turn?.before) return
    onDraft(turn.before)
    keep(turns.map((other, index) => (index === at ? { ...other, undone: true } : other)))
  }

  return { turns, busy, live, error, send, undo, clear: () => keep([]), stop: () => stopping.current?.abort() }
}

export function LibraryChat(props: Props) {
  const t = useT()
  const { item } = props
  const { turns, busy, live, error, send, undo, clear, stop } = useTalk(props)
  const [model, setModel] = useState(() => chosenModel())
  const [tuning, setTuning] = useRememberedTuning({ effort: DEFAULT_EFFORT })
  const references = useRefs()
  const end = useRef<HTMLDivElement>(null)
  const first = useRef(true)
  const ask = (text: string) => send({ ...DEFAULT, text, model, effort: tuning.effort })

  useEffect(() => {
    end.current?.scrollIntoView?.({ block: 'end' })
  }, [turns, busy, live])

  useEffect(() => {
    if (!first.current) return
    first.current = false
    const asked = askedOnOpen(item.path)
    if (asked) ask(asked)
  })

  const pick = (id: string | null) => {
    chooseModel(id)
    setModel(id)
  }

  const submit = (input: ComposerSubmit) => {
    send({ text: input.text, files: input.files, refs: references.refs, model: input.model, effort: input.effort })
    references.clear()
  }

  const clearing = turns.length > 0 && !busy && (
    <Tooltip content={t('settings.lib_chatClear')}>
      <button type="button" aria-label={t('settings.lib_chatClear')} onClick={clear} className="flex size-8 items-center justify-center rounded-full text-fg2 transition-colors hover:bg-inset hover:text-fg"><Icon name="trash" size={15} /></button>
    </Tooltip>
  )

  return (
    <section aria-label={t('settings.lib_chat')} className="flex min-h-0 flex-col border-b bg-subtle lg:border-b-0 lg:border-r">
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto px-4 pt-5">
        {turns.length === 0 ? (
          <Ideas ideas={item.assist?.ideas ?? []} onPick={ask} />
        ) : (
          <ul aria-live="polite" className="flex flex-col gap-4">
            {turns.map((turn, at) => <Said key={at} turn={turn} onUndo={() => undo(at)} />)}
            {busy && <Thinking live={live} />}
          </ul>
        )}
        {error && <p role="alert" className="mt-3 text-sm text-danger-fg">{error}</p>}
        <div ref={end} className="h-4 shrink-0" />
      </div>
      <div className="shrink-0 px-4 pb-4">
        <Composer
          placeholder={t('settings.lib_chatAsk')}
          running={busy}
          onStop={stop}
          model={model}
          onModel={pick}
          tuning={tuning}
          onTuning={setTuning}
          imports={references.imports}
          leading={<>{clearing}{references.leading}</>}
          onSubmit={submit}
        />
      </div>
    </section>
  )
}

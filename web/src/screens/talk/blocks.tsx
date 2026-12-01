import { useState } from 'react'
import { api } from '@/api'
import type { ConversationMessage, Item, TalkBlock, TurnBlock } from '@/api/contract'
import { itemPath } from '@/app/palette'
import { Transcript } from '@/chat/ChatView'
import type { Respond } from '@/chat/actionBlocks'
import { AgentsContext } from '@/chat/events'
import { useStore } from '@/api/store'
import { useT } from '@/i18n'
import { titleOf } from '@/i18n/server'
import { useNavigate } from 'react-router-dom'
import { Button, IconButton } from '@/ui/button'
import { ChatMarkdown } from '@/ui/chatMarkdown'
import { cn } from '@/ui/cn'
import { Card } from '@/ui/display'
import { Icon, NamedIcon } from '@/ui/icon'
import { Collapse } from '@/ui/motion'
import { ItemDetail } from '../items/ItemModal'
import { OriginKey, report, RowRight, stop } from '../items/parts'

type Of<K extends TalkBlock['type']> = Extract<TalkBlock, { type: K }>

function Turn({ block, message }: { block: TurnBlock; message: ConversationMessage }) {
  const respond: Respond = (event, response) => api().respondTurn(message.conversation, { message: message.id, event, response }).then(() => undefined)
  return (
    <AgentsContext.Provider value={block.agents}>
      <div className="[&>section]:mb-0"><Transcript events={block.events} running={block.live} respond={respond} /></div>
    </AgentsContext.Provider>
  )
}

function TalkCard({ block }: { block: Of<'card'> }) {
  return (
    <Card variant="inset" className="max-w-md p-4">
      {block.title && <p className="mb-2 text-base font-medium text-fg">{block.title}</p>}
      <dl className="space-y-1.5">
        {block.rows.map((row) => <div key={row.label} className="flex justify-between gap-4 text-base"><dt className="text-fg2">{row.label}</dt><dd className="tabular-nums text-fg">{row.value}</dd></div>)}
      </dl>
      {block.total && <div className="mt-2.5 flex justify-between gap-4 border-t pt-2.5 text-base font-medium text-fg"><span>{block.total.label}</span><span className="tabular-nums">{block.total.value}</span></div>}
    </Card>
  )
}

function Choice({ block, message }: { block: Of<'choice'>; message: ConversationMessage }) {
  const pick = (value: string) => void api().answerMessage(message.conversation, { message: message.id, value }).catch(report)
  return (
    <div className="space-y-2.5">
      <p className="text-md text-fg2">{block.question}</p>
      <div className="flex flex-wrap gap-2">
        {block.options.map((one) => (
          <Button key={one.value} size="sm" variant={block.answer === one.value ? 'primary' : 'secondary'} disabled={block.answer !== null && block.answer !== one.value} onClick={() => block.answer === null && pick(one.value)}>{one.label}</Button>
        ))}
      </div>
    </div>
  )
}

export function TaskCard({ it, last, onConnect }: { it: Item; last: boolean; onConnect: (provider: string) => void }) {
  const t = useT()
  const navigate = useNavigate()
  const [open, setOpen] = useState(last)
  const [step, setStep] = useState<string | null>(null)
  const shown = step ?? it.current ?? it.steps[0]?.id ?? ''
  const pick = (next: string) => {
    setStep(next)
    setOpen(true)
  }
  return (
    <Card className="overflow-hidden">
      <div role="button" tabIndex={0} aria-expanded={open} onClick={() => setOpen(!open)} onKeyDown={(e) => e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ') && setOpen(!open)} className="flex min-h-[56px] cursor-pointer items-center gap-3 px-4 transition-colors hover:bg-hover">
        {it.origin && <OriginKey origin={it.origin} className="!min-w-0" />}
        <span className="min-w-0 flex-1 truncate text-md font-medium text-fg">{titleOf(t, it)}</span>
        <span className="flex max-w-[56%] shrink-0 items-center justify-end gap-3" {...stop}><RowRight it={it} onStep={pick} onConnect={onConnect} /></span>
        <span className="flex" {...stop}><IconButton tooltip={t('talk.open')} size="sm" onClick={() => navigate(itemPath(it.id, step))}><Icon name="expand" size={15} /></IconButton></span>
      </div>
      <Collapse open={open}>
        <div className="h-[520px] border-t p-3"><ItemDetail it={it} step={shown} onStep={pick} page /></div>
      </Collapse>
    </Card>
  )
}

export function BlockRow({ block, message, last, task, onConnect }: { block: TalkBlock; message: ConversationMessage; last: boolean; task: string | null; onConnect: (provider: string) => void }) {
  const items = useStore((s) => s.items)
  if (block.type === 'turn') return <Turn block={block} message={message} />
  if (block.type === 'card') return <TalkCard block={block} />
  if (block.type === 'choice') return <Choice block={block} message={message} />
  if (block.type === 'notice') return <p className="flex items-center gap-2 text-base text-muted"><NamedIcon name={block.icon ?? 'info'} size={15} />{block.text}</p>
  if (block.type === 'text') return <div className={cn('prose-chat')}><ChatMarkdown text={block.text} /></div>
  if (block.item === task) return <p className="flex items-center gap-2 text-base text-muted"><Icon name="task" size={15} />{block.title}</p>
  const it = items.find((one) => one.id === block.item)
  return it ? <TaskCard it={it} last={last} onConnect={onConnect} /> : <p className="text-base text-muted">{block.title}</p>
}

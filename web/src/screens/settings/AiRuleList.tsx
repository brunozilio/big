import { useState, type DragEvent } from 'react'
import type { AiRouting, AiRule } from '@/api/settingsContract'
import { IconButton } from '@/ui/button'
import { cn } from '@/ui/cn'
import { Card } from '@/ui/display'
import { Icon } from '@/ui/icon'
import { Collapse } from '@/ui/motion'
import { type T, useT } from '@/i18n'
import { RuleEditor } from './AiRuleEditor'
import { accountName, moved, roleName, subjectKey, subjectName } from './aiRules'

function summary(rule: AiRule, routing: AiRouting, t: T): string {
  const who = rule.subjects.length === 0 ? t('routing.nobody') : rule.subjects.map((s) => subjectName(subjectKey(s), routing, t)).join(', ')
  const first = rule.accounts[0]
  const accounts = !first ? t('routing.noAccounts') : rule.accounts.length === 1 ? accountName(first, routing) : t('routing.accountsMore', { first: accountName(first, routing), n: rule.accounts.length - 1 })
  return [who, roleName(rule.role, routing, t), accounts].join(' · ')
}

interface RowProps {
  rule: AiRule
  at: number
  count: number
  routing: AiRouting
  open: boolean
  over: boolean
  onOpen: () => void
  onMove: (to: number) => void
  onRemove: () => void
  onChange: (rule: AiRule) => void
  drag: { onDragStart: (e: DragEvent) => void; onDragOver: (e: DragEvent) => void; onDrop: (e: DragEvent) => void; onDragEnd: () => void }
}

function RuleRow({ rule, at, count, routing, open, over, onOpen, onMove, onRemove, onChange, drag }: RowProps) {
  const t = useT()
  const name = rule.name.trim() || t('routing.unnamed')
  return (
    <li data-rule={rule.id} onDragOver={drag.onDragOver} onDrop={drag.onDrop} className={cn('transition-colors', over && 'bg-hover')}>
      <div className="flex items-center gap-2 px-3 py-2.5">
        <span draggable onDragStart={drag.onDragStart} onDragEnd={drag.onDragEnd} aria-hidden className="flex size-6 cursor-grab items-center justify-center text-faint active:cursor-grabbing">
          <Icon name="drag" size={15} />
        </span>
        <span className="w-5 shrink-0 text-center text-sm tabular-nums text-muted">{at + 1}</span>
        <button type="button" aria-expanded={open} onClick={onOpen} className="min-w-0 flex-1 rounded-control-sm px-1 py-0.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-info">
          <span className="block truncate text-base font-medium text-fg">{name}</span>
          <span className="block truncate text-sm text-muted">{summary(rule, routing, t)}</span>
        </button>
        <IconButton size="sm" tooltip={t('routing.moveUp')} aria-label={t('routing.moveUpNamed', { name })} disabled={at === 0} onClick={() => onMove(at - 1)}>
          <Icon name="up" size={14} />
        </IconButton>
        <IconButton size="sm" tooltip={t('routing.moveDown')} aria-label={t('routing.moveDownNamed', { name })} disabled={at === count - 1} onClick={() => onMove(at + 1)}>
          <Icon name="down" size={14} />
        </IconButton>
        <IconButton size="sm" tooltip={t('routing.remove')} aria-label={t('routing.removeNamed', { name })} onClick={onRemove}>
          <Icon name="trash" size={14} />
        </IconButton>
      </div>
      <Collapse open={open}>
        <RuleEditor rule={rule} routing={routing} onChange={onChange} />
      </Collapse>
    </li>
  )
}

export function RuleList({ rules, routing, open, onOpen, onChange }: { rules: AiRule[]; routing: AiRouting; open: string | null; onOpen: (id: string | null) => void; onChange: (rules: AiRule[]) => void }) {
  const t = useT()
  const [dragged, setDragged] = useState<number | null>(null)
  const [over, setOver] = useState<number | null>(null)
  if (rules.length === 0) return <Card className="px-4 py-6 text-center text-sm text-muted">{t('routing.empty')}</Card>
  const dragOf = (at: number) => ({
    onDragStart: (e: DragEvent) => {
      e.dataTransfer?.setData('text/plain', String(at))
      setDragged(at)
    },
    onDragOver: (e: DragEvent) => {
      if (dragged === null) return
      e.preventDefault()
      setOver(at)
    },
    onDrop: (e: DragEvent) => {
      e.preventDefault()
      if (dragged !== null) onChange(moved(rules, dragged, at))
      setDragged(null)
      setOver(null)
    },
    onDragEnd: () => {
      setDragged(null)
      setOver(null)
    },
  })
  return (
    <Card>
      <ol aria-label={t('routing.rules')} className="divide-y">
        {rules.map((rule, at) => (
          <RuleRow
            key={rule.id}
            rule={rule}
            at={at}
            count={rules.length}
            routing={routing}
            open={open === rule.id}
            over={over === at && dragged !== at}
            onOpen={() => onOpen(open === rule.id ? null : rule.id)}
            onMove={(to) => onChange(moved(rules, at, to))}
            onRemove={() => onChange(rules.filter((r) => r.id !== rule.id))}
            onChange={(next) => onChange(rules.map((r) => (r.id === rule.id ? next : r)))}
            drag={dragOf(at)}
          />
        ))}
      </ol>
    </Card>
  )
}

import { useEffect, useMemo, useState, type KeyboardEvent, type ReactNode } from 'react'
import { cn } from '@/ui/cn'

export interface Mentionable {
  id: string
  name: string
  about: string | null
  face: ReactNode
}

const TOKEN = /(?:^|\s)@([\p{L}\p{N}]*)$/u

const plain = (text: string) => text.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase()

export const handleOf = (one: { name: string }) => one.name.split(' ')[0] ?? one.name

export interface Piece {
  text: string
  mention: boolean
}

export function piecesOf(text: string, names: string[]): Piece[] {
  if (names.length === 0) return [{ text, mention: false }]
  const known = [...names].sort((a, b) => b.length - a.length).map((name) => name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
  const found = new RegExp(`(@(?:${known.join('|')}))(?![\\p{L}\\p{N}])`, 'giu')
  return text.split(found).filter(Boolean).map((piece) => ({ text: piece, mention: piece.startsWith('@') && names.some((name) => plain(`@${name}`) === plain(piece)) }))
}

export function mentionsIn(text: string, all: { id: string; name: string }[]): string[] {
  const said = new Set(piecesOf(text, all.map(handleOf)).filter((one) => one.mention).map((one) => plain(one.text.slice(1))))
  return all.filter((one) => said.has(plain(handleOf(one)))).map((one) => one.id)
}

export function useMentions(all: Mentionable[] | undefined, text: string, caret: number, insert: (text: string, caret: number) => void) {
  const [at, setAt] = useState(0)
  const [closed, setClosed] = useState<string | null>(null)
  const before = text.slice(0, caret)
  const token = all ? TOKEN.exec(before)?.[1] : undefined
  const key = token === undefined ? null : `${before.length - token.length}`
  const found = useMemo(() => (token === undefined || !all ? [] : all.filter((one) => plain(one.name).split(' ').some((part) => part.startsWith(plain(token)))).slice(0, 8)), [all, token])
  useEffect(() => setAt(0), [token])
  const open = key !== null && closed !== key && found.length > 0
  const choose = (one: Mentionable) => {
    const start = caret - (token?.length ?? 0)
    const name = `${handleOf(one)} `
    insert(text.slice(0, start) + name + text.slice(caret), start + name.length)
  }
  const onKeyDown = (e: KeyboardEvent): boolean => {
    if (!open || e.nativeEvent.isComposing) return false
    const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? found.length - 1 : 0
    const chosen = found[at] ?? found[0]
    if (step) setAt((now) => (now + step) % found.length)
    else if ((e.key === 'Enter' || e.key === 'Tab') && chosen) choose(chosen)
    else if (e.key === 'Escape') setClosed(key)
    else return false
    e.preventDefault()
    return true
  }
  return { open, found, at, choose, onKeyDown }
}

export function MentionList({ found, at, label, onChoose }: { found: Mentionable[]; at: number; label: string; onChoose: (one: Mentionable) => void }) {
  return (
    <ul role="listbox" aria-label={label} className="absolute inset-x-0 bottom-full z-20 mb-2 max-h-72 overflow-y-auto rounded-overlay bg-surface p-1.5 shadow-pop">
      {found.map((one, index) => (
        <li key={one.id} role="option" aria-selected={index === at}>
          <button type="button" onMouseDown={(e) => e.preventDefault()} onClick={() => onChoose(one)} className={cn('flex h-10 w-full items-center gap-2.5 rounded-control px-2.5 text-left transition-colors hover:bg-hover', index === at && 'bg-hover')}>
            {one.face}
            <span className="text-base text-fg">{one.name}</span>
            {one.about && <span className="min-w-0 truncate text-sm text-muted">{one.about}</span>}
          </button>
        </li>
      ))}
    </ul>
  )
}

export function Marked({ text, names, className = 'text-info-fg' }: { text: string; names: string[]; className?: string }) {
  return <>{piecesOf(text, names).map((one, at) => (one.mention ? <span key={at} className={className}>{one.text}</span> : one.text))}</>
}

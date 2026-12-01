import { at } from '@/api/base'

interface Marked {
  id: string
  name: string
  logo?: string | null
}

const TINTS = ['#2563eb', '#0f766e', '#9333ea', '#c2410c', '#be185d', '#4d7c0f']

export function GroupMark({ of }: { of: Marked }) {
  if (of.logo) return <img src={at(of.logo)} alt="" className="size-6 shrink-0 rounded-control-sm object-contain" />
  const tint = TINTS[[...of.id].reduce((sum, letter) => sum + letter.charCodeAt(0), 0) % TINTS.length]
  return <span aria-hidden style={{ background: tint }} className="flex size-6 shrink-0 items-center justify-center rounded-control-sm text-xs font-semibold text-white">{of.name.slice(0, 1).toUpperCase()}</span>
}

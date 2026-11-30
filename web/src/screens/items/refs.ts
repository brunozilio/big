import type { Item, OriginRef, OutputRef } from '@/api/contract'

export function originOf(it: Pick<Item, 'origin'>): OriginRef | null {
  return it.origin ?? null
}

export function outputOf(it: Pick<Item, 'output'>): OutputRef | null {
  return it.output ?? null
}

export function shownOrigin(it: Pick<Item, 'origin' | 'output'>): OriginRef | null {
  const origin = originOf(it)
  const output = outputOf(it)
  if (!origin || (output && output.connection === origin.connection && output.key === origin.key)) return null
  return origin
}

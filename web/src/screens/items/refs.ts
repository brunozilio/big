import type { ExternalRef, Item, OutputRef } from '@/api/contract'

export const ISSUE_KIND = 'issue'

export function issueOf(it: Pick<Item, 'origin'>): ExternalRef | null {
  return it.origin && it.origin.kind === ISSUE_KIND ? it.origin : null
}

export function outputOf(it: Pick<Item, 'output'>): OutputRef | null {
  return it.output ?? null
}

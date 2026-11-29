import type { Item } from '@/api/contract'

export const DRAG_TYPE = 'application/x-item-id'

export const grouping = (it: Item) => !!it.groups || (it.links?.length ?? 0) > 0

export function membersOf(it: Item, items: Item[]): Item[] {
  return (it.links ?? []).map((id) => items.find((one) => one.id === id)).filter((one): one is Item => !!one)
}

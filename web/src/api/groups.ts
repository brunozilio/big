import type { Application, Conversation, OwnGroup } from './contract'

const GROUP = 'inGroup'

export function rememberedGroup(): string | null {
  try {
    return localStorage.getItem(GROUP)
  } catch {
    return null
  }
}

export function rememberGroup(id: string): void {
  try {
    localStorage.setItem(GROUP, id)
  } catch {
    return
  }
}

export function belongs(one: Pick<Application | Conversation, 'inGroup'>, inGroup: string | null, ownGroups: OwnGroup[]): boolean {
  const known = ownGroups.some((each) => each.id === one.inGroup) ? one.inGroup : ownGroups.find((each) => each.personal)?.id
  return inGroup === null || known === inGroup
}

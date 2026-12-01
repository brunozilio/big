import type { OwnGroup } from '../contract'
import type { DirectoryState } from './directory'
import { say } from './say'

const SHOWN = ['g-loja', 'g-engenharia']

export function ownGroups({ groups, me }: DirectoryState): OwnGroup[] {
  const first = SHOWN.flatMap((id) => groups.filter((one) => one.id === id))
  const joined = groups.filter((one) => !SHOWN.includes(one.id) && one.people.some((each) => each.person === me))
  const shown = [...first, ...joined].map(({ id, name, logo }) => ({ id: `group:${id}`, name, logo: logo ?? null, manages: true }))
  return [...shown, { id: me, name: say('groupPersonal'), personal: true, manages: true }]
}

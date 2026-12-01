import type { OwnGroup } from '../contract'
import { say } from './say'

export const OWN_GROUPS: OwnGroup[] = [
  { id: 'group:g-loja', name: 'Loja' },
  { id: 'group:g-engenharia', name: 'Engenharia' },
  { id: 'local', name: say('groupPersonal'), personal: true },
]

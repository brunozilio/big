import { useNavigate } from 'react-router-dom'
import type { OwnGroup } from '@/api/contract'
import { chooseGroup, useStore } from '@/api/store'
import { isAdmin, useMe } from '@/api/me'
import { useT } from '@/i18n'
import { ProductMark } from '@/ui/domain'
import { Icon } from '@/ui/icon'
import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger } from '@/ui/overlay'

const TINTS = ['#2563eb', '#0f766e', '#9333ea', '#c2410c', '#be185d', '#4d7c0f']

function GroupMark({ inGroup }: { inGroup: OwnGroup }) {
  if (inGroup.logo) return <img src={inGroup.logo} alt="" className="size-6 shrink-0 rounded-control-sm object-contain" />
  const tint = TINTS[[...inGroup.id].reduce((sum, letter) => sum + letter.charCodeAt(0), 0) % TINTS.length]
  return <span aria-hidden style={{ background: tint }} className="flex size-6 shrink-0 items-center justify-center rounded-control-sm text-xs font-semibold text-white">{inGroup.name.slice(0, 1).toUpperCase()}</span>
}

export function GroupPick({ onHome }: { onHome: () => void }) {
  const t = useT()
  const navigate = useNavigate()
  const ownGroups = useStore((s) => s.ownGroups)
  const chosen = useStore((s) => s.ownGroups.find((one) => one.id === s.inGroup))
  const admin = isAdmin(useMe())
  if (!chosen) return <button aria-label={t('talk.create')} onClick={onHome} className="mr-auto flex rounded-control-sm"><ProductMark /></button>
  const choose = (id: string) => {
    if (id === chosen.id) return
    chooseGroup(id)
    onHome()
  }
  return (
    <Menu>
      <MenuTrigger asChild>
        <button aria-label={`${t('talk.group')}: ${chosen.name}`} className="-ml-1.5 mr-auto flex h-9 min-w-0 items-center gap-2 rounded-control px-1.5 text-base font-medium text-fg transition-colors hover:bg-hover data-[state=open]:bg-hover">
          <GroupMark inGroup={chosen} />
          <span className="truncate">{chosen.name}</span>
          <Icon name="chevronUpDown" size={14} className="shrink-0 text-muted" />
        </button>
      </MenuTrigger>
      <MenuContent className="max-h-[60vh] w-64 overflow-y-auto">
        {ownGroups.map((one) => <MenuItem key={one.id} icon={<GroupMark inGroup={one} />} onSelect={() => choose(one.id)} right={one.id === chosen.id && <Icon name="check" size={15} className="text-fg" />}>{one.name}</MenuItem>)}
        {admin && <MenuSeparator />}
        {admin && <MenuItem icon={<Icon name="settings" size={16} />} onSelect={() => navigate('/settings/people')}>{t('talk.manageGroups')}</MenuItem>}
      </MenuContent>
    </Menu>
  )
}

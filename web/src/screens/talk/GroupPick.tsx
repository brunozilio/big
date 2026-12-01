import { useNavigate } from 'react-router-dom'
import { chooseGroup, useStore } from '@/api/store'
import { isAdmin, useMe } from '@/api/me'
import { useT } from '@/i18n'
import { ProductMark } from '@/ui/domain'
import { GroupMark } from '@/ui/groupMark'
import { Icon } from '@/ui/icon'
import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger } from '@/ui/overlay'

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
          <GroupMark of={chosen} />
          <span className="truncate">{chosen.name}</span>
          <Icon name="chevronUpDown" size={14} className="shrink-0 text-muted" />
        </button>
      </MenuTrigger>
      <MenuContent className="max-h-[60vh] w-64 overflow-y-auto">
        {ownGroups.map((one) => <MenuItem key={one.id} icon={<GroupMark of={one} />} onSelect={() => choose(one.id)} right={one.id === chosen.id && <Icon name="check" size={15} className="text-fg" />}>{one.name}</MenuItem>)}
        {admin && <MenuSeparator />}
        {admin && <MenuItem icon={<Icon name="settings" size={16} />} onSelect={() => navigate('/settings/people')}>{t('talk.manageGroups')}</MenuItem>}
      </MenuContent>
    </Menu>
  )
}

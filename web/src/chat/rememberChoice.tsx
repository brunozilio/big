import type { PermissionScope } from '@/api/contract'
import { Button, IconButton } from '@/ui/button'
import { Icon } from '@/ui/icon'
import { Menu, MenuContent, MenuItem, MenuTrigger } from '@/ui/overlay'
import { useT } from '@/i18n'

const ORDER: PermissionScope[] = ['turn', 'always']
const DAY = 24 * 60 * 60

export function offeredScopes(scopes: PermissionScope[] | null | undefined, rememberable: boolean | undefined): PermissionScope[] {
  if (scopes) return ORDER.filter((scope) => scopes.includes(scope))
  return rememberable === false ? [] : ['always']
}

export function useScopeLabel(ttl: number | null | undefined) {
  const t = useT()
  return (scope: PermissionScope) => {
    if (scope === 'turn') return t('plan.allowInTurn')
    return ttl && ttl % DAY === 0 ? t('plan.allowForDays', { days: ttl / DAY }) : t('plan.alwaysAllow')
  }
}

export function RememberChoice({ scopes, ttl, disabled, onChoose }: { scopes: PermissionScope[]; ttl?: number | null; disabled: boolean; onChoose: (scope: PermissionScope) => void }) {
  const t = useT()
  const label = useScopeLabel(ttl)
  const widest = scopes[scopes.length - 1]
  if (!widest) return null
  const others = scopes.slice(0, -1).reverse()
  return (
    <span className="inline-flex items-center gap-0.5">
      <Button size="sm" disabled={disabled} onClick={() => onChoose(widest)}>
        {label(widest)}
      </Button>
      {others.length > 0 && (
        <Menu>
          <MenuTrigger asChild>
            <IconButton size="sm" tooltip={t('plan.allowOther')} aria-label={t('plan.allowOther')} disabled={disabled}>
              <Icon name="down" size={14} />
            </IconButton>
          </MenuTrigger>
          <MenuContent align="start">
            {others.map((scope) => (
              <MenuItem key={scope} onSelect={() => onChoose(scope)}>
                {label(scope)}
              </MenuItem>
            ))}
          </MenuContent>
        </Menu>
      )}
    </span>
  )
}

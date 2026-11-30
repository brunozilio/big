import { IconButton } from '@/ui/button'
import { Icon } from '@/ui/icon'
import { Menu, MenuContent, MenuItem, MenuLabel, MenuTrigger } from '@/ui/overlay'
import { useT } from '@/i18n'
import type { Memory } from '@/api/settingsContract'
import { isExternal } from './memoryTree'

export function Origin({ memory }: { memory: Memory }) {
  const t = useT()
  const sources = memory.lineage?.sources ?? []
  if (!isExternal(memory) || sources.length === 0) return null
  const text = t('settings.mem_from', { sources: sources.join(' · ') })
  return <span title={text} className="mt-1 block min-w-0 truncate text-xs text-muted">{text}</span>
}

export function PurgeMenu({ memory, onPurge, onPurgeSource }: { memory: Memory; onPurge: () => void; onPurgeSource: (source: string) => void }) {
  const t = useT()
  if (!isExternal(memory)) return null
  const sources = memory.lineage?.sources ?? []
  return (
    <Menu>
      <MenuTrigger asChild>
        <IconButton size="sm" tooltip={t('settings.mem_purge')} aria-label={`${t('settings.mem_purge')}: ${memory.text}`} className="opacity-60 group-hover:opacity-100">
          <Icon name="shield" size={14} />
        </IconButton>
      </MenuTrigger>
      <MenuContent align="end">
        <MenuLabel>{t('settings.mem_purgeHint')}</MenuLabel>
        <MenuItem danger onSelect={onPurge}>{t('settings.mem_purgeOne')}</MenuItem>
        {sources.map((source) => <MenuItem key={source} danger onSelect={() => onPurgeSource(source)}>{t('settings.mem_purgeSource', { source })}</MenuItem>)}
      </MenuContent>
    </Menu>
  )
}

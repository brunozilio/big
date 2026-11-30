import { useState } from 'react'
import type { RepositoryField } from '@/api/contract'
import { Button } from '@/ui/button'
import { SearchInput } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { Popover } from '@/ui/overlay'
import { useT } from '@/i18n'
import { useRemoteChoices, type RemoteChoice } from './remotes'

export function RemotePopover({ field, taken, onChoose }: { field: RepositoryField; taken: string[]; onChoose: (choice: RemoteChoice) => void }) {
  const t = useT()
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const choices = useRemoteChoices(field, open)
  const wanted = query.trim().toLowerCase()
  const shown = choices.filter(({ remote }) => !taken.includes(remote.url) && !taken.includes(remote.value) && remote.value.toLowerCase().includes(wanted))
  const choose = ({ remote, connection }: RemoteChoice) => {
    setOpen(false)
    setQuery('')
    onChoose({ remote, connection })
  }
  return (
    <Popover open={open} onOpenChange={setOpen} trigger={<Button variant="ghost" size="sm" icon={<Icon name="plus" size={15} />}>{t('settings.app_addRepository')}</Button>} className="w-[min(26rem,calc(100vw-2rem))] p-2">
      <div role="dialog" aria-label={field.label}>
        <SearchInput autoFocus value={query} onChange={(e) => setQuery(e.target.value)} placeholder={field.placeholder} />
        <ul aria-label={field.label} className="mt-2 max-h-[280px] overflow-y-auto">
          {shown.map(({ remote, connection, icon }) => (
            <li key={`${connection} ${remote.url}`}>
              <button type="button" onClick={() => choose({ remote, connection })} className="flex h-9 w-full items-center gap-2.5 rounded-control-sm px-2.5 text-left text-base text-fg2 transition-colors hover:bg-hover hover:text-fg">
                {icon}
                <span className="min-w-0 flex-1 truncate">{remote.value}</span>
              </button>
            </li>
          ))}
          {shown.length === 0 && <li className="px-2.5 py-3 text-base text-faint">{t('settings.search_empty')}</li>}
        </ul>
      </div>
    </Popover>
  )
}

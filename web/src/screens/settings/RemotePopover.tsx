import { useState } from 'react'
import type { CodeRepo, PlaceField } from '@/api/contract'
import { useStore } from '@/api/store'
import { Button } from '@/ui/button'
import { ProviderLogo } from '@/ui/domain'
import { SearchInput } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { Popover } from '@/ui/overlay'
import { useT } from '@/i18n'
import { useCodeRepos } from './RepositoryEditor'

export interface RemoteChoice {
  repo: CodeRepo
  connection: string
}

export function RemotePopover({ field, taken, onChoose }: { field: PlaceField; taken: string[]; onChoose: (choice: RemoteChoice) => void }) {
  const t = useT()
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const connections = useStore((s) => s.connections)
  const connection = field.suggests ? connections?.connections.find((c) => c.capabilities.includes(field.suggests ?? '')) : undefined
  const provider = connections?.providers.find((p) => p.key === connection?.provider)
  const repos = useCodeRepos(open ? connection?.id : undefined)
  const wanted = query.trim().toLowerCase()
  const shown = repos.filter((repo) => repo.url && !taken.includes(repo.url) && !taken.includes(repo.ref) && repo.ref.toLowerCase().includes(wanted))
  const choose = (repo: CodeRepo) => {
    setOpen(false)
    setQuery('')
    if (connection) onChoose({ repo, connection: connection.id })
  }
  return (
    <Popover open={open} onOpenChange={setOpen} trigger={<Button variant="ghost" size="sm" icon={<Icon name="plus" size={15} />}>{t('settings.app_addRepository')}</Button>} className="w-[min(26rem,calc(100vw-2rem))] p-2">
      <div role="dialog" aria-label={field.label}>
        <SearchInput autoFocus value={query} onChange={(e) => setQuery(e.target.value)} placeholder={field.placeholder} />
        <ul aria-label={field.label} className="mt-2 max-h-[280px] overflow-y-auto">
          {shown.map((repo) => (
            <li key={repo.id}>
              <button type="button" onClick={() => choose(repo)} className="flex h-9 w-full items-center gap-2.5 rounded-control-sm px-2.5 text-left text-base text-fg2 transition-colors hover:bg-hover hover:text-fg">
                {provider && <ProviderLogo logo={provider.logo} name={provider.name} size={15} />}
                <span className="min-w-0 flex-1 truncate">{repo.ref}</span>
              </button>
            </li>
          ))}
          {shown.length === 0 && <li className="px-2.5 py-3 text-base text-faint">{t('settings.search_empty')}</li>}
        </ul>
      </div>
    </Popover>
  )
}

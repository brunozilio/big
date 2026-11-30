import { useCallback, useEffect, useState } from 'react'
import { api } from '@/api'
import { useShared } from '@/api/me'
import type { DirectoryGroup, ServiceAccount } from '@/api/settingsContract'
import { type T, useT } from '@/i18n'
import { matching } from '@/ui/chipPicker'
import { Select } from '@/ui/form'
import { DirectoryView } from './Directory'
import { useDebounced, usePaged } from './directoryPaged'
import { messageOf } from './directoryParts'

export function accountName(key: string, t: T): string {
  const [, kind = '', ...rest] = key.split(':')
  const name = rest.join(':')
  if (kind === 'workflow') return t('directory.accountWorkflow', { name })
  if (kind === 'agent') return t('directory.accountAgent', { name })
  return name || kind
}

function Account({ account, onChange }: { account: ServiceAccount; onChange: (owner: string) => void }) {
  const t = useT()
  const [asked, setAsked] = useState(false)
  const [query, setQuery] = useState('')
  const paged = usePaged<DirectoryGroup>('owners', useDebounced(query), 0, (ask) => api().directoryGroups(ask), asked)
  const name = accountName(account.key, t)
  const org = { value: 'org', label: t('directory.org') }
  const groups = paged.items.map((group) => ({ value: `group:${group.id}`, label: group.name }))
  const owner = account.owner === 'org' ? org : { value: account.owner, label: account.ownerName ?? t('directory.unnamed') }
  const search = (text: string) => {
    setAsked(true)
    setQuery(text)
  }
  return (
    <li className="flex items-center justify-between gap-2 py-2 pl-3 pr-2">
      <span className="min-w-0 truncate text-sm text-fg">{name}</span>
      <Select size="sm" label={t('directory.owner', { name })} value={account.owner} options={[...matching([org], query), ...groups]} chosen={[owner]} onValueChange={onChange} onSearch={search} onMore={paged.more} hint={paged.failed ? t('directory.loadFailed') : undefined} />
    </li>
  )
}

export function ServiceAccounts() {
  const t = useT()
  const [accounts, setAccounts] = useState<ServiceAccount[]>([])
  const [error, setError] = useState<string | null>(null)
  const load = useCallback(() => {
    api().serviceAccounts().then(setAccounts).catch(() => setAccounts([]))
  }, [])
  useEffect(load, [load])
  if (accounts.length === 0) return null
  const change = (key: string, owner: string) => {
    api()
      .assignServiceAccount(key, owner)
      .then(load)
      .catch((err: unknown) => setError(messageOf(err, t('directory.failed'))))
  }
  return (
    <section className="space-y-2">
      <h2 className="text-md font-medium text-fg">{t('directory.accounts')}</h2>
      <ul className="divide-y rounded-card bg-surface shadow-card">
        {accounts.map((account) => (
          <Account key={account.key} account={account} onChange={(owner) => change(account.key, owner)} />
        ))}
      </ul>
      {error && <p className="text-sm text-danger-fg">{error}</p>}
    </section>
  )
}

export function PeopleView() {
  const shared = useShared()
  return (
    <div className="space-y-8">
      <DirectoryView />
      {shared && <ServiceAccounts />}
    </div>
  )
}

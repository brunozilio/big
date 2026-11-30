import { useCallback, useEffect, useState } from 'react'
import { api } from '@/api'
import { useShared } from '@/api/me'
import type { ServiceAccount, GroupListing } from '@/api/settingsContract'
import { type T, useT } from '@/i18n'
import { Select } from '@/ui/form'
import { DirectoryView } from './Directory'
import { messageOf } from './directoryParts'

export function accountName(key: string, t: T): string {
  const [, kind = '', ...rest] = key.split(':')
  const name = rest.join(':')
  if (kind === 'workflow') return t('directory.accountWorkflow', { name })
  if (kind === 'agent') return t('directory.accountAgent', { name })
  return name || kind
}

function Account({ account, listing, onChange }: { account: ServiceAccount; listing: GroupListing; onChange: (owner: string) => void }) {
  const t = useT()
  const name = accountName(account.key, t)
  const options = [{ value: 'org', label: t('directory.org') }, ...listing.groups.map((group) => ({ value: `group:${group.id}`, label: group.name }))]
  return (
    <li className="flex items-center justify-between gap-2 py-2 pl-3 pr-2">
      <span className="min-w-0 truncate text-sm text-fg">{name}</span>
      <Select size="sm" label={t('directory.owner', { name })} value={account.owner} options={options} onValueChange={onChange} />
    </li>
  )
}

function ServiceAccounts() {
  const t = useT()
  const [listing, setListing] = useState<GroupListing | null>(null)
  const [error, setError] = useState<string | null>(null)
  const load = useCallback(() => {
    api().groups().then(setListing).catch(() => setListing(null))
  }, [])
  useEffect(load, [load])
  if (!listing || listing.serviceAccounts.length === 0) return null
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
        {listing.serviceAccounts.map((account) => (
          <Account key={account.key} account={account} listing={listing} onChange={(owner) => change(account.key, owner)} />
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

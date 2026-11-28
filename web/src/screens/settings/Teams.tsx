import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { ApiError, request } from '@/api/http'
import { useT } from '@/i18n'
import { Button } from '@/ui/button'
import { Input } from '@/ui/form'

export interface TeamMember {
  user: string
  role: 'lead' | 'member'
}

export interface Team {
  id: string
  name: string
  members: TeamMember[]
  grantsTo: string[]
}

export interface ServiceAccount {
  key: string
  owner: string
}

export interface Listing {
  teams: Team[]
  serviceAccounts: ServiceAccount[]
}

export const TEAMS = '/api/teams'
export const SERVICE_ACCOUNTS = '/api/admin/service-accounts'

export function listingOf(got: Partial<Listing> | null | undefined): Listing {
  const teams = Array.isArray(got?.teams) ? got.teams : []
  return {
    teams: teams.map((team) => ({ ...team, members: team.members ?? [], grantsTo: team.grantsTo ?? [] })),
    serviceAccounts: Array.isArray(got?.serviceAccounts) ? got.serviceAccounts : [],
  }
}

function messageOf(error: unknown, fallback: string): string {
  return error instanceof ApiError && error.message ? error.message : fallback
}

function CreateTeam({ onCreated }: { onCreated: () => void }) {
  const t = useT()
  const [id, setId] = useState('')
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!id.trim() || !name.trim()) return
    request(
      'POST',
      TEAMS,
      { id: id.trim(), name: name.trim() },
    )
      .then(() => {
        setId('')
        setName('')
        onCreated()
      })
      .catch((err: unknown) => setError(messageOf(err, t('auth.teamNotCreated'))))
  }
  return (
    <form onSubmit={submit} className="grid grid-cols-1 gap-2 sm:grid-cols-3">
      <Input aria-label={t('auth.teamId')} placeholder={t('auth.teamId')} autoComplete="off" value={id} onChange={(e) => setId(e.target.value)} />
      <Input aria-label={t('auth.teamName')} placeholder={t('auth.teamName')} autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} />
      <Button type="submit">{t('auth.createTeam')}</Button>
      {error && <p className="text-sm text-danger-fg sm:col-span-3">{error}</p>}
    </form>
  )
}

function AddMember({ team, onChanged }: { team: string; onChanged: () => void }) {
  const t = useT()
  const [user, setUser] = useState('')
  const [role, setRole] = useState<'lead' | 'member'>('member')
  const [error, setError] = useState<string | null>(null)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!user.trim()) return
    request('PUT', `${TEAMS}/${encodeURIComponent(team)}/members/${encodeURIComponent(user.trim())}`, { role })
      .then(() => {
        setUser('')
        onChanged()
      })
      .catch((err: unknown) => setError(messageOf(err, t('auth.memberNotSaved'))))
  }
  return (
    <form onSubmit={submit} className="flex flex-wrap gap-2">
      <Input aria-label={t('auth.memberLogin')} placeholder={t('auth.memberLogin')} autoComplete="off" autoCapitalize="none" value={user} onChange={(e) => setUser(e.target.value)} />
      <select aria-label={t('auth.lead')} className="rounded-control bg-surface px-2 text-base text-fg shadow-card" value={role} onChange={(e) => setRole(e.target.value as 'lead' | 'member')}>
        <option value="member">{t('auth.member')}</option>
        <option value="lead">{t('auth.lead')}</option>
      </select>
      <Button type="submit">{t('auth.addMember')}</Button>
      {error && <p className="text-sm text-danger-fg">{error}</p>}
    </form>
  )
}

function Sharing({ team, teams, onChanged }: { team: Team; teams: Team[]; onChanged: () => void }) {
  const t = useT()
  const [to, setTo] = useState('')
  const [error, setError] = useState<string | null>(null)
  const others = teams.filter((other) => other.id !== team.id && !team.grantsTo.includes(other.id))
  const grant = (e: FormEvent) => {
    e.preventDefault()
    if (!to) return
    request('PUT', `${TEAMS}/${encodeURIComponent(team.id)}/grants/${encodeURIComponent(to)}`)
      .then(() => {
        setTo('')
        onChanged()
      })
      .catch((err: unknown) => setError(messageOf(err, t('auth.grantNotSaved'))))
  }
  const revoke = (other: string) => {
    request('DELETE', `${TEAMS}/${encodeURIComponent(team.id)}/grants/${encodeURIComponent(other)}`).then(onChanged)
  }
  return (
    <div className="space-y-2">
      <p className="text-sm text-fg-muted">
        {team.grantsTo.length > 0
          ? t('auth.grantedTo', { teams: team.grantsTo.map((id) => teams.find((x) => x.id === id)?.name ?? id).join(', ') })
          : t('auth.nothingGranted')}
      </p>
      {team.grantsTo.map((other) => (
        <Button key={other} variant="ghost" onClick={() => revoke(other)}>{t('auth.revokeGrant')}</Button>
      ))}
      {others.length > 0 && (
        <form onSubmit={grant} className="flex flex-wrap gap-2">
          <select aria-label={t('auth.grantTo')} className="rounded-control bg-surface px-2 text-base text-fg shadow-card" value={to} onChange={(e) => setTo(e.target.value)}>
            <option value="">{t('auth.grantTo')}</option>
            {others.map((other) => (
              <option key={other.id} value={other.id}>{other.name}</option>
            ))}
          </select>
          <Button type="submit">{t('auth.grant')}</Button>
          {error && <p className="text-sm text-danger-fg">{error}</p>}
        </form>
      )}
    </div>
  )
}

function TeamCard({ team, teams, onChanged }: { team: Team; teams: Team[]; onChanged: () => void }) {
  const t = useT()
  const remove = (user: string) => {
    request('DELETE', `${TEAMS}/${encodeURIComponent(team.id)}/members/${encodeURIComponent(user)}`).then(onChanged)
  }
  return (
    <li className="space-y-2 rounded-card bg-surface px-3 py-3 shadow-card">
      <p className="text-base font-medium text-fg">{team.name} <span className="text-sm text-fg-muted">{team.id}</span></p>
      <ul className="space-y-1">
        {team.members.map((member) => (
          <li key={member.user} className="flex items-center justify-between gap-2 text-sm">
            <span>{member.user} · {member.role === 'lead' ? t('auth.lead') : t('auth.member')}</span>
            <Button variant="ghost" onClick={() => remove(member.user)}>{t('auth.removeMember')}</Button>
          </li>
        ))}
      </ul>
      <AddMember team={team.id} onChanged={onChanged} />
      <Sharing team={team} teams={teams} onChanged={onChanged} />
    </li>
  )
}

function Accounts({ accounts, teams, onChanged }: { accounts: ServiceAccount[]; teams: Team[]; onChanged: () => void }) {
  const t = useT()
  const [error, setError] = useState<string | null>(null)
  const change = (key: string, owner: string) => {
    request('PUT', SERVICE_ACCOUNTS, { key, owner })
      .then(onChanged)
      .catch((err: unknown) => setError(messageOf(err, t('auth.accountNotSaved'))))
  }
  if (accounts.length === 0) return null
  return (
    <section className="space-y-2">
      <p className="text-base font-medium text-fg">{t('auth.accountsTitle')}</p>
      <p className="text-sm text-fg-muted">{t('auth.accountsHint')}</p>
      <ul className="space-y-2">
        {accounts.map((account) => (
          <li key={account.key} className="flex items-center justify-between gap-2 rounded-card bg-surface px-3 py-2 shadow-card">
            <span className="text-sm">{account.key}</span>
            <select aria-label={t('auth.accountOwner')} className="rounded-control bg-surface px-2 text-sm text-fg shadow-card" value={account.owner} onChange={(e) => change(account.key, e.target.value)}>
              <option value="org">{t('auth.orgOwner')}</option>
              {teams.map((team) => (
                <option key={team.id} value={`team:${team.id}`}>{team.name}</option>
              ))}
            </select>
          </li>
        ))}
      </ul>
      {error && <p className="text-sm text-danger-fg">{error}</p>}
    </section>
  )
}

export function TeamsView() {
  const t = useT()
  const [listing, setListing] = useState<Listing | null>(null)
  const load = useCallback(() => {
    request<Partial<Listing> | null>('GET', TEAMS)
      .then((got) => setListing(listingOf(got)))
      .catch(() => setListing(listingOf(null)))
  }, [])
  useEffect(load, [load])
  return (
    <section className="space-y-3">
      <p className="text-base font-medium text-fg">{t('auth.teamsTitle')}</p>
      <p className="text-sm text-fg-muted">{t('auth.teamsHint')}</p>
      <CreateTeam onCreated={load} />
      {listing && listing.teams.length === 0 && <p className="text-sm text-fg-muted">{t('auth.noTeams')}</p>}
      <ul className="space-y-2">
        {(listing?.teams ?? []).map((team) => (
          <TeamCard key={team.id} team={team} teams={listing?.teams ?? []} onChanged={load} />
        ))}
      </ul>
      {listing && <Accounts accounts={listing.serviceAccounts} teams={listing.teams} onChanged={load} />}
    </section>
  )
}

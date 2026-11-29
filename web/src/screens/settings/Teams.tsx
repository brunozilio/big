import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api } from '@/api'
import { ApiError } from '@/api/http'
import type { ServiceAccount, Team, TeamListing, TeamRole } from '@/api/settingsContract'
import { useAdmin, useMe } from '@/api/me'
import { useT } from '@/i18n'
import { Button } from '@/ui/button'
import { Input, Switch } from '@/ui/form'

export function listingOf(got: Partial<TeamListing> | null | undefined): TeamListing {
  const teams = Array.isArray(got?.teams) ? got.teams : []
  return {
    teams: teams.map((team) => ({ ...team, members: team.members ?? [], grantsTo: team.grantsTo ?? [] })),
    serviceAccounts: Array.isArray(got?.serviceAccounts) ? got.serviceAccounts : [],
  }
}

function messageOf(error: unknown, fallback: string): string {
  return error instanceof ApiError && error.message ? error.message : fallback
}

export function idFor(name: string, taken: readonly string[]): string {
  const base = name.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 56) || 'time'
  let id = base
  for (let n = 2; taken.includes(id); n += 1) id = `${base}-${n}`
  return id
}

function CreateNamedTeam({ taken, onCreated }: { taken: readonly string[]; onCreated: () => void }) {
  const t = useT()
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!name.trim()) return
    api()
      .createTeam(idFor(name.trim(), taken), name.trim())
      .then(() => {
        setName('')
        setError(null)
        onCreated()
      })
      .catch((err: unknown) => setError(messageOf(err, t('auth.teamNotCreated'))))
  }
  return (
    <form onSubmit={submit} className="flex flex-wrap gap-2">
      <Input aria-label={t('auth.teamName')} placeholder={t('auth.teamName')} autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} className="min-w-0 flex-1" />
      <Button type="submit" disabled={!name.trim()}>{t('auth.createTeam')}</Button>
      {error && <p className="w-full text-sm text-danger-fg">{error}</p>}
    </form>
  )
}

function TeamName({ team, onChanged }: { team: Team; onChanged: () => void }) {
  const t = useT()
  const admin = useAdmin()
  const [name, setName] = useState<string | null>(null)
  const [confirming, setConfirming] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const failed = (err: unknown) => setError(messageOf(err, t('auth.teamNotSaved')))
  const rename = (e: FormEvent) => {
    e.preventDefault()
    if (!name?.trim()) return
    api()
      .renameTeam(team.id, name.trim())
      .then(() => {
        setName(null)
        onChanged()
      })
      .catch(failed)
  }
  const remove = () => {
    api().deleteTeam(team.id).then(onChanged).catch(failed)
  }
  if (name !== null) {
    return (
      <form onSubmit={rename} className="flex flex-wrap gap-2">
        <Input aria-label={t('auth.teamName')} autoFocus autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} className="min-w-0 flex-1" />
        <Button type="submit" variant="primary" size="sm" disabled={!name.trim()}>{t('auth.saveTeamName')}</Button>
        <Button type="button" variant="ghost" size="sm" onClick={() => setName(null)}>{t('auth.cancel')}</Button>
        {error && <p className="w-full text-sm text-danger-fg">{error}</p>}
      </form>
    )
  }
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      <p className="min-w-0 flex-1 truncate text-base font-medium text-fg">{team.name} <span className="text-sm font-normal text-fg-muted">{team.id}</span></p>
      {admin && !confirming && <Button size="sm" variant="ghost" onClick={() => setName(team.name)}>{t('auth.renameTeam')}</Button>}
      {admin && !confirming && <Button size="sm" variant="ghost" onClick={() => setConfirming(true)}>{t('auth.deleteTeam')}</Button>}
      {confirming && <Button size="sm" variant="ghost" onClick={() => setConfirming(false)}>{t('auth.cancel')}</Button>}
      {confirming && <Button size="sm" variant="danger" onClick={remove}>{t('auth.confirmDeleteTeam')}</Button>}
      {error && <p className="w-full text-sm text-danger-fg">{error}</p>}
    </div>
  )
}

function SoloTeamCard({ team, me, onChanged }: { team: Team; me: string | undefined; onChanged: () => void }) {
  const t = useT()
  const joined = !!me && team.members.some((member) => member.user === me)
  const toggle = (on: boolean) => {
    if (!me) return
    const change = on ? api().setTeamMember(team.id, me, 'member').then(() => undefined) : api().removeTeamMember(team.id, me)
    change.then(onChanged).catch(() => onChanged())
  }
  return (
    <li className="space-y-2 rounded-card bg-surface px-3 py-3 shadow-card">
      <TeamName team={team} onChanged={onChanged} />
      {me && (
        <label className="flex items-center gap-2 text-sm text-fg">
          <Switch checked={joined} onCheckedChange={toggle} label={t('auth.inTeam')} />
          {t('auth.inTeam')}
        </label>
      )}
    </li>
  )
}

function CreateTeam({ onCreated }: { onCreated: () => void }) {
  const t = useT()
  const [id, setId] = useState('')
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!id.trim() || !name.trim()) return
    api()
      .createTeam(id.trim(), name.trim())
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
  const [role, setRole] = useState<TeamRole>('member')
  const [error, setError] = useState<string | null>(null)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!user.trim()) return
    api()
      .setTeamMember(team, user.trim(), role)
      .then(() => {
        setUser('')
        onChanged()
      })
      .catch((err: unknown) => setError(messageOf(err, t('auth.memberNotSaved'))))
  }
  return (
    <form onSubmit={submit} className="flex flex-wrap gap-2">
      <Input aria-label={t('auth.memberLogin')} placeholder={t('auth.memberLogin')} autoComplete="off" autoCapitalize="none" value={user} onChange={(e) => setUser(e.target.value)} />
      <select aria-label={t('auth.lead')} className="rounded-control bg-surface px-2 text-base text-fg shadow-card" value={role} onChange={(e) => setRole(e.target.value as TeamRole)}>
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
    api()
      .grantTeam(team.id, to)
      .then(() => {
        setTo('')
        onChanged()
      })
      .catch((err: unknown) => setError(messageOf(err, t('auth.grantNotSaved'))))
  }
  const revoke = (other: string) => {
    api().revokeTeam(team.id, other).then(onChanged)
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
    api().removeTeamMember(team.id, user).then(onChanged)
  }
  return (
    <li className="space-y-2 rounded-card bg-surface px-3 py-3 shadow-card">
      <TeamName team={team} onChanged={onChanged} />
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
    api()
      .assignServiceAccount(key, owner)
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

export function TeamsView({ solo = false }: { solo?: boolean }) {
  const t = useT()
  const me = useMe()?.user.user
  const [listing, setListing] = useState<TeamListing | null>(null)
  const load = useCallback(() => {
    api()
      .teams()
      .then((got) => setListing(listingOf(got)))
      .catch(() => setListing(listingOf(null)))
  }, [])
  useEffect(load, [load])
  if (solo) {
    const teams = listing?.teams ?? []
    return (
      <section className="space-y-3">
        <h2 className="text-md font-medium text-fg">{t('auth.teamsTitle')}</h2>
        <CreateNamedTeam taken={teams.map((team) => team.id)} onCreated={load} />
        {listing && teams.length === 0 && <p className="text-sm text-fg-muted">{t('auth.noTeams')}</p>}
        <ul className="space-y-2">
          {teams.map((team) => (
            <SoloTeamCard key={team.id} team={team} me={me} onChanged={load} />
          ))}
        </ul>
      </section>
    )
  }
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

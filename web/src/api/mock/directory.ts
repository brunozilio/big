import { ApiError } from '../http'
import type { Directory, DirectoryArea, DirectoryPerson, ServiceAccount, SettingsApi, TeamListing } from '../settingsContract'
import { areaPath, heldBy, wouldLoop } from '../directoryModel'
import { say } from './say'

type Wait = <T>(value: () => T) => Promise<T>

interface Entry {
  id: string
  name: string
  email: string
  password: boolean
  sessions: number
}

export interface DirectoryState {
  me: string
  people: Entry[]
  areas: DirectoryArea[]
  accounts: ServiceAccount[]
  made: number
}

function area(id: string, name: string, parent: string | null, people: DirectoryArea['people'] = []): DirectoryArea {
  return { id, name, parent, people, areas: [], grantsTo: [] }
}

export function initialDirectory(): DirectoryState {
  const areas = [
    area('a-engenharia', 'Engenharia', null),
    area('a-loja', 'Loja', 'a-engenharia', [{ person: 'local', role: 'member' }, { person: 'u-ana', role: 'lead' }, { person: 'u-bia', role: 'member' }]),
    area('a-financeiro', 'Financeiro', null, [{ person: 'u-caio', role: 'lead' }]),
  ]
  areas[2].grantsTo = ['a-loja']
  return {
    me: 'local',
    people: [
      { id: 'local', name: '', email: '', password: false, sessions: 1 },
      { id: 'u-ana', name: 'Ana Souza', email: 'ana@empresa.com', password: true, sessions: 2 },
      { id: 'u-bia', name: 'Bia Lima', email: 'bia@empresa.com', password: false, sessions: 1 },
      { id: 'u-caio', name: 'Caio Prado', email: 'caio@empresa.com', password: true, sessions: 0 },
      { id: 'u-davi', name: 'Davi Rocha', email: '', password: false, sessions: 0 },
    ],
    areas,
    accounts: [
      { key: 'service:workflow:default', owner: 'team:a-loja' },
      { key: 'service:workflow:nf-pedido', owner: 'team:a-financeiro' },
      { key: 'service:agent:developer', owner: 'team:a-loja' },
    ],
    made: 0,
  }
}

function refused(key: 'areaLoop' | 'nameNeeded' | 'personTaken' | 'cannotRemoveSelf'): ApiError {
  return new ApiError(400, 'bad_request', say(key))
}

function missing(key: 'unknownTeam' | 'unknownPerson'): ApiError {
  return new ApiError(404, 'not_found', say(key))
}

export function snapshot(state: DirectoryState): Directory {
  const people: DirectoryPerson[] = state.people.map((entry) => ({ ...entry, areas: heldBy(state.areas, entry.id) }))
  return structuredClone({ me: state.me, people, areas: state.areas })
}

export function areaOf(state: DirectoryState, id: string): DirectoryArea {
  const found = state.areas.find((kept) => kept.id === id)
  if (!found) throw missing('unknownTeam')
  return found
}

function personOf(state: DirectoryState, id: string): Entry {
  const found = state.people.find((kept) => kept.id === id)
  if (!found) throw missing('unknownPerson')
  return found
}

function named(name: string | undefined): string {
  const kept = (name ?? '').trim()
  if (!kept) throw refused('nameNeeded')
  return kept
}

function emailFree(state: DirectoryState, email: string, except: string | null): string {
  const kept = email.trim().toLowerCase()
  if (kept && state.people.some((other) => other.id !== except && other.email === kept)) throw refused('personTaken')
  return kept
}

function removeArea(state: DirectoryState, id: string) {
  const gone = areaOf(state, id)
  state.areas = state.areas
    .filter((kept) => kept.id !== id)
    .map((kept) => ({ ...kept, parent: kept.parent === id ? gone.parent : kept.parent, areas: kept.areas.filter((member) => member !== id), grantsTo: kept.grantsTo.filter((to) => to !== id) }))
  state.accounts = state.accounts.map((account) => (account.owner === `team:${id}` ? { ...account, owner: 'org' } : account))
}

type DirectoryCalls = 'directory' | 'addDirectoryPerson' | 'editDirectoryPerson' | 'removeDirectoryPerson' | 'createArea' | 'editArea' | 'removeArea' | 'addAreaPerson' | 'removeAreaPerson' | 'addAreaArea' | 'removeAreaArea' | 'setPersonPassword' | 'signOutPerson'

function peopleCalls(state: DirectoryState, wait: Wait): Pick<SettingsApi, 'addDirectoryPerson' | 'editDirectoryPerson' | 'removeDirectoryPerson' | 'setPersonPassword' | 'signOutPerson'> {
  return {
    addDirectoryPerson: (person) =>
      wait(() => {
        state.made += 1
        state.people.push({ id: `u-novo-${state.made}`, name: named(person.name), email: emailFree(state, person.email, null), password: !!person.password, sessions: 0 })
        return snapshot(state)
      }),
    editDirectoryPerson: (id, person) =>
      wait(() => {
        const entry = personOf(state, id)
        entry.name = named(person.name)
        entry.email = emailFree(state, person.email, id)
        return snapshot(state)
      }),
    removeDirectoryPerson: (id) =>
      wait(() => {
        if (id === state.me) throw refused('cannotRemoveSelf')
        personOf(state, id)
        state.people = state.people.filter((entry) => entry.id !== id)
        state.areas = state.areas.map((kept) => ({ ...kept, people: kept.people.filter((member) => member.person !== id) }))
        return snapshot(state)
      }),
    setPersonPassword: (id) =>
      wait(() => {
        const entry = personOf(state, id)
        entry.password = true
        entry.sessions = 0
      }),
    signOutPerson: (id) =>
      wait(() => {
        personOf(state, id).sessions = 0
      }),
  }
}

function areaCalls(state: DirectoryState, wait: Wait): Pick<SettingsApi, 'createArea' | 'editArea' | 'removeArea' | 'addAreaPerson' | 'removeAreaPerson' | 'addAreaArea' | 'removeAreaArea'> {
  return {
    createArea: (name, parent) =>
      wait(() => {
        if (parent) areaOf(state, parent)
        state.made += 1
        state.areas.push(area(`a-nova-${state.made}`, named(name), parent))
        return snapshot(state)
      }),
    editArea: (id, change) =>
      wait(() => {
        const found = areaOf(state, id)
        if (change.name !== undefined) found.name = named(change.name)
        if (change.parent !== undefined) {
          const parent = change.parent || null
          if (parent && wouldLoop(state.areas, id, areaOf(state, parent).id)) throw refused('areaLoop')
          found.parent = parent
        }
        return snapshot(state)
      }),
    removeArea: (id) =>
      wait(() => {
        removeArea(state, id)
        return snapshot(state)
      }),
    addAreaPerson: (id, person, role) =>
      wait(() => {
        const found = areaOf(state, id)
        personOf(state, person)
        found.people = [...found.people.filter((member) => member.person !== person), { person, role }]
        return snapshot(state)
      }),
    removeAreaPerson: (id, person) =>
      wait(() => {
        const found = areaOf(state, id)
        found.people = found.people.filter((member) => member.person !== person)
        return snapshot(state)
      }),
    addAreaArea: (id, member) =>
      wait(() => {
        const found = areaOf(state, id)
        areaOf(state, member)
        if (wouldLoop(state.areas, member, id)) throw refused('areaLoop')
        if (!found.areas.includes(member)) found.areas = [...found.areas, member]
        return snapshot(state)
      }),
    removeAreaArea: (id, member) =>
      wait(() => {
        const found = areaOf(state, id)
        found.areas = found.areas.filter((kept) => kept !== member)
        return snapshot(state)
      }),
  }
}

export function directoryApi(state: DirectoryState, wait: Wait): Pick<SettingsApi, DirectoryCalls> {
  return {
    directory: () => wait(() => snapshot(state)),
    ...peopleCalls(state, wait),
    ...areaCalls(state, wait),
  }
}

export function teamListing(state: DirectoryState): TeamListing {
  return structuredClone({
    teams: state.areas.map((kept) => ({ id: kept.id, name: areaPath(state.areas, kept.id), members: kept.people.map((member) => ({ user: member.person, role: member.role })), grantsTo: kept.grantsTo })),
    serviceAccounts: state.accounts,
  })
}

export function directoryChoices(state: DirectoryState, unnamed: (id: string) => string): { people: { id: string; label: string }[]; areas: { id: string; label: string }[] } {
  return {
    people: state.people.map((entry) => ({ id: entry.id, label: entry.name || entry.email || unnamed(entry.id) })),
    areas: state.areas.map((kept) => ({ id: kept.id, label: areaPath(state.areas, kept.id) })),
  }
}

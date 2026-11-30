import { ApiError } from '../http'
import type { Directory, DirectoryGroup, DirectoryPerson, Group, GroupListing, ServiceAccount, SettingsApi } from '../settingsContract'
import { say } from './say'

type Wait = <T>(value: () => T) => Promise<T>

type Entry = Omit<DirectoryPerson, 'groups'>

export interface DirectoryState {
  me: string
  people: Entry[]
  groups: DirectoryGroup[]
  accounts: ServiceAccount[]
  made: number
}

function group(id: string, name: string, people: DirectoryGroup['people'] = [], grantsTo: string[] = []): DirectoryGroup {
  return { id, name, people, grantsTo }
}

export function initialDirectory(): DirectoryState {
  return {
    me: 'local',
    people: [
      { id: 'local', name: '', email: '', external: false, sessions: 1 },
      { id: 'u-ana', name: 'Ana Souza', email: 'ana@empresa.com', external: false, sessions: 2 },
      { id: 'u-bia', name: 'Bia Lima', email: 'bia@empresa.com', external: true, sessions: 1 },
      { id: 'u-caio', name: 'Caio Prado', email: 'caio@empresa.com', external: false, sessions: 0 },
      { id: 'u-davi', name: 'Davi Rocha', email: '', external: false, sessions: 0 },
    ],
    groups: [
      group('g-engenharia', 'Engenharia'),
      group('g-loja', 'Loja', [{ person: 'local', role: 'member' }, { person: 'u-ana', role: 'lead' }, { person: 'u-bia', role: 'member' }]),
      group('g-financeiro', 'Financeiro', [{ person: 'u-caio', role: 'lead' }], ['g-loja']),
    ],
    accounts: [
      { key: 'service:workflow:default', owner: 'group:g-loja' },
      { key: 'service:workflow:nf-pedido', owner: 'group:g-financeiro' },
      { key: 'service:agent:developer', owner: 'group:g-loja' },
    ],
    made: 0,
  }
}

function refused(key: 'nameNeeded' | 'personTaken' | 'cannotRemoveSelf'): ApiError {
  return new ApiError(400, 'bad_request', say(key))
}

function missing(key: 'unknownGroup' | 'unknownPerson'): ApiError {
  return new ApiError(404, 'not_found', say(key))
}

export function snapshot(state: DirectoryState): Directory {
  const people = state.people.map((entry) => ({ ...entry, groups: state.groups.filter((kept) => kept.people.some((member) => member.person === entry.id)).map((kept) => kept.id) }))
  return structuredClone({ me: state.me, people, groups: state.groups })
}

export function groupOf(state: DirectoryState, id: string): DirectoryGroup {
  const found = state.groups.find((kept) => kept.id === id)
  if (!found) throw missing('unknownGroup')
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

function removeGroup(state: DirectoryState, id: string) {
  groupOf(state, id)
  state.groups = state.groups.filter((kept) => kept.id !== id).map((kept) => ({ ...kept, grantsTo: kept.grantsTo.filter((to) => to !== id) }))
  state.accounts = state.accounts.map((account) => (account.owner === `group:${id}` ? { ...account, owner: 'org' } : account))
}

type PeopleCalls = 'addDirectoryPerson' | 'editDirectoryPerson' | 'removeDirectoryPerson' | 'setPersonPassword' | 'signOutPerson'

type GroupCalls = 'createGroup' | 'renameGroup' | 'removeGroup' | 'setGroupMember' | 'removeGroupMember'

function peopleCalls(state: DirectoryState, wait: Wait): Pick<SettingsApi, PeopleCalls> {
  return {
    addDirectoryPerson: (person) =>
      wait(() => {
        state.made += 1
        state.people.push({ id: `u-novo-${state.made}`, name: named(person.name), email: emailFree(state, person.email, null), external: false, sessions: 0 })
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
        state.groups = state.groups.map((kept) => ({ ...kept, people: kept.people.filter((member) => member.person !== id) }))
        return snapshot(state)
      }),
    setPersonPassword: (id) =>
      wait(() => {
        const entry = personOf(state, id)
        entry.sessions = 0
      }),
    signOutPerson: (id) =>
      wait(() => {
        personOf(state, id).sessions = 0
      }),
  }
}

function groupCalls(state: DirectoryState, wait: Wait): Pick<SettingsApi, GroupCalls> {
  return {
    createGroup: (name) =>
      wait(() => {
        state.made += 1
        state.groups.push(group(`g-novo-${state.made}`, named(name)))
        return snapshot(state)
      }),
    renameGroup: (id, name) =>
      wait(() => {
        groupOf(state, id).name = named(name)
        return snapshot(state)
      }),
    removeGroup: (id) =>
      wait(() => {
        removeGroup(state, id)
        return snapshot(state)
      }),
    setGroupMember: (id, person, role) =>
      wait(() => {
        const found = groupOf(state, id)
        personOf(state, person)
        const known = found.people.some((member) => member.person === person)
        found.people = known ? found.people.map((member) => (member.person === person ? { person, role } : member)) : [...found.people, { person, role }]
        return snapshot(state)
      }),
    removeGroupMember: (id, person) =>
      wait(() => {
        const found = groupOf(state, id)
        found.people = found.people.filter((member) => member.person !== person)
        return snapshot(state)
      }),
  }
}

export function directoryApi(state: DirectoryState, wait: Wait): Pick<SettingsApi, 'directory' | PeopleCalls | GroupCalls> {
  return {
    directory: () => wait(() => snapshot(state)),
    ...peopleCalls(state, wait),
    ...groupCalls(state, wait),
  }
}

export function listedGroup(kept: DirectoryGroup): Group {
  return structuredClone({ id: kept.id, name: kept.name, members: kept.people.map((member) => ({ user: member.person, role: member.role })), grantsTo: kept.grantsTo })
}

export function groupListing(state: DirectoryState): GroupListing {
  return { groups: state.groups.map(listedGroup), serviceAccounts: structuredClone(state.accounts) }
}

export function directoryChoices(state: DirectoryState, unnamed: (id: string) => string): { people: { id: string; label: string }[]; groups: { id: string; label: string }[] } {
  return {
    people: state.people.map((entry) => ({ id: entry.id, label: entry.name || entry.email || unnamed(entry.id) })),
    groups: state.groups.map((kept) => ({ id: kept.id, label: kept.name })),
  }
}

import { ApiError } from '../http'
import type { AiChoice, DirectoryAsk, DirectoryGroup, DirectoryPage, DirectoryPerson, DirectoryPersonDetail, Group, GroupRole, GroupsAsk, PeopleAsk, RolesInfo, ServiceAccount, SettingsApi, Standing } from '../settingsContract'
import { say } from './say'

type Wait = <T>(value: () => T) => Promise<T>

type Entry = Pick<DirectoryPersonDetail, 'id' | 'name' | 'email' | 'external' | 'sessions'> & { assigned?: string[]; sso?: string[] }

interface KeptGroup {
  id: string
  name: string
  logo?: string | null
  people: { person: string; role: GroupRole }[]
  grantsTo: string[]
}

export interface DirectoryState {
  me: string
  people: Entry[]
  groups: KeptGroup[]
  accounts: Pick<ServiceAccount, 'key' | 'owner'>[]
  made: number
}

const PAGE = 50

const ROLES: RolesInfo = {
  roles: [
    { name: 'admin', grants: ['use', 'author', 'admin'] },
    { name: 'author', grants: ['use', 'author'] },
    { name: 'member', grants: ['use'] },
  ],
  defaultRole: 'member',
  adminRole: 'admin',
}

const FIRST = ['Camila', 'Carlos', 'Daniel', 'Eduarda', 'Felipe', 'Gabriela', 'Hugo', 'Isabela', 'João', 'Karina', 'Lucas', 'Marina', 'Nicolas', 'Olívia', 'Paulo', 'Rafaela', 'Sofia', 'Tiago', 'Vanessa', 'Yara']
const LAST = ['Alves', 'Barros', 'Conceição', 'Dias', 'Esteves', 'Fonseca', 'Gomes', 'Henrique', 'Ibarra', 'Junqueira', 'Klein', 'Leal', 'Moraes', 'Nunes', 'Oliveira', 'Pires', 'Queiroz', 'Ramos', 'Santana', 'Teixeira']
const FIELDS = ['Atendimento', 'Compras', 'Dados', 'Entregas', 'Fiscal', 'Infraestrutura', 'Jurídico', 'Logística', 'Marketing', 'Operações', 'Qualidade', 'Vendas']
const PLACES = ['Norte', 'Sul', 'Leste', 'Oeste', 'Centro']

function fold(text: string): string {
  return text.trim().normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase()
}

function group(id: string, name: string, people: KeptGroup['people'] = [], grantsTo: string[] = []): KeptGroup {
  return { id, name, people, grantsTo }
}

function crowd(): Entry[] {
  return FIRST.flatMap((first, i) =>
    LAST.map((last, j) => ({ id: `u-${i}-${j}`, name: `${first} ${last}`, email: `${fold(first)}.${fold(last)}@empresa.com`, external: (i + j) % 3 === 0, sessions: (i * j) % 3 })),
  )
}

export function initialDirectory(): DirectoryState {
  const people = crowd()
  const many = people.slice(0, 120).map((person, at) => ({ person: person.id, role: at % 20 === 0 ? ('lead' as const) : ('member' as const) }))
  const squads = FIELDS.flatMap((field, i) => PLACES.map((place, j) => group(`g-${i}-${j}`, `${field} ${place}`, [{ person: 'u-caio', role: 'member' }])))
  return {
    me: 'local',
    people: [
      { id: 'local', name: '', email: '', external: false, sessions: 1 },
      { id: 'u-ana', name: 'Ana Souza', email: 'ana@empresa.com', external: false, sessions: 2 },
      { id: 'u-bia', name: 'Bia Lima', email: 'bia@empresa.com', external: true, sessions: 1, sso: ['author'] },
      { id: 'u-caio', name: 'Caio Prado', email: 'caio@empresa.com', external: false, sessions: 0 },
      { id: 'u-davi', name: 'Davi Rocha', email: '', external: false, sessions: 0 },
      ...people,
    ],
    groups: [
      group('g-engenharia', 'Engenharia', many),
      group('g-loja', 'Loja', [{ person: 'local', role: 'member' }, { person: 'u-ana', role: 'lead' }, { person: 'u-bia', role: 'member' }]),
      group('g-financeiro', 'Financeiro', [{ person: 'u-caio', role: 'lead' }], ['g-loja']),
      ...squads,
    ],
    accounts: [
      { key: 'service:workflow:default', owner: 'group:g-loja' },
      { key: 'service:workflow:nf-pedido', owner: 'group:g-financeiro' },
      { key: 'service:agent:developer', owner: 'group:g-loja' },
    ],
    made: 0,
  }
}

function compared(a: [string, string], b: [string, string]): number {
  const at = a[0] === b[0] ? 1 : 0
  return a[at] < b[at] ? -1 : a[at] > b[at] ? 1 : 0
}

function paged<T extends { id: string }>(rows: T[], key: (row: T) => string, text: (row: T) => string, ask: DirectoryAsk): DirectoryPage<T> {
  const wanted = fold(ask.q ?? '')
  const after = ask.cursor ? (JSON.parse(ask.cursor) as [string, string]) : null
  const spot = (row: T): [string, string] => [key(row), row.id]
  const kept = rows
    .filter((row) => fold(text(row)).includes(wanted) && (!after || compared(spot(row), after) > 0))
    .sort((a, b) => compared(spot(a), spot(b)))
  const limit = ask.limit ?? PAGE
  const items = kept.slice(0, limit)
  return { items, next: kept.length > limit ? JSON.stringify(spot(items[items.length - 1])) : null }
}

function detail(state: DirectoryState, entry: Entry, role: GroupRole | null = null): DirectoryPersonDetail {
  const { assigned: given = [], sso = [], ...shown } = entry
  const assigned = entry.external ? [] : given
  return { ...shown, self: entry.id === state.me, role, standing: standingOf(state, entry, assigned, sso) }
}

function standingOf(state: DirectoryState, entry: Entry, assigned: string[], sso: string[]): Standing {
  const listedAdmin = entry.id === state.me
  const held = [...new Set([...(listedAdmin ? [ROLES.adminRole] : []), ...assigned, ...sso])]
  const roles = held.length ? held : [ROLES.defaultRole]
  return { admin: roles.includes(ROLES.adminRole), listedAdmin, roles, assigned, sso }
}

function listed(state: DirectoryState, entry: Entry, role: GroupRole | null): DirectoryPerson {
  return { id: entry.id, name: entry.name, email: entry.email, external: entry.external, self: entry.id === state.me, role }
}

function peoplePage(state: DirectoryState, ask: PeopleAsk): DirectoryPage<DirectoryPerson> {
  const held = new Map(state.groups.find((kept) => kept.id === (ask.group ?? ask.outOf))?.people.map((member) => [member.person, member.role]))
  const rows = state.people.filter((entry) => (ask.group ? held.has(entry.id) : ask.outOf ? !held.has(entry.id) : true))
  const page = paged(rows, (entry) => fold(entry.name || entry.email), (entry) => `${entry.name}\n${entry.email}`, ask)
  return { ...page, items: page.items.map((entry) => listed(state, entry, held.get(entry.id) ?? null)) }
}

function groupsPage(state: DirectoryState, ask: GroupsAsk): DirectoryPage<DirectoryGroup> {
  const holds = (kept: KeptGroup, person: string) => kept.people.some((member) => member.person === person)
  const shares = state.groups.find((kept) => kept.id === (ask.sharedBy ?? ask.unsharedBy))?.grantsTo ?? []
  const rows = state.groups.filter((kept) => {
    if (ask.person) return holds(kept, ask.person)
    if (ask.without) return !holds(kept, ask.without)
    if (ask.sharedBy) return shares.includes(kept.id)
    if (ask.unsharedBy) return kept.id !== ask.unsharedBy && !shares.includes(kept.id)
    return true
  })
  const page = paged(rows, (kept) => fold(kept.name), (kept) => kept.name, ask)
  return { ...page, items: page.items.map(shownGroup) }
}

function shownGroup(kept: KeptGroup): DirectoryGroup {
  return { id: kept.id, name: kept.name, logo: kept.logo ?? null }
}

function refused(key: 'nameNeeded' | 'personTaken' | 'cannotRemoveSelf' | 'roleFromSso' | 'unknownRole'): ApiError {
  return new ApiError(400, 'bad_request', say(key))
}

function missing(key: 'unknownGroup' | 'unknownPerson'): ApiError {
  return new ApiError(404, 'not_found', say(key))
}

export function groupOf(state: DirectoryState, id: string): KeptGroup {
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

type PeopleCalls = 'addDirectoryPerson' | 'editDirectoryPerson' | 'removeDirectoryPerson' | 'setPersonPassword' | 'signOutPerson' | 'roles' | 'assignRoles'

type GroupCalls = 'createGroup' | 'renameGroup' | 'setGroupLogo' | 'removeGroup' | 'setGroupMember' | 'removeGroupMember'

function peopleCalls(state: DirectoryState, wait: Wait): Pick<SettingsApi, PeopleCalls> {
  return {
    addDirectoryPerson: (person) =>
      wait(() => {
        state.made += 1
        const made: Entry = { id: `u-novo-${state.made}`, name: named(person.name), email: emailFree(state, person.email, null), external: false, sessions: 0 }
        state.people.push(made)
        return detail(state, made)
      }),
    editDirectoryPerson: (id, person) =>
      wait(() => {
        const entry = personOf(state, id)
        entry.name = named(person.name)
        entry.email = emailFree(state, person.email, id)
        return detail(state, entry)
      }),
    removeDirectoryPerson: (id) =>
      wait(() => {
        if (id === state.me) throw refused('cannotRemoveSelf')
        personOf(state, id)
        state.people = state.people.filter((entry) => entry.id !== id)
        state.groups = state.groups.map((kept) => ({ ...kept, people: kept.people.filter((member) => member.person !== id) }))
      }),
    roles: () => wait(() => structuredClone(ROLES)),
    assignRoles: (id, roles) =>
      wait(() => {
        const entry = personOf(state, id)
        if (roles.some((role) => !ROLES.roles.some((known) => known.name === role))) throw refused('unknownRole')
        if (entry.external) throw refused('roleFromSso')
        entry.assigned = [...roles]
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
        const made = group(`g-novo-${state.made}`, named(name))
        state.groups.push(made)
        return shownGroup(made)
      }),
    renameGroup: (id, name) =>
      wait(() => {
        const found = groupOf(state, id)
        found.name = named(name)
        return shownGroup(found)
      }),
    setGroupLogo: (id, logo) =>
      wait(() => {
        const found = groupOf(state, id)
        found.logo = logo
        return shownGroup(found)
      }),
    removeGroup: (id) =>
      wait(() => {
        removeGroup(state, id)
      }),
    setGroupMember: (id, person, role) =>
      wait(() => {
        const found = groupOf(state, id)
        personOf(state, person)
        const known = found.people.some((member) => member.person === person)
        found.people = known ? found.people.map((member) => (member.person === person ? { person, role } : member)) : [...found.people, { person, role }]
      }),
    removeGroupMember: (id, person) =>
      wait(() => {
        const found = groupOf(state, id)
        found.people = found.people.filter((member) => member.person !== person)
      }),
  }
}

export function directoryApi(state: DirectoryState, wait: Wait): Pick<SettingsApi, 'directoryPeople' | 'directoryGroups' | 'directoryPerson' | 'directoryGroup' | PeopleCalls | GroupCalls> {
  return {
    directoryPeople: (ask) => wait(() => peoplePage(state, ask)),
    directoryGroups: (ask) => wait(() => groupsPage(state, ask)),
    directoryPerson: (id) => wait(() => detail(state, personOf(state, id))),
    directoryGroup: (id) => wait(() => shownGroup(groupOf(state, id))),
    ...peopleCalls(state, wait),
    ...groupCalls(state, wait),
  }
}

export function listedGroup(kept: KeptGroup): Group {
  return structuredClone({ id: kept.id, name: kept.name, members: kept.people.map((member) => ({ user: member.person, role: member.role })), grantsTo: kept.grantsTo })
}

export function accountsOf(state: DirectoryState): ServiceAccount[] {
  return state.accounts.map((account) => ({ ...account, ownerName: state.groups.find((kept) => `group:${kept.id}` === account.owner)?.name ?? null }))
}

export function choicesPage(state: DirectoryState, of: 'person' | 'group', ask: DirectoryAsk, unnamed: (id: string) => string): DirectoryPage<AiChoice> {
  if (of === 'group') {
    const page = groupsPage(state, ask)
    return { ...page, items: page.items.map((kept) => ({ id: kept.id, label: kept.name })) }
  }
  const page = peoplePage(state, ask)
  return { ...page, items: page.items.map((entry) => ({ id: entry.id, label: entry.name || entry.email || unnamed(entry.id) })) }
}

export function chosenChoices(state: DirectoryState, of: 'person' | 'group', ids: string[]): AiChoice[] {
  const rows = of === 'group' ? state.groups : state.people
  return rows.filter((row) => ids.includes(row.id)).map((row) => ({ id: row.id, label: row.name }))
}

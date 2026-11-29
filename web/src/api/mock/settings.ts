import { ApiError } from '../http'
import type { Application } from '../contract'
import type {
  ApplicationMemory,
  DeviceStatus,
  Discovery,
  Grant,
  Kept,
  Me,
  Memory,
  MemoryTree,
  PasskeyInfo,
  PersonRow,
  SettingsApi,
  Shelf,
  SignedPerson,
  Team,
  TeamListing,
} from '../settingsContract'
import { routingApi } from './routing'
import { say } from './say'

type Wait = <T>(value: () => T) => Promise<T>

const LOCAL: SignedPerson = { user: 'local', email: '', name: '' }
const ME: Me = { mode: 'local', user: LOCAL, admin: true }
const DAY = 86_400

function memory(id: number, kind: Memory['kind'], text: string, tags: string[] = []): Memory {
  return { id, kind, text, tags }
}

function kept(memories: Memory[]): Kept {
  return { memories, forgotten: [] }
}

function initialTree(applications: Application[]): MemoryTree {
  let next = 10
  const tree: ApplicationMemory[] = applications.map((application) => ({
    id: application.id,
    name: application.name,
    ...kept([memory(next++, 'semantic', say('memAppDeploy'), ['deploy'])]),
    repositories: application.repositories
      .filter((repository) => repository.directory)
      .map((repository) => ({ directory: repository.directory, team: [], ...kept([memory(next++, 'procedural', say('memRepoTests'), ['tests'])]) })),
  }))
  return {
    global: kept([memory(1, 'semantic', say('memAnswers')), memory(2, 'procedural', say('memReviews'), ['review'])]),
    applications: tree,
  }
}

function shelfOf(tree: MemoryTree, shelf: Shelf): Kept | undefined {
  if (shelf.scope === 'global') return tree.global
  if (shelf.scope === 'application') return tree.applications.find((application) => application.id === shelf.id)
  return tree.applications.flatMap((application) => application.repositories).find((repository) => repository.directory === shelf.directory)
}

function missing(key: 'unknownTeam' | 'unknownPerson' | 'unknownMemory' | 'unknownDevice'): ApiError {
  return new ApiError(404, 'not_found', say(key))
}

function initialPeople(now: number): PersonRow[] {
  return [
    { id: 'u-ana', email: 'ana@empresa.com', name: 'Ana Souza', created: now - 90 * DAY, seen: now - 600, sessions: 2, admin: true },
    { id: 'u-bia', email: 'bia@empresa.com', name: 'Bia Lima', created: now - 60 * DAY, seen: now - 3 * DAY, sessions: 1, admin: false },
    { id: 'u-caio', email: 'caio@empresa.com', name: 'Caio Prado', created: now - 30 * DAY, seen: now - 7 * DAY, sessions: 0, admin: false },
    { id: 'u-davi', email: 'davi@empresa.com', name: 'Davi Rocha', created: now - 5 * DAY, seen: now - DAY, sessions: 1, admin: false },
  ]
}

function initialTeams(): TeamListing {
  return {
    teams: [
      { id: 'loja', name: 'Loja', members: [{ user: LOCAL.user, role: 'member' }, { user: 'u-ana', role: 'lead' }, { user: 'u-bia', role: 'member' }], grantsTo: [] },
      { id: 'financeiro', name: 'Financeiro', members: [{ user: 'u-caio', role: 'lead' }], grantsTo: ['loja'] },
    ],
    serviceAccounts: [
      { key: 'service:workflow:default', owner: 'team:loja' },
      { key: 'service:workflow:nf-pedido', owner: 'team:financeiro' },
      { key: 'service:agent:developer', owner: 'team:loja' },
    ],
  }
}

function initialGrants(): Grant[] {
  return [
    { kind: 'command', value: 'git status', behavior: 'allow' },
    { kind: 'command', value: 'git push', behavior: 'ask' },
    { kind: 'site', value: 'docs.empresa.com', behavior: 'allow' },
  ]
}

function initialDevices(): DeviceStatus {
  const now = Math.floor(Date.now() / 1000)
  return {
    server: globalThis.location?.origin ?? 'http://localhost:7999',
    kinds: [{ kind: 'browser' }],
    devices: [
      { device: 'd-1', kind: 'browser', name: 'Chrome no Mac', platform: 'mac', created: now - 10 * DAY, connected: true },
      { device: 'd-2', kind: 'browser', name: 'Chrome do notebook', platform: 'win', created: now - 3 * DAY, connected: false },
    ],
  }
}

function teamOf(listing: TeamListing, id: string): Team {
  const found = listing.teams.find((team) => team.id === id)
  if (!found) throw missing('unknownTeam')
  return found
}

function memoryApi(wait: Wait, applications: () => Application[]): Pick<SettingsApi, 'memories' | 'changeMemory' | 'moveMemory'> {
  let tree: MemoryTree | null = null
  const current = () => (tree ??= initialTree(applications()))
  return {
    memories: () => wait(() => structuredClone(current())),
    changeMemory: (shelf, change) =>
      wait(() => {
        const place = shelfOf(current(), shelf)
        if (!place) throw missing('unknownMemory')
        if (change.op === 'forget') {
          const at = place.memories.findIndex((kept) => kept.id === change.id)
          if (at < 0) throw missing('unknownMemory')
          const [gone] = place.memories.splice(at, 1)
          place.forgotten.push({ memory: gone, at: Math.floor(Date.now() / 1000) })
        } else {
          const at = place.forgotten.findIndex((gone) => gone.memory.id === change.id)
          if (at < 0) throw missing('unknownMemory')
          place.memories.push(place.forgotten.splice(at, 1)[0].memory)
        }
        return structuredClone(current())
      }),
    moveMemory: (from, id, to) =>
      wait(() => {
        const source = shelfOf(current(), from)
        const target = shelfOf(current(), to)
        const at = source?.memories.findIndex((kept) => kept.id === id) ?? -1
        if (!source || !target || at < 0) throw missing('unknownMemory')
        target.memories.push(source.memories.splice(at, 1)[0])
        return structuredClone(current())
      }),
  }
}

function accessApi(wait: Wait): Pick<SettingsApi, 'permissions' | 'savePermissions' | 'permissionDiscovery' | 'discoverPermissions' | 'dismissDiscovery' | 'devices' | 'pairDevice' | 'forgetDevice'> {
  let grants = initialGrants()
  let discovery: Discovery = { state: 'idle' }
  let devices = initialDevices()
  return {
    permissions: () => wait(() => ({ grants: structuredClone(grants), problem: null })),
    savePermissions: (next) =>
      wait(() => {
        grants = structuredClone(next)
        return { grants: structuredClone(grants), problem: null }
      }),
    permissionDiscovery: () => wait(() => discovery),
    discoverPermissions: () =>
      wait(() => {
        discovery = {
          state: 'ready',
          suggestions: [
            { grant: { kind: 'command', value: 'bun test', behavior: 'allow' }, why: say('suggestTests') },
            { grant: { kind: 'site', value: 'developer.mozilla.org', behavior: 'allow' }, why: say('suggestDocs') },
          ],
        }
        return discovery
      }),
    dismissDiscovery: () =>
      wait(() => {
        discovery = { state: 'idle' }
      }),
    devices: () => wait(() => structuredClone(devices)),
    pairDevice: () => wait(() => ({ code: 'DEMO-4821', server: devices.server })),
    forgetDevice: (device) =>
      wait(() => {
        if (!devices.devices.some((paired) => paired.device === device)) throw missing('unknownDevice')
        devices = { ...devices, devices: devices.devices.filter((paired) => paired.device !== device) }
      }),
  }
}

function peopleApi(wait: Wait): Pick<SettingsApi, 'people' | 'addPerson' | 'setPersonPassword' | 'signOutPerson'> {
  const now = Math.floor(Date.now() / 1000)
  let people = initialPeople(now)
  const find = (id: string) => {
    const found = people.find((person) => person.id === id)
    if (!found) throw missing('unknownPerson')
    return found
  }
  return {
    people: () => wait(() => structuredClone(people)),
    addPerson: (person) =>
      wait(() => {
        const id = `u-${person.login}`
        people = [...people, { id, email: person.login, name: person.name, created: now, seen: now, sessions: 0, admin: false }]
        return { id }
      }),
    setPersonPassword: (id) =>
      wait(() => {
        find(id)
      }),
    signOutPerson: (id) =>
      wait(() => {
        find(id).sessions = 0
      }),
  }
}

function teamsApi(wait: Wait): Pick<SettingsApi, 'teams' | 'createTeam' | 'renameTeam' | 'deleteTeam' | 'setTeamMember' | 'removeTeamMember' | 'grantTeam' | 'revokeTeam' | 'assignServiceAccount'> {
  const listing = initialTeams()
  const copy = <T>(value: T) => structuredClone(value)
  return {
    teams: () => wait(() => copy(listing)),
    createTeam: (id, name) =>
      wait(() => {
        const made: Team = { id, name, members: [], grantsTo: [] }
        if (!listing.teams.some((team) => team.id === id)) listing.teams.push(made)
        return copy(teamOf(listing, id))
      }),
    renameTeam: (id, name) =>
      wait(() => {
        const team = teamOf(listing, id)
        team.name = name
        return copy(team)
      }),
    deleteTeam: (id) =>
      wait(() => {
        teamOf(listing, id)
        const owner = `team:${id}`
        listing.teams = listing.teams.filter((team) => team.id !== id).map((team) => ({ ...team, grantsTo: team.grantsTo.filter((other) => other !== id) }))
        listing.serviceAccounts = listing.serviceAccounts.map((account) => (account.owner === owner ? { ...account, owner: 'org' } : account))
      }),
    setTeamMember: (id, user, role) =>
      wait(() => {
        const team = teamOf(listing, id)
        team.members = [...team.members.filter((member) => member.user !== user), { user, role }]
        return copy(team)
      }),
    removeTeamMember: (id, user) =>
      wait(() => {
        const team = teamOf(listing, id)
        team.members = team.members.filter((member) => member.user !== user)
      }),
    grantTeam: (id, to) =>
      wait(() => {
        const team = teamOf(listing, id)
        teamOf(listing, to)
        if (!team.grantsTo.includes(to)) team.grantsTo = [...team.grantsTo, to]
        return copy(team)
      }),
    revokeTeam: (id, to) =>
      wait(() => {
        const team = teamOf(listing, id)
        team.grantsTo = team.grantsTo.filter((other) => other !== to)
      }),
    assignServiceAccount: (key, owner) =>
      wait(() => {
        listing.serviceAccounts = [...listing.serviceAccounts.filter((account) => account.key !== key), { key, owner }]
      }),
  }
}

function accountApi(wait: Wait): Pick<SettingsApi, 'authMethods' | 'me' | 'sendCode' | 'verifyCode' | 'signInWithPassword' | 'setUpAdmin' | 'changePassword' | 'logout' | 'passkeySignInOptions' | 'signInWithPasskey' | 'passkeys' | 'passkeyEnrollOptions' | 'enrollPasskey' | 'removePasskey'> {
  let keys: PasskeyInfo[] = []
  const noPasskeys = () => {
    throw new ApiError(400, 'demo', say('passkeysNeedServer'))
  }
  return {
    authMethods: () => wait(() => ({ mode: 'local', methods: ['password', 'email', 'passkey', 'sso'], ssoLabel: '' })),
    me: () => wait(() => ME),
    sendCode: () => wait(() => undefined),
    verifyCode: () => wait(() => LOCAL),
    signInWithPassword: () => wait(() => LOCAL),
    setUpAdmin: () => wait(() => LOCAL),
    changePassword: () => wait(() => undefined),
    logout: () => wait(() => undefined),
    passkeySignInOptions: () => wait(noPasskeys),
    signInWithPasskey: () => wait(noPasskeys),
    passkeys: () => wait(() => structuredClone(keys)),
    passkeyEnrollOptions: () => wait(noPasskeys),
    enrollPasskey: () => wait(noPasskeys),
    removePasskey: (id) =>
      wait(() => {
        keys = keys.filter((key) => key.id !== id)
      }),
  }
}

export function mockSettings(wait: Wait, applications: () => Application[]): SettingsApi {
  return {
    ...accountApi(wait),
    ...memoryApi(wait, applications),
    ...accessApi(wait),
    ...peopleApi(wait),
    ...teamsApi(wait),
    ...routingApi(wait),
    artifactText: () => wait(() => say('artifactSample')),
  }
}

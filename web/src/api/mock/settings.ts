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
  SettingsApi,
  Shelf,
  SignedPerson,
} from '../settingsContract'
import { auditExport, auditFacets, auditPage, auditVerify } from './audit'
import { accountsOf, directoryApi, groupOf, initialDirectory, listedGroup, type DirectoryState } from './directory'
import { routingApi } from './routing'
import { say } from './say'

type Wait = <T>(value: () => T) => Promise<T>

const LOCAL: SignedPerson = { user: 'local', email: '', name: '' }
const ME: Me = { mode: 'local', user: LOCAL, admin: true, roles: ['admin'], grants: ['use', 'author', 'admin'] }
const DAY = 86_400

function memory(id: number, kind: Memory['kind'], text: string, tags: string[] = []): Memory {
  return { id, kind, text, tags }
}

function outside(id: number, kind: Memory['kind'], text: string, sources: string[]): Memory {
  return { ...memory(id, kind, text), lineage: { trust: 'external', sources } }
}

function kept(memories: Memory[]): Kept {
  return { memories, forgotten: [] }
}

function initialTree(applications: Application[]): MemoryTree {
  let next = 10
  const tree: ApplicationMemory[] = applications.map((application) => ({
    id: application.id,
    name: application.name,
    ...kept([memory(next++, 'semantic', say('memAppDeploy'), ['deploy']), outside(next++, 'semantic', say('memOutside'), [say('memSourceDesk')])]),
    repositories: application.repositories
      .filter((repository) => repository.directory)
      .map((repository) => ({ directory: repository.directory, team: [], ...kept([memory(next++, 'procedural', say('memRepoTests'), ['tests']), outside(next++, 'episodic', say('memOutsideMail'), [say('memSourceMail'), say('memSourceDesk')])]) })),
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

function missing(key: 'unknownMemory' | 'unknownDevice'): ApiError {
  return new ApiError(404, 'not_found', say(key))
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
    kinds: [{ kind: 'probe' }],
    devices: [
      { device: 'd-1', kind: 'probe', name: 'Sonda da mesa', platform: 'mac', created: now - 10 * DAY, connected: true },
      { device: 'd-2', kind: 'probe', name: 'Sonda do notebook', platform: 'win', created: now - 3 * DAY, connected: false },
    ],
  }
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
        if (change.op === 'purge_source') {
          const named = (one: Memory) => one.lineage?.sources?.includes(change.source) ?? false
          place.memories = place.memories.filter((one) => !named(one))
          place.forgotten = place.forgotten.filter((gone) => !named(gone.memory))
        } else if (change.op === 'purge') {
          place.memories = place.memories.filter((one) => one.id !== change.id)
          place.forgotten = place.forgotten.filter((gone) => gone.memory.id !== change.id)
        } else if (change.op === 'forget') {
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

function groupsApi(state: DirectoryState, wait: Wait): Pick<SettingsApi, 'serviceAccounts' | 'grantGroup' | 'revokeGroup' | 'assignServiceAccount'> {
  return {
    serviceAccounts: () => wait(() => accountsOf(state)),
    grantGroup: (id, to) =>
      wait(() => {
        const group = groupOf(state, id)
        groupOf(state, to)
        if (!group.grantsTo.includes(to)) group.grantsTo = [...group.grantsTo, to]
        return listedGroup(group)
      }),
    revokeGroup: (id, to) =>
      wait(() => {
        const group = groupOf(state, id)
        group.grantsTo = group.grantsTo.filter((other) => other !== to)
      }),
    assignServiceAccount: (key, owner) =>
      wait(() => {
        state.accounts = state.accounts.map((account) => (account.key === key ? { key, owner } : account))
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
    me: () => wait(() => (import.meta.env.VITE_MOCK_MODE === 'shared' ? { ...ME, mode: 'shared', admin: true } : ME)),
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
  const directory = initialDirectory()
  return {
    ...accountApi(wait),
    ...memoryApi(wait, applications),
    ...accessApi(wait),
    ...directoryApi(directory, wait),
    ...groupsApi(directory, wait),
    ...routingApi(wait, directory),
    audit: (query) => wait(() => auditPage(query)),
    auditFacets: () => wait(auditFacets),
    auditVerify: () => wait(auditVerify),
    auditExport: (query) => wait(() => auditExport(query)),
    artifactText: () => wait(() => say('artifactSample')),
  }
}

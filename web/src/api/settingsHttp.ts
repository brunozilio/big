import { SETTINGS_ROUTES as R, type Me, type SettingsApi } from './settingsContract'

type Call = <T>(method: string, path: string, body?: unknown) => Promise<T>

type Fetch = (input: string, init?: RequestInit) => Promise<Response>

export function settingsHttp(call: Call, fetcher: Fetch, signedOut: (error: unknown) => boolean): SettingsApi {
  return {
    authMethods: () => call('GET', R.methods),
    me: () =>
      call<Me>('GET', R.me).catch((error: unknown) => {
        if (signedOut(error)) return null
        throw error
      }),
    sendCode: (email) => call('POST', R.email, { email }),
    verifyCode: (email, code) => call('POST', R.verify, { email, code }),
    signInWithPassword: (login, password) => call('POST', R.password, { login, password }),
    setUpAdmin: (token, login, password) => call('POST', R.setup, { token, login, password }),
    changePassword: (current, password) => call('PUT', R.accountPassword, { current, password }),
    logout: () => call('POST', R.logout, {}),
    passkeySignInOptions: () => call('POST', R.passkeyOptions, {}),
    signInWithPasskey: (assertion) => call('POST', R.passkey, assertion),
    passkeys: () => call('GET', R.passkeys),
    passkeyEnrollOptions: () => call('POST', R.enrollOptions, {}),
    enrollPasskey: (enrollment) => call('POST', R.passkeys, enrollment),
    removePasskey: (id) => call('DELETE', R.removePasskey(id)),
    memories: () => call('GET', R.memories),
    changeMemory: (shelf, change) => call('POST', R.memories, { shelf, edit: change }),
    moveMemory: (from, id, to) => call('POST', R.moveMemory, { from, id, to }),
    permissions: () => call('GET', R.permissions),
    savePermissions: (grants) => call('PUT', R.permissions, { grants }),
    permissionDiscovery: () => call('GET', R.discovery),
    discoverPermissions: () => call('POST', R.discovery, {}),
    dismissDiscovery: () => call('DELETE', R.discovery),
    devices: () => call('GET', R.devices),
    pairDevice: () => call('POST', R.pairing),
    forgetDevice: (device) => call('DELETE', R.device(device)),
    directory: () => call('GET', R.directory),
    addDirectoryPerson: (person) => call('POST', R.directoryPeople, person),
    editDirectoryPerson: (id, person) => call('PATCH', R.directoryPerson(id), person),
    removeDirectoryPerson: (id) => call('DELETE', R.directoryPerson(id)),
    createArea: (name, parent) => call('POST', R.directoryAreas, { name, parent }),
    editArea: (id, change) => call('PATCH', R.directoryArea(id), change),
    removeArea: (id) => call('DELETE', R.directoryArea(id)),
    addAreaPerson: (area, person, role) => call('PUT', R.areaPerson(area, person), { role }),
    removeAreaPerson: (area, person) => call('DELETE', R.areaPerson(area, person)),
    addAreaArea: (area, member) => call('PUT', R.areaArea(area, member)),
    removeAreaArea: (area, member) => call('DELETE', R.areaArea(area, member)),
    setPersonPassword: (id, password) => call('PUT', R.personPassword(id), { password }),
    signOutPerson: (id) => call('DELETE', R.personSessions(id)),
    teams: () => call('GET', R.teams),
    grantTeam: (team, to) => call('PUT', R.grant(team, to)),
    revokeTeam: (team, to) => call('DELETE', R.grant(team, to)),
    assignServiceAccount: (key, owner) => call('PUT', R.serviceAccounts, { key, owner }),
    aiRouting: () => call('GET', R.aiRouting),
    saveAiRouting: (change) => call('PUT', R.aiRouting, change),
    artifactText: (source) => fetcher(source).then((res) => (res.ok ? res.text() : Promise.reject(new Error(res.statusText)))),
  }
}

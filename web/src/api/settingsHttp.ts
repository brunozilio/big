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
    browser: () => call('GET', R.browser),
    setBrowser: (enabled) => call('PUT', R.browser, { enabled }),
    pairBrowser: () => call('POST', R.pairing),
    forgetBrowserDevice: (device) => call('DELETE', R.device(device)),
    people: () => call('GET', R.people),
    addPerson: (person) => call('POST', R.people, person),
    setPersonPassword: (id, password) => call('PUT', R.personPassword(id), { password }),
    signOutPerson: (id) => call('DELETE', R.personSessions(id)),
    teams: () => call('GET', R.teams),
    createTeam: (id, name) => call('POST', R.teams, { id, name }),
    setTeamMember: (team, user, role) => call('PUT', R.member(team, user), { role }),
    removeTeamMember: (team, user) => call('DELETE', R.member(team, user)),
    grantTeam: (team, to) => call('PUT', R.grant(team, to)),
    revokeTeam: (team, to) => call('DELETE', R.grant(team, to)),
    assignServiceAccount: (key, owner) => call('PUT', R.serviceAccounts, { key, owner }),
    aiRouting: () => call('GET', R.aiRouting),
    saveAiRouting: (rules) => call('PUT', R.aiRouting, { rules }),
    previewAiRouting: (ask) => call('POST', R.aiPreview, ask),
    artifactText: (source) => fetcher(source).then((res) => (res.ok ? res.text() : Promise.reject(new Error(res.statusText)))),
  }
}

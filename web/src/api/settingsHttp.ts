import { SETTINGS_ROUTES as R, type Me, type SettingsApi } from './settingsContract'

type Call = <T>(method: string, path: string, body?: unknown) => Promise<T>

type Fetch = (input: string, init?: RequestInit) => Promise<Response>

export function settingsHttp(call: Call, text: (path: string) => Promise<string>, fetcher: Fetch, signedOut: (error: unknown) => boolean): SettingsApi {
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
    revokePermission: (grant) => call('POST', R.revokePermission, grant),
    permissionDiscovery: () => call('GET', R.discovery),
    discoverPermissions: () => call('POST', R.discovery, {}),
    dismissDiscovery: () => call('DELETE', R.discovery),
    browser: () => call('GET', R.browser),
    setBrowser: (enabled) => call('PUT', R.browser, { enabled }),
    pairBrowser: () => call('POST', R.pairing),
    forgetBrowserDevice: (device) => call('DELETE', R.device(device)),
    directoryPeople: (ask) => call('GET', R.directoryPeople(ask)),
    directoryGroups: (ask) => call('GET', R.directoryGroups(ask)),
    directoryPerson: (id) => call('GET', R.directoryPerson(id)),
    directoryGroup: (id) => call('GET', R.directoryGroup(id)),
    addDirectoryPerson: (person) => call('POST', R.directoryPeople(), person),
    editDirectoryPerson: (id, person) => call('PATCH', R.directoryPerson(id), person),
    removeDirectoryPerson: (id) => call('DELETE', R.directoryPerson(id)),
    createGroup: (name) => call('POST', R.directoryGroups(), { name }),
    renameGroup: (id, name) => call('PATCH', R.directoryGroup(id), { name }),
    removeGroup: (id) => call('DELETE', R.directoryGroup(id)),
    setGroupMember: (group, person, role) => call('PUT', R.groupPerson(group, person), { role }),
    removeGroupMember: (group, person) => call('DELETE', R.groupPerson(group, person)),
    roles: () => call('GET', R.roles),
    assignRoles: (id, roles) => call('PUT', R.personRoles(id), { roles }),
    audit: (query) => call('GET', R.audit(query)),
    auditFacets: () => call('GET', R.auditFacets),
    auditVerify: () => call('GET', R.auditVerify),
    auditExport: (query) => text(R.auditExport(query)),
    setPersonPassword: (id, password) => call('PUT', R.personPassword(id), { password }),
    signOutPerson: (id) => call('DELETE', R.personSessions(id)),
    serviceAccounts: () => call('GET', R.serviceAccounts),
    grantGroup: (group, to) => call('PUT', R.grant(group, to)),
    revokeGroup: (group, to) => call('DELETE', R.grant(group, to)),
    assignServiceAccount: (key, owner) => call('PUT', R.serviceAccounts, { key, owner }),
    aiRouting: () => call('GET', R.aiRouting),
    aiRoutingValues: (field, ask) => call('GET', R.aiRoutingValues(field, ask)),
    localModels: () => call('GET', R.localModels),
    resumeLocalModel: (provider, key) => call('POST', R.resumeLocalModel(provider, key)),
    removeLocalModel: (provider, key) => call('DELETE', R.localModel(provider, key)),
    saveAiRouting: (change) => call('PUT', R.aiRouting, change),
    artifactText: (source) => fetcher(source).then((res) => (res.ok ? res.text() : Promise.reject(new Error(res.statusText)))),
  }
}

export type AuthMode = 'local' | 'shared'
export type AuthMethod = 'password' | 'email' | 'passkey' | 'sso'

export interface AuthMethods {
  mode: AuthMode
  methods: AuthMethod[]
  ssoLabel: string
  setup?: boolean
}

export interface SignedPerson {
  user: string
  email: string
  name: string
}

export interface Me {
  mode: AuthMode
  user: SignedPerson
  admin: boolean
  roles?: string[]
  grants?: string[]
}

export interface PasskeyInfo {
  id: string
  name: string
  created: number
  used: number | null
}

export interface DeviceInfo {
  id: string
  kind: string
  name: string
  created: number
  used: number
  expires: number
}

export interface DevicePairing {
  url: string
  expiresIn: number
  secure: boolean
}

export interface DeviceRequest {
  kind: string
  name: string
  state: string
  created: number
  expires: number
}

export interface PasskeySignInOptions {
  challengeId: string
  publicKey: { challenge: string; rpId: string; timeout: number; userVerification: UserVerificationRequirement }
}

export interface PasskeyAssertion {
  challenge: string
  id: string
  clientDataJson: string
  authenticatorData: string
  signature: string
}

export interface PasskeyEnrollOptions {
  challengeId: string
  publicKey: {
    challenge: string
    rp: PublicKeyCredentialRpEntity
    user: { id: string; name: string; displayName: string }
    pubKeyCredParams: PublicKeyCredentialParameters[]
    excludeCredentials: { type: 'public-key'; id: string }[]
    authenticatorSelection: AuthenticatorSelectionCriteria
    attestation: AttestationConveyancePreference
    timeout: number
  }
}

export interface PasskeyEnrollment {
  challenge: string
  id: string
  clientDataJson: string
  authenticatorData: string
  publicKey: string
  publicKeyAlgorithm: number
  name: string
}

export interface RoleInfo {
  name: string
  grants: string[]
}

export interface RolesInfo {
  roles: RoleInfo[]
  defaultRole: string
  adminRole: string
}

export interface Standing {
  admin: boolean
  listedAdmin: boolean
  roles: string[]
  assigned: string[]
  sso: string[]
}

export interface AuditRecord {
  seq: number
  at: number
  actor: string | null
  subject: string | null
  application?: string | null
  action: string
  policy: string | null
  outcome: string | null
  detail: Record<string, unknown>
  prev: string
  hash: string
}

export interface AuditQuery {
  agent?: string
  person?: string
  action?: string
  from?: number
  to?: number
  before?: number
  limit?: number
}

export interface AuditPage {
  records: AuditRecord[]
  next: number | null
}

export interface AuditFacets {
  actors: string[]
  subjects: string[]
  actions: string[]
}

export interface AuditVerified {
  checked: number
  first: number | null
  last: number | null
  broken: number | null
}

export type MemoryTrust = 'external' | 'system' | 'user-authored'

export interface MemoryLineage {
  trust: MemoryTrust
  sources?: string[]
  label?: string
}

export type MemoryKind = 'episodic' | 'semantic' | 'procedural'

export interface Memory {
  id: number
  kind: MemoryKind
  text: string
  tags: string[]
  lineage?: MemoryLineage | null
}

export interface Forgotten {
  memory: Memory
  at: number
}

export interface Kept {
  memories: Memory[]
  forgotten: Forgotten[]
}

export interface RepositoryMemory extends Kept {
  directory: string
  team: Memory[]
}

export interface ApplicationMemory extends Kept {
  id: string
  name: string
  repositories: RepositoryMemory[]
}

export interface MemoryTree {
  global: Kept
  applications: ApplicationMemory[]
}

export type Shelf = { scope: 'global' } | { scope: 'application'; id: string } | { scope: 'repository'; directory: string }

export type MemoryChange = { op: 'forget' | 'restore' | 'purge'; id: number } | { op: 'purge_source'; source: string }

export type GrantKind = 'command' | 'site' | 'tool'

export type Behavior = 'allow' | 'ask' | 'deny'

export type GrantScope = { session: string } | { item: string } | { workflow: string }

export interface GrantSource {
  via: 'approval' | 'settings' | 'defaults'
  at: number
  session?: string
}

export interface Grant {
  kind: GrantKind
  value: string
  behavior?: Behavior
  scope?: GrantScope
  expiresAt?: number
  source?: GrantSource
}

export interface ListProblem {
  fallback?: 'last_good' | 'closed'
  error?: string
  dropped?: Grant[]
}

export interface PermissionList {
  grants: Grant[]
  problem?: ListProblem | null
  version?: string
}

export interface Suggested {
  grant: Grant
  why: string
}

export type Discovery = { state: 'idle' } | { state: 'running' } | { state: 'failed' } | { state: 'ready'; suggestions: Suggested[] }

export interface ConnectedBrowser {
  deviceId: string
  name: string
  platform: string
  version: string
}

export interface PairedDevice {
  device: string
  name: string
  created: number
  connected: boolean
}

export interface BrowserStatus {
  enabled: boolean
  server: string
  browsers: ConnectedBrowser[]
  extensionFolder: string
  tools: string[]
  cloud?: boolean
  devices?: PairedDevice[]
  package?: string
  build?: string | null
}

export interface BrowserPairing {
  code: string
  server: string
}

export type GroupRole = 'lead' | 'member'

export interface Group {
  id: string
  name: string
  members: { user: string; role: GroupRole }[]
  grantsTo: string[]
}

export interface ServiceAccount {
  key: string
  owner: string
  ownerName: string | null
}

export interface DirectoryPage<T> {
  items: T[]
  next: string | null
}

export interface DirectoryAsk {
  q?: string
  cursor?: string
  limit?: number
}

export interface PeopleAsk extends DirectoryAsk {
  group?: string
  outOf?: string
}

export interface GroupsAsk extends DirectoryAsk {
  person?: string
  without?: string
  sharedBy?: string
  unsharedBy?: string
}

export interface DirectoryGroup {
  id: string
  name: string
  logo?: string | null
}

export interface DirectoryPerson {
  id: string
  name: string
  email: string
  external: boolean
  self: boolean
  role: GroupRole | null
}

export interface DirectoryPersonDetail extends DirectoryPerson {
  sessions: number
  standing?: Standing
}

export interface PersonEntry {
  name: string
  email: string
  password?: string
}

export interface AiCondition {
  field: string
  values: string[]
}

export interface AiLimit {
  cap?: number | null
  window?: string | null
}

export type AiUse = ({ account: string } | { pool: string }) & AiLimit

export interface AiRule {
  id: string
  name: string
  when: AiCondition[]
  use: AiUse[]
  model: string | null
  spread: string
}

export interface AiPool {
  id: string
  name: string
  accounts: string[]
}

export interface AiChoice {
  id: string
  label: string
}

export interface AiWindow {
  id: string
  label: string
  usage: number
}

export interface AiAccount {
  id: string
  connection: string
  provider: string
  providerName: string
  label: string
  way: string
  status: 'ok' | 'error' | 'blocked'
  reason?: string
  usage: number | null
  windows: AiWindow[]
  models: AiChoice[]
}

export interface AiField {
  key: string
  label: string
  values: AiChoice[]
  search?: boolean
}

export interface AiSpread {
  key: string
  label: string
}

export interface AiRouting {
  rules: AiRule[]
  pools: AiPool[]
  accounts: AiAccount[]
  fields: AiField[]
  spreads: AiSpread[]
  version?: string
}

export interface AiRoutingChange {
  rules: AiRule[]
  pools: AiPool[]
  version?: string
}

export interface LocalModel {
  provider: string
  key: string
  name: string
  detail: string
  state: 'installed' | 'installing' | 'paused' | 'failed' | 'absent'
  reason: string | null
  received: number
  total: number | null
  bytes: number | null
  run: 'answering' | 'running' | 'starting' | null
}

export interface LocalModels {
  locals: LocalModel[]
}

export interface SettingsApi {
  authMethods(): Promise<AuthMethods>
  me(): Promise<Me | null>
  sendCode(email: string): Promise<void>
  verifyCode(email: string, code: string): Promise<SignedPerson>
  signInWithPassword(login: string, password: string): Promise<SignedPerson>
  setUpAdmin(token: string, login: string, password: string): Promise<SignedPerson>
  changePassword(current: string, password: string): Promise<void>
  logout(): Promise<void>
  passkeySignInOptions(): Promise<PasskeySignInOptions>
  signInWithPasskey(assertion: PasskeyAssertion): Promise<SignedPerson>
  passkeys(): Promise<PasskeyInfo[]>
  passkeyEnrollOptions(): Promise<PasskeyEnrollOptions>
  enrollPasskey(enrollment: PasskeyEnrollment): Promise<void>
  removePasskey(id: string): Promise<void>
  devices(): Promise<DeviceInfo[]>
  removeDevice(id: string): Promise<void>
  pairDevice(): Promise<DevicePairing>
  unpairDevice(): Promise<void>
  deviceRequest(code: string): Promise<DeviceRequest>
  decideDevice(code: string, approve: boolean): Promise<void>
  memories(): Promise<MemoryTree>
  changeMemory(shelf: Shelf, change: MemoryChange): Promise<MemoryTree>
  moveMemory(from: Shelf, id: number, to: Shelf): Promise<MemoryTree>
  permissions(): Promise<PermissionList>
  savePermissions(grants: Grant[], version?: string): Promise<PermissionList>
  revokePermission(grant: Grant): Promise<PermissionList>
  permissionDiscovery(): Promise<Discovery>
  discoverPermissions(): Promise<Discovery>
  dismissDiscovery(): Promise<void>
  browser(): Promise<BrowserStatus>
  setBrowser(enabled: boolean): Promise<BrowserStatus>
  pairBrowser(): Promise<BrowserPairing>
  forgetBrowserDevice(device: string): Promise<void>
  directoryPeople(ask: PeopleAsk): Promise<DirectoryPage<DirectoryPerson>>
  directoryGroups(ask: GroupsAsk): Promise<DirectoryPage<DirectoryGroup>>
  directoryPerson(id: string): Promise<DirectoryPersonDetail>
  directoryGroup(id: string): Promise<DirectoryGroup>
  addDirectoryPerson(person: PersonEntry): Promise<DirectoryPersonDetail>
  editDirectoryPerson(id: string, person: PersonEntry): Promise<DirectoryPersonDetail>
  removeDirectoryPerson(id: string): Promise<void>
  createGroup(name: string): Promise<DirectoryGroup>
  renameGroup(id: string, name: string): Promise<DirectoryGroup>
  setGroupLogo(id: string, logo: string | null): Promise<DirectoryGroup>
  removeGroup(id: string): Promise<void>
  setGroupMember(group: string, person: string, role: GroupRole): Promise<void>
  removeGroupMember(group: string, person: string): Promise<void>
  roles(): Promise<RolesInfo>
  assignRoles(id: string, roles: string[]): Promise<void>
  audit(query: AuditQuery): Promise<AuditPage>
  auditFacets(): Promise<AuditFacets>
  auditVerify(): Promise<AuditVerified>
  auditExport(query: AuditQuery): Promise<string>
  setPersonPassword(id: string, password: string): Promise<void>
  signOutPerson(id: string): Promise<void>
  serviceAccounts(): Promise<ServiceAccount[]>
  grantGroup(group: string, to: string): Promise<Group>
  revokeGroup(group: string, to: string): Promise<void>
  assignServiceAccount(key: string, owner: string): Promise<void>
  aiRouting(): Promise<AiRouting>
  aiRoutingValues(field: string, ask: DirectoryAsk): Promise<DirectoryPage<AiChoice>>
  localModels(): Promise<LocalModels>
  resumeLocalModel(provider: string, key: string): Promise<LocalModels>
  removeLocalModel(provider: string, key: string): Promise<void>
  saveAiRouting(change: AiRoutingChange): Promise<AiRouting>
  artifactText(source: string): Promise<string>
}

const group = (id: string) => `/api/groups/${encodeURIComponent(id)}`

function asked(ask: object): string {
  const query = new URLSearchParams()
  for (const [key, value] of Object.entries(ask)) if (value !== undefined && value !== '') query.set(key, String(value))
  const text = query.toString()
  return text ? `?${text}` : ''
}

const localModel = (provider: string, key: string) => `/api/ai/locals/${encodeURIComponent(provider)}/${encodeURIComponent(key)}`
const directoryPerson = (id: string) => `/api/admin/directory/people/${encodeURIComponent(id)}`
const directoryGroup = (id: string) => `/api/admin/directory/groups/${encodeURIComponent(id)}`

export const SETTINGS_ROUTES = {
  methods: '/api/auth/methods',
  me: '/api/auth/me',
  logout: '/api/auth/logout',
  email: '/api/auth/email',
  verify: '/api/auth/email/verify',
  password: '/api/auth/password',
  setup: '/api/auth/setup',
  accountPassword: '/api/account/password',
  sso: (next: string) => `/api/auth/sso/start?next=${encodeURIComponent(next)}`,
  passkeyOptions: '/api/auth/passkey/options',
  passkey: '/api/auth/passkey',
  passkeys: '/api/account/passkeys',
  enrollOptions: '/api/account/passkeys/options',
  removePasskey: (id: string) => `/api/account/passkeys/${encodeURIComponent(id)}`,
  devices: '/api/account/devices',
  deviceCode: '/api/account/device-code',
  removeDevice: (id: string) => `/api/account/devices/${encodeURIComponent(id)}`,
  deviceRequest: (code: string) => `/api/account/device-requests/${encodeURIComponent(code)}`,
  memories: '/api/memories',
  moveMemory: '/api/memories/move',
  permissions: '/api/permissions',
  revokePermission: '/api/permissions/revoke',
  discovery: '/api/permissions/discover',
  browser: '/api/browser',
  extensionZip: '/api/browser/extension.zip',
  pairing: '/api/browser/pairing',
  device: (device: string) => `/api/browser/devices/${encodeURIComponent(device)}`,
  directoryPeople: (ask: PeopleAsk = {}) => `/api/admin/directory/people${asked(ask)}`,
  directoryPerson,
  directoryGroups: (ask: GroupsAsk = {}) => `/api/admin/directory/groups${asked(ask)}`,
  directoryGroup,
  groupLogo: (id: string) => `${directoryGroup(id)}/logo`,
  groupPerson: (id: string, person: string) => `${directoryGroup(id)}/people/${encodeURIComponent(person)}`,
  roles: '/api/admin/roles',
  personRoles: (id: string) => `/api/admin/people/${encodeURIComponent(id)}/roles`,
  audit: (query: AuditQuery = {}) => `/api/admin/audit${asked(query)}`,
  auditExport: (query: AuditQuery = {}) => `/api/admin/audit/export${asked(query)}`,
  auditFacets: '/api/admin/audit/facets',
  auditVerify: '/api/admin/audit/verify',
  personPassword: (id: string) => `/api/admin/people/${encodeURIComponent(id)}/password`,
  personSessions: (id: string) => `/api/admin/people/${encodeURIComponent(id)}/sessions`,
  grant: (id: string, to: string) => `${group(id)}/grants/${encodeURIComponent(to)}`,
  serviceAccounts: '/api/admin/service-accounts',
  localModels: '/api/ai/locals',
  localModel,
  resumeLocalModel: (provider: string, key: string) => `${localModel(provider, key)}/resume`,
  aiRouting: '/api/ai/routing',
  aiRoutingValues: (field: string, ask: DirectoryAsk = {}) => `/api/ai/routing/values${asked({ field, ...ask })}`,
}

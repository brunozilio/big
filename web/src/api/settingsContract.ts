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
}

export interface PasskeyInfo {
  id: string
  name: string
  created: number
  used: number | null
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

export type MemoryKind = 'episodic' | 'semantic' | 'procedural'

export interface Memory {
  id: number
  kind: MemoryKind
  text: string
  tags: string[]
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

export interface MemoryChange {
  op: 'forget' | 'restore'
  id: number
}

export type GrantKind = 'command' | 'site' | 'tool'

export type Behavior = 'allow' | 'ask' | 'deny'

export interface Grant {
  kind: GrantKind
  value: string
  behavior?: Behavior
}

export interface ListProblem {
  fallback?: 'last_good' | 'closed'
  error?: string
  dropped?: Grant[]
}

export interface PermissionList {
  grants: Grant[]
  problem?: ListProblem | null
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

export interface PersonRow {
  id: string
  email: string
  name: string
  created: number
  seen: number
  sessions: number
  admin: boolean
}

export interface NewPerson {
  login: string
  name: string
  password: string
}

export type TeamRole = 'lead' | 'member'

export interface TeamMember {
  user: string
  role: TeamRole
}

export interface Team {
  id: string
  name: string
  members: TeamMember[]
  grantsTo: string[]
}

export interface ServiceAccount {
  key: string
  owner: string
}

export interface TeamListing {
  teams: Team[]
  serviceAccounts: ServiceAccount[]
}

export interface AiCondition {
  field: string
  values: string[]
}

export type AiUse = { account: string } | { pool: string }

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
  provider: string
  providerName: string
  label: string
  way: string
  wayLabel: string
  status: 'ok' | 'error' | 'blocked'
  reason?: string
  usageCap: number | null
  window: string | null
  usage: number | null
  windows: AiWindow[]
  models: AiChoice[]
}

export interface AiField {
  key: string
  label: string
  values: AiChoice[]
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
}

export interface AiAccountSetting {
  id: string
  usageCap: number | null
  window: string | null
}

export interface AiRoutingChange {
  rules: AiRule[]
  pools: AiPool[]
  accounts: AiAccountSetting[]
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
  memories(): Promise<MemoryTree>
  changeMemory(shelf: Shelf, change: MemoryChange): Promise<MemoryTree>
  moveMemory(from: Shelf, id: number, to: Shelf): Promise<MemoryTree>
  permissions(): Promise<PermissionList>
  savePermissions(grants: Grant[]): Promise<PermissionList>
  permissionDiscovery(): Promise<Discovery>
  discoverPermissions(): Promise<Discovery>
  dismissDiscovery(): Promise<void>
  browser(): Promise<BrowserStatus>
  setBrowser(enabled: boolean): Promise<BrowserStatus>
  pairBrowser(): Promise<BrowserPairing>
  forgetBrowserDevice(device: string): Promise<void>
  people(): Promise<PersonRow[]>
  addPerson(person: NewPerson): Promise<{ id: string }>
  setPersonPassword(id: string, password: string): Promise<void>
  signOutPerson(id: string): Promise<void>
  teams(): Promise<TeamListing>
  createTeam(id: string, name: string): Promise<Team>
  setTeamMember(team: string, user: string, role: TeamRole): Promise<Team>
  removeTeamMember(team: string, user: string): Promise<void>
  grantTeam(team: string, to: string): Promise<Team>
  revokeTeam(team: string, to: string): Promise<void>
  assignServiceAccount(key: string, owner: string): Promise<void>
  aiRouting(): Promise<AiRouting>
  saveAiRouting(change: AiRoutingChange): Promise<AiRouting>
  artifactText(source: string): Promise<string>
}

const team = (id: string) => `/api/teams/${encodeURIComponent(id)}`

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
  memories: '/api/memories',
  moveMemory: '/api/memories/move',
  permissions: '/api/permissions',
  discovery: '/api/permissions/discover',
  browser: '/api/browser',
  extensionZip: '/api/browser/extension.zip',
  pairing: '/api/browser/pairing',
  device: (device: string) => `/api/browser/devices/${encodeURIComponent(device)}`,
  people: '/api/admin/people',
  personPassword: (id: string) => `/api/admin/people/${encodeURIComponent(id)}/password`,
  personSessions: (id: string) => `/api/admin/people/${encodeURIComponent(id)}/sessions`,
  teams: '/api/teams',
  member: (id: string, user: string) => `${team(id)}/members/${encodeURIComponent(user)}`,
  grant: (id: string, to: string) => `${team(id)}/grants/${encodeURIComponent(to)}`,
  serviceAccounts: '/api/admin/service-accounts',
  aiRouting: '/api/ai/routing',
}

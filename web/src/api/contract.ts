import type { SettingsApi } from './settingsContract'

export type Iso = string

export type BoardGroup = 'you' | 'running' | 'delivered'
export const BOARD_GROUPS: BoardGroup[] = ['you', 'running', 'delivered']

export type StepState = 'pending' | 'running' | 'waiting_human' | 'passed' | 'failed' | 'skipped'
export const STEP_STATES: StepState[] = ['pending', 'running', 'waiting_human', 'passed', 'failed', 'skipped']

export type Tone = 'neutral' | 'info' | 'success' | 'warning' | 'danger' | 'accent'

export type AgentShape = 'circle' | 'squircle' | 'triangle' | 'cloud' | 'drop' | 'pill' | 'hexagon'

export type AvatarLook = { kind: 'agent'; shape: AgentShape; color: string } | { kind: 'image'; url: string }

export interface Person {
  id: string
  name: string
  avatar: AvatarLook | null
  you?: boolean
  agent?: boolean
}

export interface ProviderMark {
  provider: string
  name: string
  logo: string
}

export interface ExternalRef extends ProviderMark {
  connection: string
  key: string
  url: string | null
}

export type ChecksState = 'pending' | 'running' | 'passed' | 'failed'

export interface OriginRef extends Omit<ExternalRef, keyof ProviderMark> {
  provider: string | null
  name: string | null
  logo: string | null
  kind: string
  repository: string | null
}

export interface OutputRef extends ExternalRef {
  kind: string
  done: boolean
}

export interface ItemReference {
  provider: string | null
  name: string | null
  logo: string | null
  connection: string | null
  key: string
  url: string | null
  kind: string
  state: string | null
  done: boolean
}

export interface DiffSummary {
  files: number
  additions: number
  deletions: number
  url: string | null
}

export interface Said {
  key: string
  vars?: Record<string, string | number>
}

export interface Impediment {
  reason: string
  said?: Said | null
  detail?: string
  connect: ProviderMark | null
  base?: BaseGap | null
}

export interface BaseGap {
  repository: string
  name: string
  missing: string
}

export interface BaseBranches {
  branches: string[]
  default: string | null
}

export interface BaseChoice {
  repository: string
  base: string
  from?: string
}

export interface Attention {
  badge: { text: string; tone: Tone; icon?: string; said?: Said | null } | null
  diff: DiffSummary | null
  action: { label: string; icon?: string; step: string; said?: Said | null } | null
}

export interface Activity {
  text: string
  said?: Said | null
  since: Iso
  tone?: 'danger'
}

export interface ItemStep {
  id: string
  label: string
  icon: string
  logo?: string
  requires?: string
  parent?: string
  depth?: number
  provider?: string
  state: StepState
  attempts: number
  seconds: number
}

export interface ItemSource {
  kind: string
  key: string
  connection: string | null
  repository: string | null
  provider: string | null
  name: string | null
  logo: string | null
  url: string | null
}

export interface ItemGit {
  repository: string
  name: string
  base: string | null
  head: string | null
}

export interface NewSource {
  kind: string
  connection: string | null
  subject: string
  repository?: string
}

export type NewGit = Record<string, { base?: string; head?: string }>

export interface Item {
  id: string
  title: string
  untitled?: boolean
  workflow: string
  group: BoardGroup
  status: string | null
  origin: OriginRef | null
  output: OutputRef | null
  references: ItemReference[]
  sources: ItemSource[]
  git: ItemGit[]
  steps: ItemStep[]
  current: string | null
  live: boolean
  activity: Activity | null
  impediment: Impediment | null
  attention: Attention | null
  recap: string | null
  createdAt: Iso
  updatedAt: Iso
  doneAt: Iso | null
  archivedAt: Iso | null
  links?: string[]
  groups?: Grouping | null
  aside?: boolean
  trail?: unknown
  accepting?: boolean
  joinable?: boolean
  running?: string[]
  application?: ItemApplication | null
}

export interface ItemApplication {
  id: string
  name: string
}

export interface NewItem {
  inGroup?: string | null
  application?: string | null
  text: string
  sources?: NewSource[]
  git?: NewGit
  workflow?: string
  model: string
  effort: Effort
  attachments: string[]
}

export interface Attempt {
  n: number
  state: StepState
  startedAt: Iso
  endedAt: Iso | null
}

export interface StepView {
  item: string
  step: string
  attempt: number
  attempts: Attempt[]
  blocks: StepBlock[]
  asked?: string | null
}

export type CommandState = 'todo' | 'running' | 'done' | 'failed'

export interface Command {
  name: string
  state: CommandState
  seconds: number | null
  log: string
  session?: string | null
  files?: EvidenceFile[]
}

export interface EvidenceFile {
  id: string
  name: string
  size?: number
}

export interface FormField {
  name: string
  label: string
  kind: 'text' | 'textarea' | 'select'
  value?: string
  placeholder?: string
  options?: { value: string; label: string }[]
  mono?: boolean
  secret?: boolean
  help?: string
  optional?: boolean
}

export type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger'

export interface ActionButton {
  action: string
  label: string
  icon?: string
  variant?: ButtonVariant
  payload?: unknown
}

export interface OpenBlock {
  waiting?: boolean
  capability?: string
}

export type Block = (
  | { type: 'chat'; session: string; composer: boolean; title?: string }
  | { type: 'markdown'; text: string; muted?: boolean }
  | { type: 'logs'; commands: Command[] }
  | { type: 'calls'; calls: ToolCall[] }
  | { type: 'form'; title?: string; fields: FormField[]; submit: { action: string; label: string } }
  | { type: 'actions'; buttons: ActionButton[] }
) & OpenBlock

export type BlockType = Block['type']

export type OpenStepBlock = { type: string; waiting?: boolean } & Record<string, unknown>

export type StepBlock = Block | OpenStepBlock

export interface HumanInput {
  action: string
  payload: unknown
  asked?: string | null
}

export interface Comment {
  id: string
  author: Person
  body: string
  at: Iso
  kind: 'comment' | 'approved' | 'changes'
  file?: string
  line?: number
}

export interface RemoteOption {
  value: string
  name: string
  url: string
}

export type ConnectionCall =
  | { action: 'pick'; args: { pick: string; query: string; bound?: string }; result: PickRow[] }
  | { action: 'mcp.tools'; args: Record<string, never>; result: McpTool[] }
  | { action: `${string}.options`; args: { query?: string; field?: string; chosen?: Record<string, string>; names?: string[]; page?: number }; result: BindingOption[] }

export interface McpTool {
  name: string
}

export type CallAction = ConnectionCall['action']
export type CallArgs<A extends string> = A extends CallAction ? Extract<ConnectionCall, { action: A }>['args'] : Record<string, unknown>
export type CallResult<A extends string> = A extends CallAction ? Extract<ConnectionCall, { action: A }>['result'] : unknown

export type SessionStatus = 'idle' | 'running' | 'waiting'
export type SessionMode = 'auto' | 'ask' | 'plan'

export interface Agent {
  id: string
  name: string
  avatar: AvatarLook | null
}

export interface ThinkingStep {
  text: string
  done: boolean
}

export type ToolKind = 'command' | 'edit' | 'read' | 'search' | 'call' | 'subagent'

export interface ToolCall {
  id: string
  kind: ToolKind
  title: string
  tag: string
  logo?: string
  state: 'running' | 'ok' | 'error'
  input?: unknown
  output?: string
  diff?: string
  durationMs: number
  steps?: string[]
  job?: string
  jobRunning?: boolean
  jobStoppable?: boolean
}

export interface AskQuestion {
  question: string
  header: string
  multiSelect: boolean
  options: { label: string; description?: string }[]
}

export type PermissionDecision = 'allowed' | 'always' | 'denied'

export type PermissionScope = 'turn' | 'session' | 'item' | 'workflow' | 'always'

export type SessionEvent =
  | { id: string; at: Iso; type: 'user'; author: Person; text: string; attachments: number; agent?: string }
  | { id: string; at: Iso; type: 'thinking'; seconds: number; steps: ThinkingStep[]; live: boolean }
  | { id: string; at: Iso; type: 'tools'; calls: ToolCall[]; seconds: number; live: boolean; agent?: string }
  | { id: string; at: Iso; type: 'assistant'; text: string; agent?: string }
  | { id: string; at: Iso; type: 'status'; status: 'info' | 'error'; text: string }
  | { id: string; at: Iso; type: 'ask'; questions: AskQuestion[]; answers: string[] | null; agent?: string }
  | { id: string; at: Iso; type: 'permission'; tool: string; detail: string; risk: 'low' | 'medium' | 'high'; logo?: string; rememberable?: boolean; scopes?: PermissionScope[] | null; ttl?: number | null; resolution: 'pending' | PermissionDecision }
  | { id: string; at: Iso; type: 'plan'; text: string; resolution: 'pending' | 'approved' | 'revised'; feedback?: string; agent?: string }
  | { id: string; at: Iso; type: 'artifact'; artifactId: string; title: string; name: string; kind: ArtifactKind | null; agent?: string }

export type ArtifactKind = 'page' | 'markdown' | 'pdf' | 'image' | 'text'

export interface Session {
  id: string
  title: string
  status: SessionStatus
  mode: SessionMode
  model: string
  agents: Agent[]
  events: SessionEvent[]
  work?: SessionWork
  screens?: LiveScreen[]
  suggestion: string | null
}

export interface LiveScreen {
  id: string
  kind: string
}

export interface ScreenFrame {
  data: string
  mime: string
  width: number
  height: number
}

export interface ScreenPointer {
  x: number
  y: number
  count: number
}

export interface ScreenEvent {
  frame?: ScreenFrame
  title?: string
  place?: string
  pointer?: ScreenPointer
  ended?: boolean
}

export interface SessionTask {
  id: string
  subject: string
  status: string
}

export interface BackgroundJob {
  id: string
  command: string
}

export interface SessionWork {
  background: BackgroundJob[]
  stoppable?: boolean
  tasks: SessionTask[]
}

export interface NewMessage {
  text: string
  model: string | null
  effort: Effort
  attachments: string[]
}

export interface SideQuestion {
  text: string
  model?: string | null
}

export interface SideAnswer {
  answer: string
}

export interface Btw {
  text: string
  application: string | null
  model?: string | null
}

export type AskResponse =
  | { kind: 'ask'; answers: string[] }
  | { kind: 'permission'; decision: PermissionDecision; scope?: PermissionScope }
  | { kind: 'plan'; decision: 'approve' | 'revise'; feedback?: string }

export type SignInKind = 'oauth' | 'device' | 'sso' | 'browser' | 'token'

export interface WayOffers {
  capabilities: string[]
  actions: number
}

export interface SignInAlternative {
  key: string
  label: string
  button: string
  site: string
  signIn: SignInKind
  fields: FormField[]
  offers?: WayOffers
}

export interface Provider {
  key: string
  name: string
  group: string
  groupLabel?: string | null
  description: string
  logo: string
  button?: string
  site?: string
  signIn: SignInKind
  fields: FormField[]
  multiple: boolean
  alternatives?: SignInAlternative[]
  offers?: WayOffers
  method?: string
  label?: string
  ai?: boolean
  locals?: boolean
  custom?: boolean
  accountDescription?: string | null
  bindings?: BindingSpec[]
  picks?: PickSpec[]
}

export interface PickTyped {
  pattern: string
  subject: string
}

export interface PickSpec {
  key: string
  capability: string
  label: string
  placeholder: string | null
  empty: string | null
  icon: string | null
  scope: 'application' | 'repository'
  badge: string | null
  becomes: { source: string; label?: string } | 'base'
  typed: PickTyped[]
  excludes: string[]
  searches: boolean
}

export interface PickRow {
  key: string
  title: string
  detail: string
  badge: boolean
  default: boolean
  muted: boolean
}

export interface Connection {
  id: string
  provider: string
  label: string
  account: string
  capabilities: string[]
  status: 'ok' | 'error' | 'blocked'
  reason?: string
  fields?: Record<string, string>
}

export interface Connections {
  providers: Provider[]
  connections: Connection[]
  repositoryKinds?: RepositoryKind[]
  repositoryFields?: RepositoryField[]
}

export type UsageDays = 7 | 30 | 90

export type CostBasis = 'unknown' | 'api' | 'subscription' | 'mixed'

export interface UsageTotals {
  costUsd: number
  unpricedCalls?: number
  basis?: CostBasis
  input: number
  output: number
  cacheRead: number
  cacheWrite: number
  cacheHitRate?: number | null
  calls: number
  sessions: number
}

export interface UsageDay {
  date: string
  costUsd: number
  unpricedCalls?: number
  tokens: number
  calls: number
  byProvider: Record<string, number>
  byModel: Record<string, number>
}

export interface UsageShare {
  costUsd: number
  unpricedCalls?: number
  tokens: number
  calls: number
  cacheHitRate?: number | null
}

export interface UsageRow extends UsageShare {
  id: string
  name: string
}

export interface UsageSubagent extends UsageShare {
  index: number
  kind: string
  summary: string
}

export interface UsageRun extends UsageShare {
  id: string
  title: string | null
  agent: string | null
  item: string | null
  step: string | null
  lead: UsageShare
  subagents: UsageSubagent[]
}

export interface UsageProviderRow extends UsageRow {
  logo: string
}

export interface UsageAccountRow {
  id: string
  provider: string
  account: string
  costUsd: number
  unpricedCalls?: number
  tokens: number
  calls: number
}

export interface Usage {
  days: number
  from: string
  to: string
  totals: UsageTotals
  daily: UsageDay[]
  byProvider: UsageProviderRow[]
  byModel: UsageRow[]
  byAccount: UsageAccountRow[]
  byAgent?: UsageRow[]
  byRun?: UsageRun[]
}

export interface ItemSpent {
  costUsd: number | null
  unpricedCalls?: number
  basis?: CostBasis
  input: number
  output: number
  cacheRead: number
  cacheWrite: number
  calls: number
}

export interface ItemContext {
  used: number
  window: number
  percent: number
}

export interface ItemStepUsage extends ItemSpent {
  step: string
  agent: string
}

export interface ItemAgentUsage extends ItemSpent {
  agent: string
}

export interface ItemUsage {
  spent: ItemSpent
  context: ItemContext | null
  byStep?: ItemStepUsage[]
  byAgent?: ItemAgentUsage[]
}

export interface UsageWindow {
  id: string
  label: string
  usedPercent: number
  resetsAt: string | null
  startsAt: string | null
}

export interface UsageLimitAccount {
  provider: string
  name: string
  logo: string
  account: string
  status: 'ok' | 'unsupported' | 'error'
  error: string | null
  plan: string | null
  windows: UsageWindow[]
}

export interface UsageLimits {
  accounts: UsageLimitAccount[]
}

export interface SignInRelay {
  from: string
  to: string
}

export type SignInStart =
  | { flow: string; kind: 'redirect'; url: string; paste: boolean; returns?: boolean; opened?: boolean; relay?: SignInRelay }
  | { flow: string; kind: 'device'; url: string; code: string; expiresIn: number; interval: number; opened?: boolean }
  | { flow: string; kind: 'token' }

export interface SignInPollRequest {
  flow: string
  code?: string
  choice?: string
}

export type SignInPoll =
  | { state: 'pending' }
  | { state: 'choose'; title: string; choices: { id: string; label: string; detail: string }[] }
  | { state: 'done'; connection: Connection }
  | { state: 'failed'; message: string }

export const EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max'] as const

export type Effort = (typeof EFFORTS)[number]

export interface Model {
  id: string
  name: string
  provider: string
  logo: string
  description?: string
  efforts: Effort[]
}

export interface Models {
  models: Model[]
  default: string | null
}

export type Theme = 'system' | 'light' | 'dark'

export type Language = 'en' | 'es' | 'pt-BR'

export interface OutputStyle {
  key: string
  name: string
  description: string
}

export interface OnboardingState {
  skipped: boolean
}

export interface Branding {
  name: string
  logo: string | null
  favicon: string | null
  editor: string
  theme: Theme
  language: Language
  output_style: string | null
  output_styles: OutputStyle[]
}

export interface BrandingPatch {
  theme?: Theme
  language?: Language
  output_style?: string | null
}

export interface BindingChoice {
  value: string
  label?: string
}

export interface Binding {
  connection: string
  value: string
  label?: string
  more?: BindingChoice[]
  fields?: Record<string, BindingChoice>
  profiles?: Record<string, BindingChoice>[]
}

export type Bindings = Record<string, Binding>

export interface RepositoryKind {
  key: string
  label: string
}

export type RepositoryFieldType = 'lines' | 'text' | 'subfolder' | 'remote'

export interface RepositoryFound {
  kind: string | null
  fields: Record<string, string | string[]>
  variables: string[]
}

export interface RepositoryField {
  key: string
  type: RepositoryFieldType | (string & {})
  label: string
  placeholder?: string
  icon?: string
  brief?: string
  describe?: string
  within?: string
  suggests?: string
  action?: string
  row?: { value: string; name?: string; url: string }
}

export type BindingScope = 'application' | 'repository'

export interface BindingSpec {
  capability: string
  scope: BindingScope
  label: string
  multiple?: boolean
  fields?: BindingFieldSpec[]
  each?: BindingEach
  section?: string
  order?: number
  suggests?: boolean
  summary?: BindingSummary
}

export interface BindingSummary {
  parts: string[]
  separator: string
}

export interface BindingFieldSpec {
  key: string
  label: string
  required?: boolean
  skippable?: boolean
}

export interface BindingEach {
  key: string
  label: string
  fields: BindingFieldSpec[]
}

export interface BindingOption {
  value: string
  label: string
  detail?: string | null
}

export interface ApplicationRepository {
  id: string
  directory: string
  kind?: string
  bindings?: Bindings
  readOnly?: boolean
  [field: string]: unknown
}

export interface OwnGroup {
  id: string
  name: string
  logo?: string | null
  manages?: boolean
  personal?: boolean
}

export interface Application {
  id: string
  inGroup?: string | null
  owner?: string
  name: string
  bindings?: Bindings
  repositories: ApplicationRepository[]
  env?: Record<string, string>
  revision?: string
}

export type ApplicationDraft = Omit<Application, 'id'> & { id?: string }

export interface DirEntry {
  name: string
  path: string
  repo: boolean
}

export interface DirListing {
  path: string
  parent: string | null
  home: string
  repo: boolean
  remote: { url: string | null; ref: string | null }
  entries: DirEntry[]
}

export type LiveEvent =
  | { type: 'item'; item: Item }
  | { type: 'item.removed'; id: string }
  | { type: 'session'; session: string; event: SessionEvent }
  | { type: 'session.event.removed'; session: string; id: string }
  | { type: 'session.status'; session: string; status: SessionStatus }
  | { type: 'session.suggestion'; session: string; suggestion: string | null }
  | { type: 'session.screens'; session: string; screens: LiveScreen[] }
  | { type: 'session.work'; session: string; work: SessionWork }
  | { type: 'connections' }
  | { type: 'branding'; branding: Branding }
  | { type: 'conversation'; conversation: Conversation }
  | { type: 'conversation.message'; message: ConversationMessage }
  | { type: 'resync' }

export type LibraryOrigin = 'shipped' | 'edited' | 'own'

export type LibraryLanguage = 'markdown' | 'typescript' | 'javascript' | 'json'

export type LibraryValue = string | boolean | string[]

export interface LibraryField {
  key: string
  label: string
  kind: 'text' | 'area' | 'chips' | 'select' | 'switch' | 'color' | 'icon'
  value: LibraryValue
  options?: LibraryOption[]
  from?: string
  more?: boolean
  required?: boolean
  max?: number
  pattern?: string
  hint?: string
  readOnly?: boolean
  empty?: string
  mentions?: boolean
  copies?: boolean
  tint?: string
  creates?: { section: string; label: string }
}

export type LibraryOption = string | { value: string; label: string }

export interface LibraryTool {
  value: string
  label: string
  group: string
}

export interface LibraryHintValue {
  value: string
  info?: string
  example?: string
  more?: LibraryHintField
}

export interface LibraryHintField {
  name: string
  type?: string
  info?: string
  example?: string
  values?: LibraryHintValue[]
  fields?: LibraryHintField[]
}

export interface LibraryHint extends LibraryHintField {
  from?: string
  within?: string
}

export interface LibraryCard {
  path: string
  title: string
  description: string | null
  avatar: { shape?: string; color?: string } | null
  origin: LibraryOrigin
  files: string[]
}

export interface LibrarySection {
  key: string
  label: string
  hint: string
  icon: string
  creatable: boolean
  items: LibraryCard[]
}

export interface Library {
  editable: boolean
  sections: LibrarySection[]
}

export interface LibraryItem {
  path: string
  item: string
  section: string
  title: string
  avatar: LibraryCard['avatar']
  origin: LibraryOrigin
  source: string
  files: string[]
  mode: 'form' | 'code'
  language: LibraryLanguage
  fields: LibraryField[] | null
  body: { label: string; text: string; language: LibraryLanguage; maxLines?: number } | null
  assist: { ideas: string[] } | null
  outline: LibraryStep[] | null
  triggers?: LibraryTrigger[]
  actions?: LibraryAction[] | null
  editable: boolean
  revision?: number | null
}

export interface LibraryAction {
  key: string
  label: string
  hint?: string
}

export interface LibraryTrigger {
  name: string
  line: number | null
  title?: string
  cron?: string
  zone?: string
  from?: string
  until?: string
  businessDays?: boolean
}

export interface LibraryStep {
  line: number
  name: string
  agent: string | null
  notes: string[]
}

export interface LibraryOutline {
  steps: LibraryStep[]
  triggers: LibraryTrigger[]
}

export interface ConnectorEvent {
  name: string
  label: string
  capability: string
  source?: string
  aliases?: string[]
  schema: { properties?: Record<string, unknown> }
  filters: string[]
  cadence: 'poll' | 'push'
  backfill: string
}

export interface EventCatalog {
  connectors: { connector: string; name: string; events: ConnectorEvent[] }[]
  platform: { name: string; namespace: string }[]
}

export interface LibraryDraft {
  values: Record<string, LibraryValue>
  body: string | null
  source: string
}

export interface LibraryTurn {
  role: 'user' | 'assistant'
  text: string
}

export interface LibraryAssist {
  reply: string
  values: Record<string, LibraryValue>
  body: string | null
  source: string | null
}

export interface LibraryAsk {
  model?: string | null
  effort?: Effort
  attachments?: string[]
  sources?: NewSource[]
  items?: string[]
  signal?: AbortSignal
  onReply?: (text: string) => void
}

export type LibraryChange = { source: string } | { values: Record<string, LibraryValue>; body: string | null }

export interface Contact {
  id: string
  kind: string
  name: string
  about: string | null
  avatar: AvatarLook | { kind: 'icon'; icon: string; color: string } | null
  agent: boolean
  you?: boolean
}

export interface Member {
  contact: Contact
}

export interface TalkRow {
  label: string
  value: string
}

export interface TurnBlock {
  type: 'turn'
  events: SessionEvent[]
  agents: Agent[]
  live: boolean
}

export type TalkBlock =
  | { type: 'text'; text: string }
  | TurnBlock
  | { type: 'card'; title: string | null; rows: TalkRow[]; total?: TalkRow }
  | { type: 'choice'; question: string; options: { value: string; label: string }[]; answer: string | null }
  | { type: 'notice'; text: string; icon?: string }
  | { type: 'item'; item: string; title: string }

export interface ConversationMessage {
  id: string
  conversation: string
  author: string
  at: Iso
  blocks: TalkBlock[]
}

export interface Conversation {
  id: string
  inGroup?: string | null
  title: string
  origin: OriginRef | null
  members: Member[]
  task: string | null
  items: string[]
  session: string | null
  says: boolean
  last: ConversationMessage | null
  unread: number
  muted: boolean
  pinned: boolean
  archived: boolean
  updatedAt: Iso
}

export interface InboxSection {
  key: string
  label: string
  glyph: string
  conversations: string[]
}

export interface Inbox {
  conversations: Conversation[]
  sections: InboxSection[]
}

export interface Thread {
  conversation: Conversation
  messages: ConversationMessage[]
}

export interface ContactSection {
  key: string
  label: string
  contacts: Contact[]
}

export type TalkMessage = NewMessage

export interface NewConversation {
  agent: string | null
  first: NewItem
}

export interface ConversationPatch {
  title?: string
  muted?: boolean
  pinned?: boolean
  archived?: boolean
}

export interface TalkAnswer {
  message: string
  value: string
}

export interface TurnAnswer {
  message: string
  event: string
  response: AskResponse
}

export interface ConversationsApi {
  inbox(): Promise<Inbox>
  thread(conversation: string): Promise<Thread>
  contacts(): Promise<ContactSection[]>
  startConversation(wanted: NewConversation): Promise<Conversation>
  changeConversation(conversation: string, patch: ConversationPatch): Promise<Conversation>
  say(conversation: string, message: TalkMessage): Promise<ConversationMessage>
  answerMessage(conversation: string, answer: TalkAnswer): Promise<ConversationMessage>
  respondTurn(conversation: string, answer: TurnAnswer): Promise<ConversationMessage>
  stopReply(conversation: string): Promise<void>
  readConversation(conversation: string): Promise<void>
}

export interface Api extends SettingsApi, ConversationsApi {
  items(): Promise<Item[]>
  createItem(input: NewItem): Promise<Item>
  rerun(item: string, step: string | null): Promise<void>
  cancel(item: string): Promise<void>
  kill(item: string): Promise<void>
  baseBranches(item: string, repository: string): Promise<BaseBranches>
  chooseBase(item: string, choice: BaseChoice): Promise<void>
  openFolders(item: string): Promise<void>
  archive(item: string): Promise<void>
  unarchive(item: string): Promise<void>
  step(item: string, step: string, attempt: number | null): Promise<StepView>
  input(item: string, step: string, input: HumanInput): Promise<void>
  itemUsage(item: string): Promise<ItemUsage>
  groupingWorkflow(application?: string | null): Promise<GroupingWorkflow>
  uiModules(): Promise<UiModule[]>
  call<A extends string>(connection: string, action: A, args: CallArgs<A>): Promise<CallResult<A>>
  session(id: string): Promise<Session>
  send(session: string, message: NewMessage): Promise<void>
  side(session: string, question: SideQuestion): Promise<SideAnswer>
  btw(question: Btw): Promise<Item>
  respond(session: string, event: string, response: AskResponse): Promise<void>
  stop(session: string): Promise<void>
  stopJob(session: string, job: string): Promise<void>
  openFile(session: string, file: FileRef): Promise<void>
  connections(): Promise<Connections>
  startSignIn(provider: string, fields: Record<string, string>, method?: string, connection?: string): Promise<SignInStart>
  pollSignIn(request: SignInPollRequest): Promise<SignInPoll>
  disconnect(connection: string): Promise<void>
  models(): Promise<Models>
  usage(days: UsageDays): Promise<Usage>
  usageLimits(): Promise<UsageLimits>
  branding(): Promise<Branding>
  saveBranding(patch: BrandingPatch): Promise<Branding>
  onboarding(): Promise<OnboardingState>
  saveOnboarding(state: OnboardingState): Promise<OnboardingState>
  ownGroups(): Promise<OwnGroup[]>
  applications(): Promise<Application[]>
  createApplication(application: ApplicationDraft): Promise<Application>
  saveApplication(application: Application): Promise<Application>
  deleteApplication(id: string): Promise<void>
  dirs(path: string | null): Promise<DirListing>
  discoverRepository(directory: string): Promise<RepositoryFound>
  library(): Promise<Library>
  libraryItem(path: string): Promise<LibraryItem>
  saveLibraryItem(path: string, change: LibraryChange, revision?: number | null): Promise<LibraryItem>
  createLibraryItem(section: string, name: string): Promise<LibraryItem>
  restoreLibraryItem(path: string, revision?: number | null): Promise<void>
  createLibraryFile(item: string, name: string): Promise<LibraryItem>
  outlineLibrary(path: string, source: string): Promise<LibraryOutline>
  libraryTools(): Promise<LibraryTool[]>
  libraryHints(path: string, source: string): Promise<LibraryHint[]>
  events(): Promise<EventCatalog>
  actLibrary(path: string, action: string, revision?: number | null): Promise<LibraryItem>
  assistLibrary(path: string, draft: LibraryDraft, messages: LibraryTurn[], ask?: LibraryAsk): Promise<LibraryAssist>
  upload(file: File): Promise<{ id: string; name: string; size: number }>
  watchScreen(session: string, screen: string, onEvent: (event: ScreenEvent) => void): () => void
  focusScreen(session: string, screen: string): Promise<void>
  live(onEvent: (event: LiveEvent) => void, onState: (connected: boolean) => void): () => void
}

export interface Grouping {
  link: string
  unlink: string
}

export interface UiModuleRef {
  id: string
  url: string
}

export interface UiModule {
  id: string
  load: () => Promise<unknown>
}

export interface GroupingWorkflow {
  workflow: string | null
  commands: Grouping | null
}

export type FileRef = { path: string; line: number | null; column: number | null }


export const ROUTES = {
  inbox: '/api/conversations',
  conversation: (id: string) => `/api/conversations/${encodeURIComponent(id)}`,
  say: (id: string) => `/api/conversations/${encodeURIComponent(id)}/messages`,
  answerMessage: (id: string) => `/api/conversations/${encodeURIComponent(id)}/answer`,
  respondTurn: (id: string) => `/api/conversations/${encodeURIComponent(id)}/respond`,
  stopReply: (id: string) => `/api/conversations/${encodeURIComponent(id)}/stop`,
  readConversation: (id: string) => `/api/conversations/${encodeURIComponent(id)}/read`,
  contacts: '/api/contacts',
  items: '/api/items',
  rerun: (id: string) => `/api/items/${encodeURIComponent(id)}/rerun`,
  kill: (id: string) => `/api/items/${encodeURIComponent(id)}/kill`,
  cancel: (id: string) => `/api/items/${encodeURIComponent(id)}/cancel`,
  baseBranches: (id: string, repository: string) => `/api/items/${encodeURIComponent(id)}/branches?repository=${encodeURIComponent(repository)}`,
  chooseBase: (id: string) => `/api/items/${encodeURIComponent(id)}/base`,
  openFolders: (id: string) => `/api/items/${encodeURIComponent(id)}/open`,
  archive: (id: string) => `/api/items/${encodeURIComponent(id)}/archive`,
  itemUsage: (id: string) => `/api/items/${encodeURIComponent(id)}/usage`,
  uiModules: '/api/ui/modules',
  groupingWorkflow: (application?: string | null) => (application ? `/api/workflows/grouping?application=${encodeURIComponent(application)}` : '/api/workflows/grouping'),
  step: (id: string, step: string) => `/api/items/${encodeURIComponent(id)}/steps/${encodeURIComponent(step)}`,
  input: (id: string, step: string) => `/api/items/${encodeURIComponent(id)}/steps/${encodeURIComponent(step)}/input`,
  call: (connection: string) => `/api/connections/${encodeURIComponent(connection)}/call`,
  session: (id: string) => `/api/sessions/${encodeURIComponent(id)}`,
  messages: (id: string) => `/api/sessions/${encodeURIComponent(id)}/messages`,
  side: (id: string) => `/api/sessions/${encodeURIComponent(id)}/side`,
  btw: '/api/btw',
  respond: (id: string) => `/api/sessions/${encodeURIComponent(id)}/respond`,
  stop: (id: string) => `/api/sessions/${encodeURIComponent(id)}/stop`,
  stopJob: (id: string, job: string) => `/api/sessions/${encodeURIComponent(id)}/jobs/${encodeURIComponent(job)}/stop`,
  openFile: (id: string) => `/api/sessions/${encodeURIComponent(id)}/open`,
  connections: '/api/connections',
  connection: (id: string) => `/api/connections/${encodeURIComponent(id)}`,
  start: (provider: string) => `/api/connections/${encodeURIComponent(provider)}/start`,
  poll: '/api/connections/device/poll',
  models: '/api/models',
  usage: (days: number) => `/api/usage?days=${days}`,
  usageLimits: '/api/usage/limits',
  branding: '/api/branding',
  onboarding: '/api/onboarding',
  ownGroups: '/api/me/groups',
  applications: '/api/applications',
  application: (id: string) => `/api/applications/${encodeURIComponent(id)}`,
  discoverRepository: '/api/repositories/discover',
  dirs: (path: string | null) => (path ? `/api/fs/dirs?path=${encodeURIComponent(path)}` : '/api/fs/dirs'),
  library: '/api/library',
  libraryAssist: '/api/library/assist',
  libraryOutline: '/api/library/outline',
  libraryTools: '/api/library/tools',
  libraryHints: '/api/library/hints',
  events: '/api/events',
  libraryAct: '/api/library/act',
  libraryItem: (path: string | null, revision?: number | null) => (path ? `/api/library/item?path=${encodeURIComponent(path)}${typeof revision === 'number' ? `&revision=${revision}` : ''}` : '/api/library/item'),
  attachments: '/api/attachments',
  attachment: (id: string) => `/api/attachments/${encodeURIComponent(id)}`,
  artifactContent: (id: string, download = false) => `/api/artifacts/${encodeURIComponent(id)}/content${download ? '?download=1' : ''}`,
  screen: (id: string, screen: string) => `/api/sessions/${encodeURIComponent(id)}/screens/${encodeURIComponent(screen)}`,
  focusScreen: (id: string, screen: string) => `/api/sessions/${encodeURIComponent(id)}/screens/${encodeURIComponent(screen)}/focus`,
  live: '/api/live',
} as const

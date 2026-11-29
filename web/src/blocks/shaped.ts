import type { ActionButton, Block, BlockType, ChangeTaskView, Command, DetailRow, Finding, FormField, Iso, MergeMethod, QualityReport, StageView, TaskKindView, TaskOwner, TestCaseView, ToolCall } from '@/api/contract'

export const MERGE_ACTION = 'merge'
export const TRIAGE_ACTION = 'findings.triage'

export type Shaped =
  | { type: 'chat'; session: string; composer: boolean; title?: string }
  | { type: 'issue'; connection: string; key: string; comment: boolean }
  | { type: 'change'; connection: string; change: string }
  | { type: 'review'; connection: string; change: string; editable: boolean; session: string | null }
  | { type: 'pipeline'; connection: string; run: string; gate: { approve: string; reject: string } | null }
  | { type: 'merge'; connection: string; change: string; ready: boolean; methods: MergeMethod[]; action: string; checks: DetailRow[]; result: DetailRow[] | null }
  | { type: 'markdown'; text: string; muted?: boolean }
  | { type: 'cases'; cases: TestCaseView[]; session: string | null; editable: boolean; approve: string | null; changes: string | null }
  | { type: 'logs'; commands: Command[] }
  | { type: 'calls'; calls: ToolCall[] }
  | { type: 'form'; title?: string; fields: FormField[]; submit: { action: string; label: string } }
  | { type: 'actions'; buttons: ActionButton[] }
  | { type: 'findings'; connection: string; project: string; scannedAt: Iso | null; url: string | null; triage: string | null; findings: Finding[] }
  | { type: 'quality'; connection: string; project: string; branch: string; analyzedAt: Iso | null; url: string | null; report: QualityReport }
  | { type: 'stages'; stages: StageView[]; live: boolean }
  | { type: 'tasks'; tasks: ChangeTaskView[]; kinds: TaskKindView[]; locked: boolean; environment: string | null; owners: TaskOwner[] }

export type ShapedOf<T extends BlockType> = Extract<Shaped, { type: T }>

type Raw = Record<string, unknown>

const text = (v: unknown): string => (typeof v === 'string' ? v : typeof v === 'number' ? String(v) : '')
const optional = (v: unknown): string | null => (typeof v === 'string' && v.trim() !== '' ? v : null)
const list = <T>(v: unknown): T[] => (Array.isArray(v) ? (v as T[]) : [])
const clauses = (v: unknown): string[] => list<unknown>(v).map(text).filter((line) => line.trim() !== '')

export function shapedCase(raw: unknown): TestCaseView {
  const c = (raw && typeof raw === 'object' ? raw : {}) as Raw
  return {
    title: text(c.title),
    kind: c.kind === 'ui' ? 'ui' : 'api',
    objective: optional(c.objective),
    ref: optional(c.ref),
    url: optional(c.url),
    given: clauses(c.given),
    when: clauses(c.when),
    then: clauses(c.then),
  }
}

function changed(b: Raw): { connection: string; change: string } {
  return { connection: text(b.connection), change: text(b.change ?? b.pr) }
}

const DEV: Partial<Record<BlockType, (b: Raw, waiting: boolean) => Shaped>> = {
  issue: (b) => ({ type: 'issue', connection: text(b.connection), key: text(b.key ?? b.ref), comment: b.comment !== false }),
  change: (b) => ({ type: 'change', ...changed(b) }),
  review: (b, waiting) => ({ type: 'review', ...changed(b), editable: waiting, session: optional(b.session) }),
  pipeline: (b) => ({ type: 'pipeline', connection: text(b.connection), run: text(b.run), gate: (b.gate as ShapedOf<'pipeline'>['gate']) ?? null }),
  merge: (b, waiting) => ({
    type: 'merge',
    ...changed(b),
    ready: waiting,
    methods: list<MergeMethod>(b.methods),
    action: optional(b.action) ?? MERGE_ACTION,
    checks: list<DetailRow>(b.checks),
    result: Array.isArray(b.result) ? (b.result as DetailRow[]) : null,
  }),
  cases: (b, waiting) => {
    const approve = optional(b.approve)
    return { type: 'cases', cases: list<unknown>(b.cases).map(shapedCase), session: optional(b.session), editable: waiting && approve !== null, approve, changes: optional(b.changes) }
  },
  findings: (b, waiting) => ({
    type: 'findings',
    connection: text(b.connection),
    project: text(b.project),
    scannedAt: optional(b.scannedAt),
    url: optional(b.url),
    triage: typeof b.triage === 'string' ? b.triage : waiting && b.triage === true ? TRIAGE_ACTION : null,
    findings: list<Finding>(b.findings),
  }),
  quality: (b) => ({ type: 'quality', connection: text(b.connection), project: text(b.project), branch: text(b.branch), analyzedAt: optional(b.analyzedAt), url: optional(b.url), report: b.report as QualityReport }),
  stages: (b, waiting) => ({ type: 'stages', stages: list<StageView>(b.stages), live: typeof b.live === 'boolean' ? b.live : waiting }),
  tasks: (b, waiting) => ({
    type: 'tasks',
    tasks: list<ChangeTaskView>(b.tasks),
    kinds: list<TaskKindView>(b.kinds),
    locked: !waiting || b.locked === true,
    environment: optional(b.environment),
    owners: list<TaskOwner>(b.owners),
  }),
}

export function shaped(block: Block): Shaped {
  const raw = block as unknown as Raw
  const make = DEV[block.type]
  const waiting = typeof raw.waiting === 'boolean' ? raw.waiting : raw.editable === true || raw.ready === true || raw.live === true || raw.locked === false
  return make ? make(raw, waiting) : (block as Shaped)
}

import type { AuditFacets, AuditPage, AuditQuery, AuditRecord, AuditVerified } from '../settingsContract'

const GENESIS = '0'.repeat(64)
const MINUTE = 60_000

interface Seed {
  actor: string | null
  subject: string | null
  application?: string
  action: string
  policy: string | null
  outcome: string | null
  detail: Record<string, unknown>
}

const SEEDS: Seed[] = [
  { actor: null, subject: 'ana.souza', action: 'auth.signed_in', policy: null, outcome: 'success', detail: { level: 'info' } },
  { actor: 'dev', subject: 'ana.souza', application: 'Checkout', action: 'agent.run.start', policy: 'acceptEdits', outcome: null, detail: { level: 'info', 'gen_ai.request.model': 'modelo-b', 'vcs.ref.head.name': 'pix-parcelado' } },
  { actor: 'dev', subject: 'ana.souza', action: 'tool.call', policy: null, outcome: 'success', detail: { level: 'info', 'gen_ai.tool.name': 'Bash', duration_ms: 4120 } },
  { actor: 'dev', subject: 'ana.souza', action: 'file.edit', policy: null, outcome: null, detail: { level: 'info', 'file.path': 'src/checkout/pix.ts', 'lines.added': 42, 'lines.removed': 7 } },
  { actor: 'dev', subject: 'ana.souza', action: 'policy.blocked', policy: 'floor', outcome: 'denied', detail: { level: 'warn', tool: 'Bash', surface: 'agent', reason: 'This command is never allowed.' } },
  { actor: 'dev', subject: 'ana.souza', action: 'budget.overrun', policy: 'ask', outcome: 'allowed', detail: { level: 'info', item: 'i-7f21', step: 'implement', scope: 'run', went: true } },
  { actor: 'review', subject: 'davi.lima', action: 'agent.run.start', policy: 'plan', outcome: null, detail: { level: 'info', 'gen_ai.request.model': 'modelo-a' } },
  { actor: 'review', subject: 'davi.lima', action: 'agent.fallback.decision', policy: null, outcome: null, detail: { level: 'warn', 'model.from': 'modelo-a', 'model.to': 'modelo-b', 'error.kind': 'overloaded' } },
  { actor: 'review', subject: 'davi.lima', action: 'tool.denied', policy: null, outcome: 'denied', detail: { level: 'warn', 'gen_ai.tool.name': 'Write', 'error.message': 'review only reads the repository.' } },
  { actor: 'security', subject: 'carla.dias', action: 'tool.call', policy: null, outcome: 'failure', detail: { level: 'warn', 'gen_ai.tool.name': 'scan', duration_ms: 30211, 'error.message': 'token [redacted] expired' } },
  { actor: 'security', subject: 'carla.dias', action: 'agent.run.end', policy: null, outcome: 'success', detail: { level: 'info', duration_ms: 182000, 'cost.usd': 0.41 } },
  { actor: null, subject: 'carla.dias', action: 'item.killed', policy: null, outcome: null, detail: { level: 'info', item: 'i-80c3', reason: 'Parado por Carla.' } },
]

function hex(text: string): string {
  let out = ''
  let seed = 2166136261
  for (let round = 0; out.length < 64; round++) {
    for (const char of `${text}:${round}`) seed = Math.imul(seed ^ char.charCodeAt(0), 16777619) >>> 0
    out += seed.toString(16).padStart(8, '0')
  }
  return out.slice(0, 64)
}

function built(now: number): AuditRecord[] {
  const records: AuditRecord[] = []
  let prev = GENESIS
  for (let seq = 1; seq <= 96; seq++) {
    const seed = SEEDS[(seq * 7) % SEEDS.length] ?? SEEDS[0]!
    const at = now - (97 - seq) * 47 * MINUTE
    const hash = hex(`${prev}|${seq}|${seed.action}`)
    records.push({ seq, at, ...seed, prev, hash })
    prev = hash
  }
  return records
}

let trail: AuditRecord[] | null = null

function all(): AuditRecord[] {
  trail ??= built(Date.now())
  return trail
}

function matches(record: AuditRecord, query: AuditQuery): boolean {
  if (query.agent && record.actor !== query.agent) return false
  if (query.person && record.subject !== query.person) return false
  if (query.action && record.action !== query.action) return false
  if (query.from !== undefined && record.at < query.from) return false
  return !(query.to !== undefined && record.at >= query.to)
}

export function auditPage(query: AuditQuery): AuditPage {
  const limit = Math.min(Math.max(query.limit ?? 50, 1), 500)
  const newest = all().filter((record) => matches(record, query) && (query.before === undefined || record.seq < query.before)).reverse()
  const records = newest.slice(0, limit)
  return { records, next: records.length === limit ? (records[records.length - 1]?.seq ?? null) : null }
}

export function auditFacets(): AuditFacets {
  const distinct = (pick: (record: AuditRecord) => string | null) => [...new Set(all().map(pick).filter((value): value is string => !!value))].sort()
  return { actors: distinct((r) => r.actor), subjects: distinct((r) => r.subject), actions: distinct((r) => r.action) }
}

export function auditVerify(): AuditVerified {
  const records = all()
  return { checked: records.length, first: records[0]?.seq ?? null, last: records[records.length - 1]?.seq ?? null, broken: null }
}

export function auditExport(query: AuditQuery): string {
  return all().filter((record) => matches(record, query)).map((record) => `${JSON.stringify(record)}\n`).join('')
}

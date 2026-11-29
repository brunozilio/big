import type { Model } from '@/api/contract'
import type { AiAccount, AiRouting, AiRule, AiSubject } from '@/api/settingsContract'
import type { T } from '@/i18n'

export const ALL_ROLES = '*'
export const DEFAULT_MODEL = '*'
export const DEFAULT_CAP = 90

export function subjectKey(subject: AiSubject): string {
  return subject.kind === 'org' ? 'org' : `${subject.kind}:${subject.id ?? ''}`
}

export function subjectOf(key: string): AiSubject {
  if (key === 'org') return { kind: 'org' }
  const [kind, ...rest] = key.split(':')
  return { kind: kind === 'team' ? 'team' : 'person', id: rest.join(':') }
}

export function toggleSubject(subjects: AiSubject[], key: string): AiSubject[] {
  return subjects.some((s) => subjectKey(s) === key) ? subjects.filter((s) => subjectKey(s) !== key) : [...subjects, subjectOf(key)]
}

export function moved<T>(list: readonly T[], from: number, to: number): T[] {
  if (from === to || from < 0 || to < 0 || from >= list.length || to >= list.length) return [...list]
  const next = [...list]
  const [item] = next.splice(from, 1)
  next.splice(to, 0, item)
  return next
}

let made = 0

export function blankRule(name: string): AiRule {
  made += 1
  return { id: `rule-${Date.now().toString(36)}-${made}`, name, subjects: [], role: null, accounts: [], model: null, spread: 'order', usageCap: DEFAULT_CAP, fallsBack: true }
}

export function modelsFor(rule: AiRule, accounts: AiAccount[], models: Model[]): Model[] {
  const providers = new Set(rule.accounts.map((ref) => accounts.find((a) => a.ref === ref)?.provider).filter((p): p is string => !!p))
  return models.filter((m) => providers.has(m.provider))
}

export function capApplies(rule: AiRule, accounts: AiAccount[]): boolean {
  return rule.accounts.some((ref) => accounts.find((a) => a.ref === ref)?.way === 'subscription')
}

export function cappedPercent(raw: string): number {
  const n = Math.round(Number(raw))
  if (!Number.isFinite(n)) return DEFAULT_CAP
  return Math.min(100, Math.max(1, n))
}

export function accountName(ref: string, routing: AiRouting): string {
  const account = routing.accounts.find((a) => a.ref === ref)
  return account ? `${account.providerName} · ${account.label}` : ref
}

export function roleName(role: string | null, routing: AiRouting, t: T): string {
  if (role === null) return t('routing.allRoles')
  return routing.roles.find((r) => r.key === role)?.label ?? role
}

export function subjectName(key: string, routing: AiRouting, t: T): string {
  if (key === 'org') return t('routing.organization')
  const [kind, ...rest] = key.split(':')
  const id = rest.join(':')
  const found = kind === 'team' ? routing.subjects.teams.find((x) => x.id === id) : routing.subjects.people.find((x) => x.id === id)
  return found?.name ?? id
}

import type { Model } from '@/api/contract'
import type { AiAccount, AiCondition, AiPool, AiRouting, AiRoutingChange, AiRule } from '@/api/settingsContract'
import type { T } from '@/i18n'

export const DEFAULT_MODEL = '*'
export const POOL = 'pool:'

export interface Draft {
  rules: AiRule[]
  pools: AiPool[]
  caps: Record<string, number | null>
}

export function draftOf(routing: AiRouting): Draft {
  return { rules: routing.rules, pools: routing.pools, caps: Object.fromEntries(routing.accounts.map((a) => [a.ref, a.usageCap])) }
}

export function capOf(draft: Draft, account: AiAccount): number | null {
  return account.ref in draft.caps ? (draft.caps[account.ref] ?? null) : account.usageCap
}

export function isDirty(draft: Draft, routing: AiRouting): boolean {
  if (JSON.stringify(draft.rules) !== JSON.stringify(routing.rules)) return true
  if (JSON.stringify(draft.pools) !== JSON.stringify(routing.pools)) return true
  return routing.accounts.some((a) => capOf(draft, a) !== a.usageCap)
}

export function changeOf(draft: Draft, routing: AiRouting): AiRoutingChange {
  return {
    rules: draft.rules.map((rule) => ({ ...rule, when: rule.when.filter((c) => c.values.length > 0) })),
    pools: draft.pools,
    accounts: routing.accounts.map((a) => ({ ref: a.ref, usageCap: capOf(draft, a) })),
  }
}

export function moved<T>(list: readonly T[], from: number, to: number): T[] {
  if (from === to || from < 0 || to < 0 || from >= list.length || to >= list.length) return [...list]
  const next = [...list]
  const [item] = next.splice(from, 1)
  next.splice(to, 0, item)
  return next
}

let made = 0

export function freshId(prefix: string): string {
  made += 1
  return `${prefix}-${Date.now().toString(36)}-${made}`
}

export function blankRule(): AiRule {
  return { id: freshId('rule'), name: '', when: [], use: [], model: null, spread: 'order' }
}

export function blankPool(name: string): AiPool {
  return { id: freshId('pool'), name, accounts: [] }
}

export function parsedCap(raw: string): number | null {
  if (raw.trim() === '') return null
  const n = Math.round(Number(raw))
  if (!Number.isFinite(n)) return null
  return Math.min(100, Math.max(1, n))
}

export function accountName(account: AiAccount): string {
  return `${account.providerName} · ${account.label}`
}

export function refName(ref: string, routing: AiRouting, pools: AiPool[], t: T): string {
  if (ref.startsWith(POOL)) {
    const pool = pools.find((p) => `${POOL}${p.id}` === ref)
    return pool ? pool.name.trim() || t('routing.unnamed') : t('routing.gone')
  }
  const account = routing.accounts.find((a) => a.ref === ref)
  return account ? accountName(account) : t('routing.gone')
}

export function accountsUsed(use: string[], pools: AiPool[]): string[] {
  return use.flatMap((ref) => (ref.startsWith(POOL) ? (pools.find((p) => `${POOL}${p.id}` === ref)?.accounts ?? []) : [ref]))
}

export function modelsFor(use: string[], pools: AiPool[], accounts: AiAccount[], models: Model[]): Model[] {
  const providers = new Set(accountsUsed(use, pools).map((ref) => accounts.find((a) => a.ref === ref)?.provider).filter((p): p is string => !!p))
  return models.filter((m) => providers.has(m.provider))
}

export function conditionText(condition: AiCondition, routing: AiRouting): string {
  const field = routing.fields.find((f) => f.key === condition.field)
  const values = condition.values.map((id) => field?.values.find((v) => v.id === id)?.label ?? id)
  return `${field?.label ?? condition.field}: ${values.join(', ')}`
}

export function whenText(rule: AiRule, routing: AiRouting, t: T): string {
  const used = rule.when.filter((c) => c.values.length > 0)
  return used.length === 0 ? t('routing.always') : used.map((c) => conditionText(c, routing)).join(' · ')
}

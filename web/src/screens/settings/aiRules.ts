import type { AiAccount, AiChoice, AiCondition, AiField, AiPool, AiRouting, AiRoutingChange, AiRule, AiUse } from '@/api/settingsContract'
import type { T } from '@/i18n'

export const DEFAULT_MODEL = '*'
export const BUSIEST = '*'

export interface Setting {
  usageCap: number | null
  window: string | null
}

export interface Draft {
  rules: AiRule[]
  pools: AiPool[]
  settings: Record<string, Setting>
}

export function draftOf(routing: AiRouting): Draft {
  return { rules: routing.rules, pools: routing.pools, settings: Object.fromEntries(routing.accounts.map((a) => [a.id, { usageCap: a.usageCap, window: a.window }])) }
}

export function settingOf(draft: Draft, account: AiAccount): Setting {
  return draft.settings[account.id] ?? { usageCap: account.usageCap, window: account.window }
}

export function isDirty(draft: Draft, routing: AiRouting): boolean {
  if (JSON.stringify(draft.rules) !== JSON.stringify(routing.rules)) return true
  if (JSON.stringify(draft.pools) !== JSON.stringify(routing.pools)) return true
  return routing.accounts.some((a) => {
    const setting = settingOf(draft, a)
    return setting.usageCap !== a.usageCap || setting.window !== a.window
  })
}

export function changeOf(draft: Draft, routing: AiRouting): AiRoutingChange {
  return {
    rules: draft.rules.map((rule) => ({ ...rule, when: rule.when.filter((c) => c.values.length > 0) })),
    pools: draft.pools,
    accounts: routing.accounts.map((a) => ({ id: a.id, ...settingOf(draft, a) })),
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

export function blankRule(routing: AiRouting): AiRule {
  return { id: freshId('rule'), name: '', when: [], use: [], model: null, spread: routing.spreads[0]?.key ?? '' }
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

export function usageOf(account: AiAccount, window: string | null): number | null {
  if (account.windows.length === 0) return account.usage
  const chosen = window === null ? undefined : account.windows.find((w) => w.id === window)
  return chosen?.usage ?? Math.max(...account.windows.map((w) => w.usage))
}

export function useKey(use: AiUse): string {
  return JSON.stringify(use)
}

export function useOf(key: string): AiUse {
  return JSON.parse(key) as AiUse
}

export function accountUse(id: string): AiUse {
  return { account: id }
}

export function accountName(account: AiAccount): string {
  return `${account.providerName} · ${account.label}`
}

export function refName(use: AiUse, routing: AiRouting, pools: AiPool[], t: T): string {
  if ('pool' in use) {
    const pool = pools.find((p) => p.id === use.pool)
    return pool ? pool.name.trim() || t('routing.unnamed') : t('routing.gone')
  }
  const account = routing.accounts.find((a) => a.id === use.account)
  return account ? accountName(account) : t('routing.gone')
}

export function accountsUsed(use: AiUse[], pools: AiPool[]): string[] {
  return use.flatMap((entry) => ('pool' in entry ? (pools.find((p) => p.id === entry.pool)?.accounts ?? []) : [entry.account]))
}

export function modelsFor(use: AiUse[], pools: AiPool[], accounts: AiAccount[]): AiChoice[] {
  const seen = new Map<string, AiChoice>()
  for (const id of accountsUsed(use, pools)) {
    for (const model of accounts.find((a) => a.id === id)?.models ?? []) if (!seen.has(model.id)) seen.set(model.id, model)
  }
  return [...seen.values()]
}

export function spreadLabel(rule: AiRule, routing: AiRouting, t: T): string {
  return routing.spreads.find((s) => s.key === rule.spread)?.label ?? t('routing.gone')
}

const learned = new Map<string, Map<string, string>>()

export function learn(field: string, choices: readonly AiChoice[]) {
  const known = learned.get(field) ?? new Map<string, string>()
  for (const choice of choices) known.set(choice.id, choice.label)
  learned.set(field, known)
}

export function valueLabel(field: AiField | undefined, id: string): string | undefined {
  return field?.values.find((v) => v.id === id)?.label ?? (field && learned.get(field.key)?.get(id))
}

export function conditionText(condition: AiCondition, routing: AiRouting, t: T): string {
  const field = routing.fields.find((f) => f.key === condition.field)
  const values = condition.values.map((id) => valueLabel(field, id) ?? t('routing.gone'))
  return `${field?.label ?? t('routing.gone')}: ${values.join(', ')}`
}

export function whenText(rule: AiRule, routing: AiRouting, t: T): string {
  const used = rule.when.filter((c) => c.values.length > 0)
  return used.length === 0 ? t('routing.always') : used.map((c) => conditionText(c, routing, t)).join(' · ')
}

import { ApiError } from '../http'
import type { AiAccount, AiField, AiLimit, AiPool, AiRouting, AiRoutingChange, AiRule, SettingsApi } from '../settingsContract'
import { MODELS, providers } from './fixtures'
import { say } from './say'
import { store } from './sim'

type Wait = <T>(value: () => T) => Promise<T>

const USAGE: Record<string, number> = { 'claude:c-claude': 62, 'claude:c-claude-dev': 18, 'claude:c-claude-ops': 91 }

const POOL = 'p-claude-production'

function fields(): AiField[] {
  return [
    { key: 'person', label: say('fieldPerson'), values: [{ id: 'u-ana', label: 'Ana Souza' }, { id: 'u-bia', label: 'Bia Lima' }, { id: 'u-caio', label: 'Caio Prado' }] },
    { key: 'team', label: say('fieldTeam'), values: [{ id: 'loja', label: 'Loja' }, { id: 'financeiro', label: 'Financeiro' }] },
    { key: 'role', label: say('fieldRole'), values: [{ id: 'main', label: say('roleMain') }, { id: 'plan', label: say('rolePlan') }, { id: 'explore', label: say('roleExplore') }, { id: 'small', label: say('roleSmall') }] },
    { key: 'application', label: say('fieldApplication'), values: [{ id: 'app-store', label: say('appStore') }, { id: 'app-finance', label: say('appFinance') }] },
  ]
}

function initialPools(): AiPool[] {
  return [{ id: POOL, name: say('poolClaudeProduction'), accounts: ['claude:c-claude', 'claude:c-claude-dev', 'claude:c-claude-ops'] }]
}

function initialRules(): AiRule[] {
  return [
    { id: 'r-store-plans', name: say('ruleStorePlans'), when: [{ field: 'team', values: ['loja'] }, { field: 'role', values: ['plan'] }], use: ['claude:c-claude'], model: 'claude-opus', spread: 'order' },
    { id: 'r-caio', name: say('ruleCaioPool'), when: [{ field: 'person', values: ['u-caio'] }], use: [`pool:${POOL}`], model: null, spread: 'headroom' },
    { id: 'r-always', name: '', when: [], use: [`pool:${POOL}`, 'grok:c-grok-api'], model: null, spread: 'rotate' },
  ]
}

function initialCaps(): Record<string, number> {
  return { 'claude:c-claude': 80, 'claude:c-claude-ops': 90 }
}

export function aiAccounts(caps: Record<string, number | null> = {}): AiAccount[] {
  const known = providers()
  return store.connections
    .filter((c) => c.capabilities.includes('ai'))
    .map((c) => {
      const ref = `${c.provider}:${c.id}`
      return {
        ref,
        provider: c.provider,
        providerName: known.find((p) => p.key === c.provider)?.name ?? c.provider,
        label: c.label,
        way: c.way ?? 'subscription',
        status: c.status ?? 'ok',
        ...(c.reason ? { reason: c.reason } : {}),
        usageCap: caps[ref] ?? null,
        usage: USAGE[ref] ?? null,
      }
    })
}

function invalid(key: Parameters<typeof say>[0], name: string): ApiError {
  return new ApiError(400, 'invalid', say(key, { name }))
}

function uniqueIds(rules: AiRule[], pools: AiPool[]) {
  for (const list of [rules, pools]) {
    const ids = list.map((x) => x.id.trim())
    if (ids.some((id) => !id) || new Set(ids).size !== ids.length) throw new ApiError(400, 'invalid', say('routingBadId'))
  }
}

function checkedRule(rule: AiRule, at: number, accounts: AiAccount[], pools: AiPool[], known: AiField[]) {
  const name = rule.name.trim() || say('routingRuleN', { n: at + 1 })
  if (rule.use.length === 0) throw invalid('routingNoUse', name)
  for (const ref of rule.use) {
    if (ref.startsWith('pool:')) {
      if (!pools.some((pool) => `pool:${pool.id}` === ref)) throw invalid('routingUnknownPool', name)
    } else if (!accounts.some((account) => account.ref === ref)) throw invalid('routingUnknownAccount', name)
  }
  for (const condition of rule.when) {
    const field = known.find((f) => f.key === condition.field)
    if (!field) throw invalid('routingUnknownField', name)
    if (condition.values.some((value) => !field.values.some((v) => v.id === value))) throw invalid('routingUnknownValue', name)
  }
  if (rule.model !== null && !MODELS.some((model) => model.id === rule.model)) throw invalid('routingUnknownModel', name)
}

function checkedLimits(limits: AiLimit[], accounts: AiAccount[]): Record<string, number | null> {
  const caps: Record<string, number | null> = {}
  for (const limit of limits) {
    const account = accounts.find((a) => a.ref === limit.ref)
    if (!account) throw new ApiError(400, 'invalid', say('routingUnknownLimit'))
    const cap = limit.usageCap
    if (cap !== null && (!Number.isInteger(cap) || cap < 1 || cap > 100)) throw invalid('routingBadCap', `${account.providerName} · ${account.label}`)
    caps[limit.ref] = cap
  }
  return caps
}

function checked(change: AiRoutingChange, accounts: AiAccount[]) {
  uniqueIds(change.rules, change.pools)
  for (const pool of change.pools) {
    if (pool.accounts.some((ref) => !accounts.some((a) => a.ref === ref))) throw invalid('routingPoolUnknownAccount', pool.name.trim() || pool.id)
  }
  const known = fields()
  change.rules.forEach((rule, at) => checkedRule(rule, at, accounts, change.pools, known))
  return {
    rules: change.rules.map((rule) => ({ ...rule, name: rule.name.trim() })),
    pools: change.pools.map((pool) => ({ ...pool, name: pool.name.trim() })),
    caps: checkedLimits(change.accounts, accounts),
  }
}

export function routingApi(wait: Wait): Pick<SettingsApi, 'aiRouting' | 'saveAiRouting'> {
  let state: { rules: AiRule[]; pools: AiPool[]; caps: Record<string, number | null> } | null = null
  const current = () => (state ??= { rules: initialRules(), pools: initialPools(), caps: initialCaps() })
  const shape = (): AiRouting => {
    const now = current()
    return { rules: structuredClone(now.rules), pools: structuredClone(now.pools), accounts: aiAccounts(now.caps), fields: fields() }
  }
  return {
    aiRouting: () => wait(shape),
    saveAiRouting: (change) =>
      wait(() => {
        const next = checked(structuredClone(change), aiAccounts(current().caps))
        state = { rules: next.rules, pools: next.pools, caps: { ...current().caps, ...next.caps } }
        return shape()
      }),
  }
}

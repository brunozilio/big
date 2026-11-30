import { ApiError } from '../http'
import type { AiAccount, AiAccountSetting, AiField, AiPool, AiRouting, AiRoutingChange, AiRule, AiSpread, AiUse, AiWindow, SettingsApi } from '../settingsContract'
import { choicesPage, chosenChoices, type DirectoryState } from './directory'
import { MODELS, providers } from './fixtures'
import { say } from './say'
import { store } from './sim'

type Wait = <T>(value: () => T) => Promise<T>

type Setting = Omit<AiAccountSetting, 'id'>

const USAGE: Record<string, [number, number]> = { 'c-claude': [62, 35], 'c-claude-dev': [18, 9], 'c-claude-ops': [91, 48] }

const POOL = 'p-claude-production'

export function accountId(connection: string): string {
  return `acct-${connection.replace(/^c-/, '')}`
}

function unnamed(directory: DirectoryState) {
  return (id: string) => (id === directory.me ? say('you') : say('unnamed'))
}

function searched(directory: DirectoryState, rules: AiRule[], of: 'person' | 'group', label: string): AiField {
  const first = choicesPage(directory, of, {}, unnamed(directory)).items
  const used = rules.flatMap((rule) => rule.when.filter((c) => c.field === of).flatMap((c) => c.values))
  const missing = chosenChoices(directory, of, used).filter((choice) => !first.some((known) => known.id === choice.id))
  return { key: of, label, values: [...first, ...missing], search: true }
}

function fields(directory: DirectoryState, rules: AiRule[]): AiField[] {
  const known = providers().filter((p) => p.capabilities.includes('ai'))
  return [
    searched(directory, rules, 'person', say('fieldPerson')),
    searched(directory, rules, 'group', say('fieldGroup')),
    { key: 'role', label: say('fieldRole'), values: [{ id: 'main', label: say('roleMain') }, { id: 'plan', label: say('rolePlan') }, { id: 'explore', label: say('roleExplore') }, { id: 'small', label: say('roleSmall') }] },
    { key: 'purpose', label: say('fieldPurpose'), values: [{ id: 'title', label: say('purposeTitle') }, { id: 'recap', label: say('purposeRecap') }, { id: 'permission-review', label: say('purposePermissionReview') }, { id: 'reading', label: say('purposeReading') }] },
    { key: 'application', label: say('fieldApplication'), values: [{ id: 'app-store', label: say('appStore') }, { id: 'app-finance', label: say('appFinance') }] },
    { key: 'workflow', label: say('fieldWorkflow'), values: [{ id: 'feature', label: 'feature' }, { id: 'bugfix', label: 'bugfix' }] },
    { key: 'provider', label: say('fieldProvider'), values: known.map((p) => ({ id: p.key, label: p.name })) },
    { key: 'agent', label: say('fieldAgent'), values: [{ id: 'house-reviewer', label: 'house-reviewer' }, { id: 'Explore', label: 'Explore' }, { id: 'general-purpose', label: 'general-purpose' }] },
  ]
}

function spreads(): AiSpread[] {
  return [
    { key: 'order', label: say('spreadOrder') },
    { key: 'rotate', label: say('spreadRotate') },
    { key: 'headroom', label: say('spreadHeadroom') },
  ]
}

function initialPools(): AiPool[] {
  return [{ id: POOL, name: say('poolClaudeProduction'), accounts: [accountId('c-claude'), accountId('c-claude-dev'), accountId('c-claude-ops')] }]
}

function initialRules(): AiRule[] {
  return [
    { id: 'r-store-plans', name: say('ruleStorePlans'), when: [{ field: 'group', values: ['g-loja'] }, { field: 'role', values: ['plan'] }], use: [{ account: accountId('c-claude') }], model: 'claude-opus', spread: 'order' },
    { id: 'r-caio', name: say('ruleCaioPool'), when: [{ field: 'person', values: ['u-caio'] }], use: [{ pool: POOL }], model: null, spread: 'headroom' },
    { id: 'r-always', name: '', when: [], use: [{ pool: POOL }, { account: accountId('c-grok-api') }], model: null, spread: 'rotate' },
  ]
}

function initialSettings(): Record<string, Setting> {
  return { [accountId('c-claude')]: { usageCap: 80, window: null }, [accountId('c-claude-ops')]: { usageCap: 90, window: 'week' } }
}

function windowsOf(connection: string): AiWindow[] {
  const usage = USAGE[connection]
  if (!usage) return []
  return [
    { id: 'session', label: say('windowSession'), usage: usage[0] },
    { id: 'week', label: say('windowWeek'), usage: usage[1] },
  ]
}

function usageIn(windows: AiWindow[], window: string | null): number | null {
  if (windows.length === 0) return null
  return windows.find((w) => w.id === window)?.usage ?? Math.max(...windows.map((w) => w.usage))
}

export function aiAccounts(settings: Record<string, Setting> = {}): AiAccount[] {
  const known = providers()
  return store.connections
    .filter((c) => c.capabilities.includes('ai'))
    .map((c) => {
      const id = accountId(c.id)
      const setting = settings[id] ?? { usageCap: null, window: null }
      const way = c.way ?? 'subscription'
      const windows = windowsOf(c.id)
      return {
        id,
        provider: c.provider,
        providerName: known.find((p) => p.key === c.provider)?.name ?? c.provider,
        label: c.label,
        way,
        wayLabel: way === 'api' ? say('wayApi') : say('waySubscription'),
        status: c.status ?? 'ok',
        ...(c.reason ? { reason: c.reason } : {}),
        usageCap: setting.usageCap,
        window: setting.window,
        usage: usageIn(windows, setting.window),
        windows,
        models: MODELS.filter((m) => m.provider === c.provider).map((m) => ({ id: m.id, label: m.name })),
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

function checkedUse(use: AiUse, name: string, accounts: AiAccount[], pools: AiPool[]) {
  if ('pool' in use) {
    if (!pools.some((pool) => pool.id === use.pool)) throw invalid('routingUnknownPool', name)
  } else if (!accounts.some((account) => account.id === use.account)) throw invalid('routingUnknownAccount', name)
}

function checkedRule(rule: AiRule, at: number, accounts: AiAccount[], pools: AiPool[], known: AiField[]) {
  const name = rule.name.trim() || say('routingRuleN', { n: at + 1 })
  if (rule.use.length === 0) throw invalid('routingNoUse', name)
  for (const use of rule.use) checkedUse(use, name, accounts, pools)
  for (const condition of rule.when) {
    const field = known.find((f) => f.key === condition.field)
    if (!field) throw invalid('routingUnknownField', name)
    if (condition.values.some((value) => !field.values.some((v) => v.id === value))) throw invalid('routingUnknownValue', name)
  }
  if (!spreads().some((s) => s.key === rule.spread)) throw invalid('routingUnknownSpread', name)
  if (rule.model !== null && !MODELS.some((model) => model.id === rule.model)) throw invalid('routingUnknownModel', name)
}

function checkedSettings(settings: AiAccountSetting[], accounts: AiAccount[]): Record<string, Setting> {
  const kept: Record<string, Setting> = {}
  for (const setting of settings) {
    const account = accounts.find((a) => a.id === setting.id)
    if (!account) throw new ApiError(400, 'invalid', say('routingUnknownLimit'))
    const cap = setting.usageCap
    if (cap !== null && (!Number.isInteger(cap) || cap < 1 || cap > 100)) throw invalid('routingBadCap', `${account.providerName} · ${account.label}`)
    kept[setting.id] = { usageCap: cap, window: setting.window?.trim() || null }
  }
  return kept
}

function checked(change: AiRoutingChange, accounts: AiAccount[], directory: DirectoryState) {
  uniqueIds(change.rules, change.pools)
  for (const pool of change.pools) {
    if (pool.accounts.some((id) => !accounts.some((a) => a.id === id))) throw invalid('routingPoolUnknownAccount', pool.name.trim() || say('unnamedPool'))
  }
  const known = fields(directory, change.rules)
  change.rules.forEach((rule, at) => checkedRule(rule, at, accounts, change.pools, known))
  return {
    rules: change.rules.map((rule) => ({ ...rule, name: rule.name.trim() })),
    pools: change.pools.map((pool) => ({ ...pool, name: pool.name.trim() })),
    settings: checkedSettings(change.accounts, accounts),
  }
}

export function routingApi(wait: Wait, directory: DirectoryState): Pick<SettingsApi, 'aiRouting' | 'aiRoutingValues' | 'saveAiRouting'> {
  let state: { rules: AiRule[]; pools: AiPool[]; settings: Record<string, Setting> } | null = null
  const current = () => (state ??= { rules: initialRules(), pools: initialPools(), settings: initialSettings() })
  const shape = (): AiRouting => {
    const now = current()
    return { rules: structuredClone(now.rules), pools: structuredClone(now.pools), accounts: aiAccounts(now.settings), fields: fields(directory, now.rules), spreads: spreads() }
  }
  return {
    aiRouting: () => wait(shape),
    aiRoutingValues: (field, ask) =>
      wait(() => {
        if (field !== 'person' && field !== 'group') throw new ApiError(404, 'not_found', say('routingNoSearch'))
        return choicesPage(directory, field, ask, unnamed(directory))
      }),
    saveAiRouting: (change) =>
      wait(() => {
        const next = checked(structuredClone(change), aiAccounts(current().settings), directory)
        state = { rules: next.rules, pools: next.pools, settings: { ...current().settings, ...next.settings } }
        return shape()
      }),
  }
}

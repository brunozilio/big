import { ApiError } from '../http'
import type { AiAccount, AiRouting, AiRule, SettingsApi } from '../settingsContract'
import { MODELS, providers } from './fixtures'
import { say } from './say'
import { store } from './sim'

type Wait = <T>(value: () => T) => Promise<T>

const PEOPLE = [
  { id: 'u-ana', name: 'Ana Souza' },
  { id: 'u-bia', name: 'Bia Lima' },
  { id: 'u-caio', name: 'Caio Prado' },
]

const TEAMS = [
  { id: 'loja', name: 'Loja', members: ['u-ana', 'u-bia'] },
  { id: 'financeiro', name: 'Financeiro', members: ['u-caio'] },
]

function roles() {
  return [
    { key: 'main', label: say('roleMain') },
    { key: 'plan', label: say('rolePlan') },
    { key: 'explore', label: say('roleExplore') },
    { key: 'small', label: say('roleSmall') },
  ]
}

function initialRules(): AiRule[] {
  return [
    { id: 'r-loja', name: say('ruleStorePlans'), subjects: [{ kind: 'team', id: 'loja' }], role: 'plan', accounts: ['kiro:c-kiro', 'claude:c-claude'], model: 'claude-opus', spread: 'order', usageCap: 80, fallsBack: true },
    { id: 'r-org', name: say('ruleOrganization'), subjects: [{ kind: 'org' }], role: null, accounts: ['claude:c-claude', 'grok:c-grok-api'], model: null, spread: 'order', usageCap: 90, fallsBack: false },
  ]
}

export function aiAccounts(): AiAccount[] {
  const known = providers()
  return store.connections
    .filter((c) => c.capabilities.includes('ai'))
    .map((c) => ({
      ref: `${c.provider}:${c.id}`,
      provider: c.provider,
      providerName: known.find((p) => p.key === c.provider)?.name ?? c.provider,
      label: c.label,
      way: c.way ?? 'subscription',
      status: c.status ?? 'ok',
      ...(c.reason ? { reason: c.reason } : {}),
    }))
}

function invalid(key: Parameters<typeof say>[0], name: string): ApiError {
  return new ApiError(400, 'invalid', say(key, { name }))
}

function checked(rules: AiRule[], accounts: AiAccount[]): AiRule[] {
  const keys = new Set(roles().map((role) => role.key))
  for (const rule of rules) {
    const name = rule.name.trim()
    if (!name) throw new ApiError(400, 'invalid', say('routingNameless'))
    if (rule.subjects.length === 0) throw invalid('routingNoSubjects', name)
    if (rule.accounts.length === 0) throw invalid('routingNoAccounts', name)
    if (rule.accounts.some((ref) => !accounts.some((account) => account.ref === ref))) throw invalid('routingUnknownAccount', name)
    if (rule.role !== null && !keys.has(rule.role)) throw invalid('routingUnknownRole', name)
    if (rule.model !== null && !MODELS.some((model) => model.id === rule.model)) throw invalid('routingUnknownModel', name)
    if (!Number.isInteger(rule.usageCap) || rule.usageCap < 1 || rule.usageCap > 100) throw invalid('routingBadCap', name)
  }
  return rules.map((rule) => ({ ...rule, name: rule.name.trim() }))
}

export function routingApi(wait: Wait): Pick<SettingsApi, 'aiRouting' | 'saveAiRouting'> {
  let rules: AiRule[] | null = null
  const current = () => (rules ??= initialRules())
  const shape = (): AiRouting => ({ rules: structuredClone(current()), roles: roles(), accounts: aiAccounts(), subjects: { people: PEOPLE.map((p) => ({ ...p })), teams: TEAMS.map(({ id, name }) => ({ id, name })) } })
  return {
    aiRouting: () => wait(shape),
    saveAiRouting: (next) =>
      wait(() => {
        rules = checked(structuredClone(next), aiAccounts())
        return shape()
      }),
  }
}

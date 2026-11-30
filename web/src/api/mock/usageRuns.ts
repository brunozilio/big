import type { UsageRun, UsageShare, UsageSubagent } from '../contract'
import { say } from './say'

interface Lane {
  kind: string
  summary: string
  costUsd: number
  calls: number
  hit: number
}

interface Plan {
  id: string
  title: string
  agent: string | null
  item: string | null
  step: string | null
  lead: [number, number, number]
  lanes: Lane[]
}

const plans = (): Plan[] => [
  {
    id: 'ses-7f3a',
    title: say('runRefund'),
    agent: 'worker',
    item: 'PAY-1423',
    step: 'work',
    lead: [6.84, 58, 0.91],
    lanes: [
      { kind: 'explore', summary: say('laneMap'), costUsd: 2.31, calls: 24, hit: 0.62 },
      { kind: 'explore', summary: say('laneCases'), costUsd: 1.78, calls: 19, hit: 0.58 },
      { kind: 'verify', summary: say('laneSuite'), costUsd: 3.42, calls: 31, hit: 0.34 },
      { kind: 'review', summary: say('laneReview'), costUsd: 1.12, calls: 9, hit: 0.81 },
    ],
  },
  {
    id: 'ses-51c0',
    title: say('runQueue'),
    agent: 'analyst',
    item: 'OPS-311',
    step: 'investigate',
    lead: [3.96, 41, 0.88],
    lanes: [
      { kind: 'explore', summary: say('laneLogs'), costUsd: 2.05, calls: 22, hit: 0.47 },
      { kind: 'explore', summary: say('laneCompare'), costUsd: 0.94, calls: 11, hit: 0.71 },
    ],
  },
  {
    id: 'ses-a912',
    title: say('runReview'),
    agent: 'reviewer',
    item: null,
    step: null,
    lead: [2.48, 17, 0.93],
    lanes: [{ kind: 'check', summary: say('laneSecrets'), costUsd: 0.86, calls: 8, hit: 0.66 }],
  },
  {
    id: 'ses-03be',
    title: say('runPlan'),
    agent: 'planner',
    item: 'CAD-88',
    step: 'plan',
    lead: [1.92, 14, 0.79],
    lanes: [],
  },
  {
    id: 'ses-e471',
    title: say('runWhy'),
    agent: null,
    item: null,
    step: null,
    lead: [0.74, 6, 0.12],
    lanes: [],
  },
]

const TOKENS_PER_USD = 92_000

function share(costUsd: number, calls: number, hit: number): UsageShare {
  return { costUsd, unpricedCalls: 0, tokens: Math.round(costUsd * TOKENS_PER_USD), calls, cacheHitRate: hit }
}

function joined(parts: UsageShare[]): UsageShare {
  const tokens = parts.reduce((n, p) => n + p.tokens, 0)
  const read = parts.reduce((n, p) => n + p.tokens * (p.cacheHitRate ?? 0), 0)
  return {
    costUsd: Math.round(parts.reduce((n, p) => n + p.costUsd, 0) * 100) / 100,
    unpricedCalls: 0,
    tokens,
    calls: parts.reduce((n, p) => n + p.calls, 0),
    cacheHitRate: tokens ? Math.round((read / tokens) * 1000) / 1000 : null,
  }
}

export function usageRunsFixture(): UsageRun[] {
  return plans().map((plan) => {
    const lead = share(...plan.lead)
    const subagents: UsageSubagent[] = plan.lanes
      .map((lane, index) => ({ index, kind: lane.kind, summary: lane.summary, ...share(lane.costUsd, lane.calls, lane.hit) }))
      .sort((a, b) => b.costUsd - a.costUsd)
    return { id: plan.id, title: plan.title, agent: plan.agent, item: plan.item, step: plan.step, lead, subagents, ...joined([lead, ...subagents]) }
  }).sort((a, b) => b.costUsd - a.costUsd)
}

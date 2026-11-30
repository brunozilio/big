import type { SimItem } from './sim'

export type Choice = 'fix' | 'task' | 'ignore'

export type Triage = Record<string, { choice: Choice; reason: string | null }>

interface Seed {
  id: string
  severity: number
}

const SEEDS: Seed[] = [
  { id: '1043', severity: 5 }, { id: '1051', severity: 4 }, { id: '1038', severity: 4 }, { id: '1066', severity: 3 }, { id: '1072', severity: 3 }, { id: '1080', severity: 2 },
  { id: '2011', severity: 4 }, { id: '2014', severity: 4 }, { id: '2019', severity: 3 }, { id: '2023', severity: 3 },
]

export function findingsFor(it: SimItem, _triage: Triage | null): Seed[] {
  if (it.done && it.h % 5 === 0) return []
  return SEEDS.filter((_, i) => ((it.h >> (i % 12)) & 3) !== 0 || i < 2).sort((a, b) => b.severity - a.severity)
}

export function autoTriage(it: SimItem): Triage {
  return Object.fromEntries(findingsFor(it, null).map((f, i) => [f.id, { choice: i === 3 && f.severity <= 3 ? 'ignore' : f.severity >= 4 ? 'fix' : 'task', reason: i === 3 && f.severity <= 3 ? 'false_positive' : null }]))
}

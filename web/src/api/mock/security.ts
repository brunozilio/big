import type { SimItem } from './sim'

export const VERACODE_LOGO = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 25 25" fill="none"><defs><linearGradient id="veracode-mark" x1="15.3969" y1="-6.31621" x2="15.3969" y2="41.625" gradientUnits="userSpaceOnUse"><stop stop-color="#00B9FF"/><stop offset="1" stop-color="#0065DD"/></linearGradient></defs><path d="M0 0.312256L8.47516 23.7648L10.9971 16.4219L5.4591 0.312256H0Z" fill="currentColor"/><path d="M18.8443 0.312256L12.3078 19.3316H12.2941L10.4687 24.6535H15.5092L24.3034 0.312256H18.8443Z" fill="url(#veracode-mark)"/></svg>'

export const SONAR_LOGO = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><path d="M4 18c3-8 9-12 16-12" stroke="#126ed3" stroke-width="2.4" stroke-linecap="round"/><path d="M7 20c2-5 6-8 12-9" stroke="#126ed3" stroke-width="2" stroke-linecap="round" opacity=".7"/><path d="M11 21c1-3 4-5 8-5.5" stroke="#126ed3" stroke-width="1.8" stroke-linecap="round" opacity=".45"/></svg>'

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

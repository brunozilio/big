import type { PickRow, PickSpec } from '../contract'
import { codeBranches, openPulls } from './applications'
import { searchIssues } from './calls'
import { say } from './say'

const PULL_TYPED = [
  { pattern: '^https?://[^/]+/(.+?)(?:/-)?/(?:pull|pulls|pull-requests|merge_requests)/(\\d+)', subject: '{1}#{2}' },
  { pattern: '^#?(\\d+)$', subject: '{bound}#{1}' },
  { pattern: '^(.+#\\d+)$', subject: '{1}' },
]

export function trackerPicks(provider: string): PickSpec[] {
  return [{
    key: 'issue', capability: 'tracker', label: say('pickIssue', { name: provider }), placeholder: say('pickIssueSearch', { name: provider }),
    empty: say('pickIssueEmpty'), start: say('pickPlan'), icon: null, scope: 'application', badge: say('pickInSprint'),
    becomes: { source: 'issue' }, typed: [], excludes: [], searches: true,
  }]
}

export function codePicks(): PickSpec[] {
  return [
    {
      key: 'pull', capability: 'code', label: say('pickPull'), placeholder: say('pickPullSearch'), empty: say('pickPullEmpty'), start: say('pickStart'),
      icon: 'hGitPullRequest', scope: 'repository', badge: null, becomes: { source: 'pull_request' }, typed: PULL_TYPED, excludes: ['branch'], searches: false,
    },
    {
      key: 'branch', capability: 'code', label: say('pickBranch'), placeholder: say('pickBranchSearch'), empty: say('pickBranchEmpty'), start: null,
      icon: 'branch', scope: 'repository', badge: null, becomes: 'base', typed: [], excludes: [], searches: false,
    },
  ]
}

const blank = { detail: '', badge: false, default: false, muted: false }

export function pickRows(pick: string, query: string, bound: string): PickRow[] {
  const q = query.trim().toLowerCase()
  const kept = (row: PickRow) => !q || `${row.key} ${row.title} ${row.detail}`.toLowerCase().includes(q)
  if (pick === 'issue') return searchIssues(query, bound || undefined).map((i) => ({ ...blank, key: i.key, title: i.title, detail: i.type ?? '', badge: !!i.sprint }))
  if (pick === 'pull') return openPulls(bound).map((p) => ({ ...blank, key: p.key, title: p.title, detail: p.head, muted: p.draft })).filter(kept)
  if (pick === 'branch') return codeBranches().map((b) => ({ ...blank, key: b.name, title: b.name, default: b.default })).filter(kept)
  return []
}

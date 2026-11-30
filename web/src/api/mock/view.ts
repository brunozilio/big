import type { ItemReference, OriginRef, OutputRef, Application, Attempt as WireAttempt, Attention, Block, Command, ExternalRef, Grouping, GroupingWorkflow, Item, ItemGit, ItemSource, ItemStep, NewItem, ProviderMark, Sensitivity, StepState, StepView } from '../contract'
import { declaredInSomeFolder, type DeclaredWorkflow } from './applications'
import { NEED_PROVIDER, PEOPLE, providers } from './fixtures'
import { drawn } from './marks'
import { say } from './say'
import { autoTriage, findingsFor } from './security'
import {
  IDX, REPO, STEPS, diffOf, fileOf, isBlocked, isGate, isMergeReady, isPaused, isTriageWaiting, isPlanWaiting, isReviewWaiting, runningAgents, store, testName, withYou,
  type SimItem, type SimState, type Step, type StepId,
} from './sim'

export const EPOCH = Date.UTC(2026, 10, 22, 13, 0, 0)
export const TICK_MS = 60_000
export const GROUPING_WORKFLOW = 'bundle'
export const GROUPING: Grouping = { link: 'link', unlink: 'unlink' }
export const ASIDE_WORKFLOW = 'question'
export function groupingFor(own: readonly DeclaredWorkflow[]): GroupingWorkflow {
  const grouping = own.find((declared) => declared.groups)
  return grouping ? { workflow: grouping.name, commands: grouping.groups } : { workflow: GROUPING_WORKFLOW, commands: GROUPING }
}

export function ownedElsewhere(workflow: string | undefined, own: readonly DeclaredWorkflow[]): boolean {
  return declaredInSomeFolder(workflow) && !own.some((declared) => declared.name === workflow)
}

function groupsOf(workflow: string | undefined, own: readonly DeclaredWorkflow[]): Grouping | null {
  const declared = own.find((one) => one.name === workflow)
  if (declared) return declared.groups
  return workflow === GROUPING_WORKFLOW ? GROUPING : null
}

export const iso = (tick: number) => new Date(EPOCH + tick * TICK_MS).toISOString()

export const prUrl = (n: number) => `https://forge.example/${REPO}/${n}`
export const issueUrl = (key: string) => `https://board.example/${key}`

export function wireState(s: SimState): StepState {
  if (s === 'waiting' || s === 'blocked') return 'waiting_human'
  return s
}

export function mark(provider: string): ProviderMark {
  const p = providers().find((x) => x.key === provider)
  return { provider, name: p?.name ?? provider, logo: p?.logo ?? drawn(provider) }
}

const connectionOf = (provider: string) => store.connections.find((c) => c.provider === provider)?.id ?? `c-${provider}`

function issueRef(it: SimItem): ExternalRef {
  return { ...mark('jira'), connection: connectionOf('jira'), key: it.key, url: issueUrl(it.key) }
}

function outputRef(it: SimItem): OutputRef | null {
  if (!it.pr) return null
  return { ...mark('github'), connection: connectionOf('github'), key: `#${it.pr}`, url: prUrl(it.pr), kind: 'change', done: it.states.merge === 'passed' }
}

function referencesOf(it: SimItem): ItemReference[] {
  const issue: ItemReference[] = it.linked || it.states.ticket === 'passed' ? [{ ...issueRef(it), kind: 'issue', state: null, done: false }] : []
  const out = outputRef(it)
  const change: ItemReference[] = out ? [{ ...out, kind: 'pull_request', state: out.done ? 'merged' : 'open' }] : []
  return [...issue, ...change]
}

function originRef(it: SimItem): OriginRef | null {
  if (it.linked || it.states.ticket === 'passed') return { ...issueRef(it), kind: 'issue', repository: null }
  const first = it.origin?.sources[0]
  if (!first || !first.connection || !first.provider || !first.name || !first.logo) return null
  return { provider: first.provider, name: first.name, logo: first.logo, connection: first.connection, key: first.key, url: first.url, kind: first.kind, repository: first.repository }
}

export function originOf(input: NewItem, app: Application | undefined): { sources: ItemSource[]; git: ItemGit[] } {
  const sources = (input.sources ?? [])
    .filter((s) => s.kind !== 'issue')
    .map((s): ItemSource => {
      const provider = s.kind === 'pull_request' ? mark('github') : { provider: null, name: null, logo: null }
      return { ...provider, kind: s.kind, key: s.subject, connection: s.connection ?? (s.kind === 'pull_request' ? connectionOf('github') : null), repository: s.repository ?? null, url: null }
    })
  const git = Object.entries(input.git ?? {}).map(([repository, b]): ItemGit => {
    const repo = app?.repositories.find((r) => r.id === repository)
    return { repository, name: repo?.bindings?.code?.value ?? repo?.directory ?? repository, base: b.base ?? null, head: b.head ?? null }
  })
  return { sources, git }
}

function sourcesOf(it: SimItem): ItemSource[] {
  const linked = it.linked || it.states.ticket === 'passed'
  const issue: ItemSource[] = linked ? [{ ...issueRef(it), kind: 'issue', repository: null }] : []
  return [...issue, ...(it.origin?.sources ?? [])]
}

function steps(it: SimItem): ItemStep[] {
  return STEPS.map((s) => ({ id: s.id, label: s.label, icon: s.icon, logo: s.logo ? mark(s.logo).logo : undefined, requires: s.needs, provider: s.logo ? mark(s.logo).name : undefined, state: wireState(it.states[s.id]), attempts: it.attempts[s.id].length, seconds: it.attempts[s.id].reduce((n, a) => n + a.ticks, 0) * 60 }))
}

function needMark(s: Step): ProviderMark | null {
  if (!s.needs) return null
  return mark(NEED_PROVIDER[s.needs])
}

function attention(it: SimItem): Attention | null {
  if (isPlanWaiting(it)) return { badge: { text: say('planReady'), tone: 'info', icon: 'sPlan', said: { key: 'plan_ready', vars: {} } }, diff: null, action: { label: say('reviewPlan'), icon: 'sPlan', step: 'plan', said: { key: 'review_plan', vars: {} } } }
  if (isPaused(it)) {
    const ask = it.pause?.kind === 'ask'
    return { badge: { text: ask ? say('agentQuestion') : say('asksPermission'), tone: 'warning', icon: ask ? 'help' : 'lock', said: ask ? { key: 'agent_question', vars: {} } : null }, diff: null, action: { label: ask ? say('answer') : say('seeRequest'), icon: 'chat', step: 'develop', said: ask ? { key: 'answer', vars: {} } : null } }
  }
  if (isMergeReady(it)) return { badge: { text: say('approved'), tone: 'success', icon: 'check', said: null }, diff: null, action: { label: say('doMerge'), icon: 'sMerge', step: 'merge', said: null } }
  if (isGate(it)) return { badge: it.rejected ? { text: say('deployRejected'), tone: 'danger', said: null } : { text: say('productionWaiting'), tone: 'warning', icon: 'clock', said: null }, diff: null, action: { label: it.rejected ? say('seeDeploy') : say('reviewDeploy'), icon: 'hRocket', step: 'release', said: null } }
  if (isTriageWaiting(it)) return { badge: { text: say('findingsReady', { n: findingsFor(it, null).length }), tone: 'danger', icon: 'shield', said: null }, diff: null, action: { label: say('triage'), icon: 'hSecurityCheck', step: 'security', said: null } }
  if (isReviewWaiting(it)) {
    const d = diffOf(it)
    return { badge: null, diff: { ...d, url: it.pr ? `${prUrl(it.pr)}/files` : null }, action: { label: say('review'), icon: 'hGitCompare', step: 'review', said: null } }
  }
  return null
}

const LEVELS = ['public', 'internal', 'confidential', 'restricted']

export function sensitivityOf(it: SimItem): Sensitivity | null {
  if (!it.linked && it.states.ticket !== 'passed') return null
  const external = [say('readRecord')]
  if (it.done || it.states.review === 'passed') external.push(say('readComments'))
  const scanned = (it.done || it.states.security === 'passed') && it.h % 2 === 0
  const [label, from] = scanned ? ['confidential', say('readFindings')] : ['internal', say('readRecord')]
  return { label, from, rank: LEVELS.indexOf(label), levels: LEVELS, external, mode: 'shadow' }
}

function recap(it: SimItem): string | null {
  if (isPlanWaiting(it)) return say('recapPlan', { key: it.key })
  if (isPaused(it)) return it.pause?.kind === 'ask'
    ? say('recapAsk')
    : say('recapPermission')
  if (isReviewWaiting(it)) return say('recapReview', { pr: it.pr ?? '' })
  if (isMergeReady(it)) return say('recapMerge', { pr: it.pr ?? '' })
  if (isGate(it)) return it.rejected ? say('recapRejected') : say('recapGate')
  if (isTriageWaiting(it)) return say('recapTriage')
  return null
}

export function toItem(it: SimItem, own: readonly DeclaredWorkflow[]): Omit<Item, 'updatedAt'> {
  const cur = STEPS[it.cur]
  const blocked = isBlocked(it)
  const need = cur && blocked ? needMark(cur) : null
  return {
    id: String(it.id),
    title: it.title,
    workflow: it.workflow ?? 'sdlc',
    groups: groupsOf(it.workflow, own),
    aside: it.workflow === ASIDE_WORKFLOW,
    group: it.done ? 'delivered' : withYou(it) ? 'you' : 'running',
    status: it.done ? 'Done' : it.cur >= IDX.review ? 'In Review' : 'In Progress',
    origin: originRef(it),
    output: outputRef(it),
    references: referencesOf(it),
    sources: sourcesOf(it),
    git: it.origin?.git ?? [],
    application: it.application ?? null,
    sensitivity: sensitivityOf(it),
    steps: steps(it),
    current: cur?.id ?? null,
    live: !it.done && !it.bounce && !!cur && (cur.id === 'plan' || cur.id === 'develop') && it.states[cur.id] === 'running',
    activity: it.done ? null : it.bounce ? { text: say('backToDevelop'), since: iso(store.clock), tone: 'danger' } : { text: cur.doing, since: iso(store.clock - it.elapsed) },
    impediment: blocked ? { reason: say('missingConnection', { name: need?.name ?? say('aProvider') }), connect: need, said: need ? { key: 'connect_named', vars: { name: need.name } } : { key: 'connect_account', vars: {} } } : null,
    attention: attention(it),
    recap: withYou(it) ? recap(it) : null,
    createdAt: iso(it.createdAt),
    doneAt: it.done ? iso(it.doneAt) : null,
    archivedAt: it.archivedAt == null ? null : iso(it.archivedAt),
    running: runningAgents(it),
  }
}

const muted = (text: string): Block => ({ type: 'markdown', text, muted: true })

function attemptsOf(it: SimItem, id: StepId): WireAttempt[] {
  return it.attempts[id].map((a, i) => ({ n: i + 1, state: wireState(a.state), startedAt: iso(a.start), endedAt: a.state === 'running' || a.state === 'waiting' ? null : iso(a.start + a.ticks) }))
}

export function logFor(it: SimItem, cmd: string, bad: boolean, running: boolean): string {
  const mod = testName(it).split('::')[0]
  const tail = running ? '\n▍' : ''
  if (cmd.includes('lint')) return `$ ${cmd}\n\n  Checked 214 files in 1.8s\n  No issues found${tail}`
  if (cmd.includes('typecheck')) return `$ ${cmd}\n\n  tsc -b\n  Found 0 errors${tail}`
  if (cmd === 'bun test') return bad
    ? `$ bun test\n\n  ${mod}.test.ts:\n  ✓ ${mod} › ${say('loadsConfig')} [3ms]\n  ✗ ${testName(it)} [12ms]\n\n  error: expect(received).toBe(expected)\n    Expected: "Refreshed"\n    Received: "Expired"\n\n      at ${fileOf(it)}:88:9\n\n  212 pass\n  1 fail`
    : `$ bun test\n\n  ${mod}.test.ts:\n  ✓ ${mod} › ${say('loadsConfig')} [3ms]\n  ✓ ${testName(it)} [12ms]\n\n  213 pass\n  0 fail${tail}`
  if (cmd === 'build') return `$ bun run build\n\n  vite v6.0.5 building for production...\n  ✓ 950 modules transformed.\n  ✓ built in 2.56s${tail}`
  if (cmd.includes('canary') || cmd.includes('rollout') || cmd === say('imageBuild')) return `$ ${cmd}\n\n  deployment.apps/checkout configured\n  Waiting for rollout to finish: 3 of 3 updated replicas are available...\n  deployment "checkout" successfully rolled out${tail}`
  return `$ ${cmd}\n\n  ok${tail}`
}

export function commands(it: SimItem, names: string[], state: SimState, ticks: number, dur: number, failAt = -1): Command[] {
  const done = state === 'passed' ? names.length : state === 'failed' ? failAt + 1 : Math.floor((ticks / dur) * names.length)
  return names.map((n, i) => {
    const st = state === 'failed' && i === failAt ? 'failed' : i < done ? 'done' : i === done && state === 'running' ? 'running' : 'todo'
    return { name: n, state: st, seconds: st === 'done' || st === 'failed' ? i * 17 + 8 : null, log: st === 'todo' ? '' : logFor(it, n, st === 'failed', st === 'running') }
  })
}

function pickAttempt(it: SimItem, id: StepId, attempt: number | null) {
  const n = it.attempts[id].length
  return attempt === null || attempt < 1 || attempt > n ? n : attempt
}

const button = (action: string, label: string, variant: 'primary' | 'secondary' = 'secondary', payload: unknown = null) => ({ action, label, variant, payload })

function runBlocks(it: SimItem, s: Step, attempt: number): Block[] {
  const a = it.attempts[s.id][attempt - 1]
  const names = s.id === 'ci' ? ['build', 'test', 'lint'] : ['build image', 'deploy']
  const logs: Block = { type: 'logs', commands: a ? commands(it, names, a.state, a.ticks, s.dur) : [] }
  if (s.id !== 'release' || !isGate(it)) return [logs]
  return [logs, { type: 'actions', buttons: [button('deploy.reject', say('deployReject')), button('deploy.approve', say('deployApprove'), 'primary')] }]
}

function scanBlocks(it: SimItem, st: SimState): Block[] {
  if (st === 'running') return [muted(say('doingSecurity'))]
  const waiting = isTriageWaiting(it)
  const found = findingsFor(it, waiting ? null : it.triage ?? autoTriage(it))
  const summary: Block = { type: 'markdown', text: say('findingsReady', { n: found.length }) }
  if (!waiting) return [summary]
  return [summary, { type: 'actions', buttons: [button('findings.triage', say('triage'), 'primary', { decisions: autoTriage(it) })] }]
}

function qualityBlocks(it: SimItem, s: Step, st: SimState, attempt: number): Block[] {
  if (st === 'running') return [muted(say('doingQuality'))]
  const failed = it.attempts[s.id][attempt - 1]?.state === 'failed'
  return [{ type: 'markdown', text: failed ? say('qualityGateFailed') : say('qualityGatePassed') }]
}

function mergeBlocks(it: SimItem, st: SimState): Block[] {
  const approver = it.approvedBy ? PEOPLE[it.approvedBy] : undefined
  if (st === 'passed') {
    const rows = [`${say('approvedBy')}: ${approver?.name ?? '—'}`, `${say('mergedBy')}: ${PEOPLE['u-you'].name}`, `Commit: \`${it.h.toString(16).slice(0, 7)}\``, `Branch: \`${it.branch}\` (${say('removed')})`]
    return [{ type: 'markdown', text: rows.map((row) => `- ${row}`).join('\n') }]
  }
  if (st !== 'waiting') return [muted(say('doingMerge'))]
  const facts = [`${say('approved')}: ${approver?.name ?? '—'}`, `Checks: ${say('ciPassed')}`, `${say('conflicts')}: ${say('noConflicts')}`]
  return [{ type: 'markdown', text: facts.map((row) => `- ${row}`).join('\n') }, { type: 'actions', buttons: [button('merge', say('doMerge'), 'primary', { method: 'squash' })] }]
}

function reviewBlocks(it: SimItem, st: SimState): Block[] {
  const summary: Block = { type: 'markdown', text: `#${it.pr} · \`${it.branch}\`` }
  if (st !== 'waiting') return [summary]
  return [summary, { type: 'actions', buttons: [button('request_changes', say('askChanges'), 'secondary', { body: say('changesRequested') }), button('approve', say('approve'), 'primary', { body: '' })] }]
}

function blocksFor(it: SimItem, s: Step, attempt: number): Block[] {
  const st = it.states[s.id]
  if (st === 'pending') return [muted(say('notStarted'))]
  if (s.id === 'ticket') return [{ type: 'markdown', text: `**${it.key}** · ${it.title}` }]
  if (st === 'skipped') return [muted(say('skippedFromIssue'))]
  if (st === 'blocked') return [muted(say('waitingConnection'))]
  if (s.id === 'plan' || s.id === 'develop') return [{ type: 'chat', session: `s-${it.id}`, composer: s.id === 'plan' && (st === 'running' || st === 'waiting') }]
  if (s.id === 'checks') {
    const a = it.attempts.checks[attempt - 1]
    return [{ type: 'logs', commands: a ? commands(it, ['bun run lint', 'bun run typecheck', 'bun test'], a.state, a.ticks, s.dur, 2) : [] }]
  }
  if (s.id === 'pr') return [{ type: 'markdown', text: `#${it.pr} · \`${it.branch}\`` }]
  if (s.id === 'ci' || s.id === 'release') return runBlocks(it, s, attempt)
  if (s.id === 'security') return scanBlocks(it, st)
  if (s.id === 'quality') return qualityBlocks(it, s, st, attempt)
  if (s.id === 'review') return reviewBlocks(it, st)
  return mergeBlocks(it, st)
}

const questionOf = (it: SimItem, step: StepId, attempt: number, blocks: Block[]): string | null => {
  if (attempt !== pickAttempt(it, step, null)) return null
  const asks = blocks.filter((block) => block.type === 'actions').flatMap((block) => block.buttons.map((b) => b.action))
  return asks.length > 0 ? `${it.id}/${step}/${attempt}/${asks.join(',')}` : null
}

export function stepView(it: SimItem, step: StepId, attempt: number | null): StepView {
  const s = STEPS[IDX[step]]
  const n = pickAttempt(it, step, attempt)
  const blocks = blocksFor(it, s, n)
  return { item: String(it.id), step, attempt: n, attempts: attemptsOf(it, step), blocks, asked: questionOf(it, step, n, blocks) }
}


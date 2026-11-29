import type { ChangeData, CodeRepo, Comment, IssueData, IssueSummary, Job, JobState, LinkRef, Person, PipelineRun, TrackerProject } from './contract'

type Raw = Record<string, unknown>
export type RawCall = (action: string, args: Record<string, unknown>) => Promise<unknown>

const obj = (v: unknown): Raw => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Raw) : {})
const items = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])
const listed = (v: unknown, name: string): unknown[] => items(obj(v)[name])
const opt = (v: unknown): string | null => (typeof v === 'string' ? v : null)

function text(v: unknown): string {
  if (typeof v === 'string') return v
  if (v === null || v === undefined) return ''
  return typeof v === 'object' ? JSON.stringify(v) : String(v)
}

function person(found: unknown): Person {
  const name = found && typeof found === 'object' ? text(obj(found).name) : text(found)
  const given = found && typeof found === 'object' ? text(obj(found).id) : ''
  return { id: given || name, name, avatar: null }
}

function comment(raw: unknown, kind: Comment['kind']): Comment {
  const r = obj(raw)
  const agent = typeof r.agent === 'string' && r.agent ? r.agent : null
  const author: Person = agent ? { id: agent, name: agent, avatar: null, agent: true } : person(r.author)
  return { id: text(r.id), author, body: text(r.body), at: text(r.at), kind }
}

export function issueShape(raw: unknown): IssueData {
  const r = obj(raw)
  return {
    key: text(r.ref),
    url: opt(r.url),
    title: text(r.title),
    status: opt(r.status),
    type: opt(r.type),
    parent: opt(r.parent),
    assignee: r.assignee === null || r.assignee === undefined ? null : person(r.assignee),
    description: text(r.description),
    attachments: listed(r, 'attachments').map((f) => ({ name: text(obj(f).name), size: text(obj(f).size), url: opt(obj(f).url) ?? undefined })),
    subtasks: listed(r, 'subtasks').map((task) => {
      const t = obj(task)
      return { key: text(t.ref), title: text(t.title), done: t.done === true, byAgent: false, type: opt(t.type) }
    }),
    comments: listed(r, 'comments').map((c) => comment(c, 'comment')),
  }
}

function firstLine(patch: string): number {
  const header = patch.split('\n')[0] ?? ''
  const added = header.split(/\s+/).find((part) => part.startsWith('+')) ?? '+1'
  const n = Number.parseInt(added.slice(1).split(',')[0] ?? '', 10)
  return Number.isFinite(n) ? n : 1
}

const reviewKind = (verdict: unknown): Comment['kind'] => (verdict === 'approve' ? 'approved' : verdict === 'request_changes' ? 'changes' : 'comment')
const count = (v: unknown) => (typeof v === 'number' && v >= 0 ? v : 0)

export function changeShape(key: string, pull: unknown, files: unknown, threads: unknown): ChangeData {
  const p = obj(pull)
  const comments: Comment[] = listed(p, 'reviews')
    .filter((review) => text(obj(review).body) !== '' || obj(review).verdict !== 'comment')
    .map((review) => comment(review, reviewKind(obj(review).verdict)))
  for (const found of items(threads)) {
    const f = obj(found)
    comments.push({ ...comment(found, 'comment'), file: f.path as string, line: f.line as number })
  }
  const state = p.state === 'merged' ? 'merged' : p.state === 'closed' ? 'closed' : 'open'
  return {
    key,
    number: count(p.number),
    title: text(p.title),
    url: opt(p.url),
    state,
    author: person(p.author),
    head: text(p.head),
    base: text(p.base),
    body: text(p.body),
    files: items(files).map((file) => {
      const f = obj(file)
      const patch = text(f.patch)
      return { path: text(f.path), additions: count(f.additions), deletions: count(f.deletions), firstLine: firstLine(patch), diff: patch }
    }),
    comments,
  }
}

function shownState(state: unknown): JobState {
  if (state === 'passed') return 'passed'
  if (state === 'failed' || state === 'cancelled') return 'failed'
  if (state === 'skipped' || state === 'waiting' || state === 'running') return state
  return 'queued'
}

function commandState(state: unknown): 'done' | 'failed' | 'running' | 'todo' {
  const shown = shownState(state)
  if (shown === 'passed' || shown === 'skipped') return 'done'
  if (shown === 'failed' || shown === 'running') return shown
  return 'todo'
}

function seconds(started: unknown, finished: unknown): number | null {
  const at = (v: unknown) => (typeof v === 'string' ? Date.parse(v) : Number.NaN)
  const [start, end] = [at(started), at(finished)]
  return Number.isFinite(start) && Number.isFinite(end) ? Math.max(0, Math.floor(end / 1000) - Math.floor(start / 1000)) : null
}

function staged(jobs: Job[]): Job[] {
  for (let round = 0; round < jobs.length; round += 1) {
    const stages = new Map(jobs.map((job) => [job.id, job.stage]))
    for (const job of jobs) job.stage = Math.max(0, ...job.needs.map((need) => (stages.has(need) ? (stages.get(need) ?? 0) + 1 : 0)))
  }
  return jobs
}

function job(found: unknown): Job {
  const f = obj(found)
  return {
    id: typeof f.key === 'string' ? f.key : text(f.id),
    name: text(f.name),
    stage: 0,
    needs: items(f.needs).map(text),
    state: shownState(f.state),
    seconds: seconds(f.started, f.finished),
    condition: null,
    gate: null,
    waitingSince: null,
    steps: listed(f, 'steps').map((step) => {
      const s = obj(step)
      return { name: text(s.name), state: commandState(s.state), seconds: seconds(s.started, s.finished), log: '' }
    }),
  } as Job
}

export function pipelineShape(key: string, raw: unknown): PipelineRun {
  const r = obj(raw)
  return {
    id: key,
    title: text(r.pipeline),
    file: text(r.file),
    number: typeof r.attempt === 'number' ? r.attempt : 1,
    event: text(r.event),
    ref: text(r.head),
    url: opt(r.url),
    state: shownState(r.state),
    jobs: staged(listed(r, 'jobs').map(job)),
  }
}

const projects = (found: unknown): TrackerProject[] =>
  items(found)
    .map((p) => ({ id: text(obj(p).id), key: text(obj(p).key), name: text(obj(p).name), avatar: opt(obj(p).avatar) }))
    .filter((p) => p.key !== '')

const filled = (args: Record<string, unknown>, names: string[]) =>
  Object.fromEntries(names.filter((name) => typeof args[name] === 'string' && args[name] !== '').map((name) => [name, args[name]]))

const YOU: Person = { id: 'you', name: 'Você', avatar: null, you: true }

const PROJECTS = new Set(['tracker.projects', 'tests.projects', 'security.projects'])

export async function composed(call: RawCall, action: string, args: Record<string, unknown>): Promise<unknown> {
  if (PROJECTS.has(action)) return projects(await call(action, filled(args, ['query'])))
  switch (action) {
    case 'tracker.search': {
      const found = await call(action, { query: args.query ?? '', limit: 20, pick: true, ...filled(args, ['project']) })
      return listed(found, 'issues').map((i): IssueSummary => {
        const r = obj(i)
        return { key: text(r.ref), title: text(r.title), status: opt(r.status), ...(typeof r.type === 'string' ? { type: r.type } : {}), ...(typeof r.sprint === 'boolean' ? { sprint: r.sprint } : {}) }
      })
    }
    case 'code.repos':
      return items(await call(action, filled(args, ['query'])))
        .map((repo): CodeRepo => {
          const r = obj(repo)
          return { id: text(r.id), ref: text(r.ref), name: text(r.name), url: opt(r.url), defaultBranch: opt(r.default_branch), private: r.private === true }
        })
        .filter((repo) => repo.ref !== '')
    case 'tracker.issue':
      return issueShape(await call(action, { issue: args.key }))
    case 'tracker.comment': {
      const made = obj(await call(action, { issue: args.key, body: args.body }))
      return { id: text(made.id), author: YOU, body: text(args.body), at: new Date().toISOString(), kind: 'comment' } satisfies Comment
    }
    case 'tracker.create_issue': {
      const made = obj(await call(action, { title: args.title, ...filled(args, ['description', 'project']) }))
      const link: LinkRef = { key: text(made.ref), url: opt(made.url) }
      return link
    }
    case 'code.change': {
      const pr = { pr: args.change }
      const [pull, files, threads] = [await call('code.pull_request', pr), await call('code.files_diff', pr), await call('code.review_comments', pr)]
      return changeShape(text(args.change), pull, files, threads)
    }
    case 'ci.run':
      return pipelineShape(text(args.run), await call('pipelines.run', { run: args.run }))
    default:
      return call(action, args)
  }
}

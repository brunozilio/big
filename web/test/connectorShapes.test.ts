import { describe, expect, test } from 'bun:test'
import { changeShape, composed, issueShape, pipelineShape } from '../src/api/connectorShapes'

describe('formas que a página lê de um conector', () => {
  test('uma issue toma a forma da página', () => {
    const shown = issueShape({
      ref: 'K-1', url: 'https://t/K-1', title: 'T', status: 'A fazer', description: 'd',
      subtasks: [{ ref: 'K-2', title: 's', status: 'Pronto', done: true }],
      attachments: [{ name: 'a.png', size: 10, url: 'https://t/a' }],
      comments: [{ id: '1', author: { id: 'u1', name: 'Ana' }, body: 'oi', at: '2024-01-01T00:00:00Z' }],
    })
    expect(shown.key).toBe('K-1')
    expect(shown.subtasks[0].done).toBe(true)
    expect(shown.attachments[0].size).toBe('10')
    expect(shown.comments[0].author).toMatchObject({ id: 'u1', name: 'Ana' })
    expect(shown.assignee).toBeNull()
  })

  test('uma mudança e um pipeline tomam a forma da página', () => {
    const pull = { ref: 'o/r#3', number: 3, title: 'PR', url: 'https://c/3', state: 'open', head: 'h', base: 'main', author: 'bia', reviews: [{ id: '1', author: 'bia', verdict: 'approve', body: '', at: 'x' }] }
    const files = [{ path: 'a.rs', change: 'modified', additions: 1, deletions: 0, patch: '@@ -1,2 +4,3 @@\n+x' }]
    const threads = [{ id: 'c', thread: 't', path: 'a.rs', line: 4, author: 'bia', body: '?', at: 'x', resolved: false }]
    const data = changeShape('o/r#3', pull, files, threads)
    expect(data.files[0].firstLine).toBe(4)
    expect(data.comments[0].kind).toBe('approved')
    expect(data.comments[1].line).toBe(4)
    expect(data.author.name).toBe('bia')
    const byAgent = changeShape('o/r#3', pull, files, [{ id: 'd', path: 'a.rs', line: 4, author: 'bia', agent: 'reviewer', body: '!', at: 'x' }])
    expect(byAgent.comments[1].author).toMatchObject({ name: 'reviewer', agent: true })
    const run = pipelineShape('o/r/runs/9', { ref: 'o/r/runs/9', pipeline: 'CI', state: 'failed', head: 'h', jobs: [
      { id: '1', key: 'build', name: 'build', state: 'passed', needs: [], steps: [] },
      { id: '2', key: 'test', name: 'test', state: 'cancelled', needs: ['build'], steps: [{ name: 'x', state: 'running', started: null, finished: null }] },
    ] })
    expect(run.state).toBe('failed')
    expect(run.ref).toBe('h')
    expect(run.jobs[1].stage).toBe(1)
    expect(run.jobs[1].state).toBe('failed')
    expect(run.jobs[1].steps[0].state).toBe('running')
  })

  test('uma mudança lê as três ações do conector e o resto passa como veio', async () => {
    const asked: [string, Record<string, unknown>][] = []
    const call = async (action: string, args: Record<string, unknown>) => {
      asked.push([action, args])
      return action === 'code.files_diff' || action === 'code.review_comments' ? [] : { ref: 'x', state: 'merged' }
    }
    const change = await composed(call, 'code.change', { change: 'o/r#3' })
    expect(asked.map(([action]) => action)).toEqual(['code.pull_request', 'code.files_diff', 'code.review_comments'])
    expect((change as { state: string }).state).toBe('merged')
    expect(await composed(call, 'desk.anything', { a: 1 })).toEqual({ ref: 'x', state: 'merged' })
    await composed(call, 'tracker.issue', { key: 'K-1' })
    expect(asked.at(-1)).toEqual(['tracker.issue', { issue: 'K-1' }])
  })
})

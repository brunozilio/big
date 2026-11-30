import { describe, expect, test } from 'bun:test'
import { mockApi } from '../src/api/mock'

const fresh = () => mockApi({ tickMs: 0, delayMs: 0 })

describe('busca do tracker no mock', () => {
  test('o mock filtra a busca pelo espaço', async () => {
    const api = fresh()
    const ops = await api.call('c-jira', 'pick', { pick: 'issue', query: '', bound: 'OPS' })
    expect(ops.length).toBeGreaterThan(0)
    expect(ops.every((i) => i.key.startsWith('OPS-'))).toBe(true)
  })
})

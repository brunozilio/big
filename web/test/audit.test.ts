import { describe, expect, test } from 'bun:test'
import { SETTINGS_ROUTES } from '../src/api/settingsContract'
import { auditExport, auditFacets, auditPage, auditVerify } from '../src/api/mock/audit'
import { queryOf } from '../src/screens/settings/Audit'

describe('trilha de auditoria', () => {
  test('a consulta leva só os filtros escolhidos', () => {
    expect(SETTINGS_ROUTES.audit()).toBe('/api/admin/audit')
    expect(SETTINGS_ROUTES.audit({ agent: 'dev', from: 10, before: 5 })).toBe('/api/admin/audit?agent=dev&from=10&before=5')
    const query = queryOf({ agent: 'dev', person: '*', action: '*', from: '2026-11-01', to: '2026-11-01' })
    expect(query.agent).toBe('dev')
    expect(query.person).toBeUndefined()
    expect((query.to ?? 0) - (query.from ?? 0)).toBe(86_400_000)
  })

  test('o mock filtra por agente, pagina do mais novo e exporta em JSONL', () => {
    const first = auditPage({ agent: 'dev', limit: 5 })
    expect(first.records.every((record) => record.actor === 'dev')).toBe(true)
    expect(first.records.map((record) => record.seq)).toEqual([...first.records.map((record) => record.seq)].sort((a, b) => b - a))
    const next = auditPage({ agent: 'dev', limit: 5, before: first.next ?? 0 })
    expect(next.records[0]?.seq).toBeLessThan(first.records[4]?.seq ?? 0)
    const lines = auditExport({ agent: 'dev' }).trim().split('\n').map((line) => JSON.parse(line) as { actor: string })
    expect(lines.every((line) => line.actor === 'dev')).toBe(true)
    expect(auditFacets().actors).toContain('review')
    expect(auditVerify().broken).toBeNull()
  })
})

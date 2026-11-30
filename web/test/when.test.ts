import { describe, expect, test } from 'bun:test'
import { whenOf } from '../src/i18n/when'

const pt = (cron: string, business = false) => whenOf(cron, business, 'pt-BR', 'pt-BR')?.text ?? null

describe('cron por extenso', () => {
  test('lê os horários comuns', () => {
    expect(pt('0 9 * * *')).toBe('Todo dia às 09:00')
    expect(pt('0 9 * * 1-5')).toBe('Segunda a sexta às 09:00')
    expect(pt('0 9 * * 1-5', true)).toBe('Dias úteis às 09:00')
    expect(pt('0 9 * * *', true)).toBe('Dias úteis às 09:00')
    expect(pt('30 18 * * 5', true)).toBe('Sexta às 18:30')
    expect(pt('0 18 * * 0')).toBe('Domingo às 18:00')
    expect(pt('0 18 * * 7')).toBe('Domingo às 18:00')
    expect(pt('0 8 * * 1,3')).toBe('Segunda e quarta às 08:00')
    expect(pt('0 8 1 * *')).toBe('Dia 1 às 08:00')
    expect(pt('0 8,14 * * *')).toBe('Todo dia às 08:00 e 14:00')
    expect(pt('0 * * * *')).toBe('A cada hora')
    expect(pt('*/15 * * * *')).toBe('A cada 15 minutos')
    expect(pt('0 */2 * * *')).toBe('A cada 2 horas')
    expect(whenOf('0 18 * * 5', false, 'en', 'en-US')?.text).toBe('Friday at 06:00 PM')
    expect(whenOf('0 9 * * 1-5', true, 'es', 'es-ES')?.text).toBe('Días hábiles a las 09:00')
  })

  test('o que não dá para dizer certo fica como cron', () => {
    for (const cron of ['0 9 1 * 1', '0 9 * 12 *', '*/7 * * * *', '0 */5 * * *', '5 * * * *', '0 25 * * *', '0 9 * * 5-1', '0 9 * *', 'made']) expect(pt(cron)).toBeNull()
  })

  test('diz se os dias úteis já estão no texto', () => {
    expect(whenOf('0 9 * * *', true, 'pt-BR', 'pt-BR')?.business).toBe(true)
    expect(whenOf('0 9 * * 5', true, 'pt-BR', 'pt-BR')?.business).toBe(false)
  })
})

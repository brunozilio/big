import { afterEach, describe, expect, test } from 'bun:test'
import { cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { setApi } from '../src/api'
import { mockApi } from '../src/api/mock'
import { interpretMock, mockRoutines } from '../src/api/mock/routines'
import { emptyRoutine } from '../src/api/routines'
import { RoutinesView } from '../src/screens/settings/Routines'
import { TooltipProvider } from '../src/ui/overlay'

afterEach(() => {
  cleanup()
  setApi(null)
})

describe('rotinas', () => {
  test('o texto vira cron para confirmar, como no servidor', () => {
    expect(interpretMock('toda segunda 9h America/Sao_Paulo')).toEqual({ cron: '0 9 * * 1', zone: 'America/Sao_Paulo', businessDays: false, summary: 'Toda segunda às 09:00 (America/Sao_Paulo)' })
    expect(interpretMock('dias úteis às 10h')?.cron).toBe('0 10 * * 1-5')
    expect(interpretMock('de segunda a sexta às 18h')?.cron).toBe('0 18 * * 1-5')
    expect(interpretMock('every Monday 9am America/New_York')?.cron).toBe('0 9 * * 1')
    expect(interpretMock('cada lunes 9h America/Bogota')?.cron).toBe('0 9 * * 1')
    expect(interpretMock('toda segunda')).toBeNull()
  })

  test('editar gera a próxima versão e a anterior fica substituída', () => {
    const routines = mockRoutines(() => 1_800_000_000_000)
    const made = routines.create({ ...emptyRoutine(), workflow: 'default', cron: '0 9 * * 1' })
    const second = routines.save(made.id, 1, { ...emptyRoutine(), workflow: 'default', cron: '0 10 * * 1' })
    expect(second.version).toBe(2)
    expect(routines.versions(made.id).versions.map((v) => v.status)).toEqual(['updated', 'active'])
    expect(() => routines.save(made.id, 1, emptyRoutine())).toThrow()
  })

  test('a data de fim sai no formato do idioma de quem usa', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    setApi(api)
    const until = (await api.routines()).routines.find((routine) => routine.until !== null)?.until ?? 0
    const [year, month, day] = new Date(until).toISOString().slice(0, 10).split('-')
    const view = render(<TooltipProvider><RoutinesView /></TooltipProvider>)
    await waitFor(() => expect(view.getByText(new RegExp(`até ${day}/${month}/${year}`))).toBeTruthy())
  })

  test('a tela não mostra versão nem histórico, e editar só salva', async () => {
    setApi(mockApi({ tickMs: 0, delayMs: 0 }))
    const view = render(<TooltipProvider><RoutinesView /></TooltipProvider>)
    await waitFor(() => expect(view.getByText('Fechamento da semana')).toBeTruthy())
    expect(view.queryByText(/^v\d+$/)).toBeNull()
    expect(view.queryByRole('button', { name: 'Versões' })).toBeNull()
    fireEvent.click(view.getAllByRole('button', { name: 'Editar' })[0])
    expect(view.getByRole('button', { name: 'Salvar' })).toBeTruthy()
    expect(view.queryByText(/v\d/)).toBeNull()
  })

  test('sem quem interprete a frase, a tela pede só o cron', async () => {
    setApi({ ...mockApi({ tickMs: 0, delayMs: 0 }), routineStart: async () => ({ starters: [], interprets: false }) })
    const view = render(<TooltipProvider><RoutinesView /></TooltipProvider>)
    await waitFor(() => expect(view.getByText('Fechamento da semana')).toBeTruthy())
    fireEvent.click(view.getByRole('button', { name: 'Nova rotina' }))
    expect(view.queryByRole('button', { name: 'Interpretar' })).toBeNull()
    expect(view.getByLabelText('Cron')).toBeTruthy()
  })

  test('a tela interpreta a frase, mostra o cron e cria a rotina', async () => {
    setApi(mockApi({ tickMs: 0, delayMs: 0 }))
    const view = render(<TooltipProvider><RoutinesView /></TooltipProvider>)
    await waitFor(() => expect(view.getByText('Fechamento da semana')).toBeTruthy())
    fireEvent.click(view.getByRole('button', { name: 'Nova rotina' }))
    fireEvent.change(view.getByPlaceholderText('toda segunda 9h America/Sao_Paulo'), { target: { value: 'toda sexta às 17h' } })
    fireEvent.click(view.getByRole('button', { name: 'Interpretar' }))
    await waitFor(() => expect(view.getByDisplayValue('0 17 * * 5')).toBeTruthy())
    expect(view.getByText(/Toda sexta às 17:00/)).toBeTruthy()
    fireEvent.change(view.getByLabelText('Workflow'), { target: { value: 'default' } })
    fireEvent.change(view.getByLabelText('Nome'), { target: { value: 'Resumo da semana' } })
    fireEvent.click(view.getByRole('button', { name: 'Criar rotina' }))
    await waitFor(() => expect(view.getByText('Resumo da semana')).toBeTruthy())
  })
})

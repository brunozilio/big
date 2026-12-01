import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import type { NewConversation } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { boot, chooseGroup, getState, stop } from '../src/api/store'
import { List } from '../src/screens/talk/List'
import { TooltipProvider } from '../src/ui/overlay'

async function started() {
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  setApi(api)
  await act(async () => {
    await boot(api)
  })
  return api
}

const shown = () => render(<MemoryRouter><TooltipProvider><List active={null} onOpen={() => undefined} onNew={() => undefined} onPalette={() => undefined} /></TooltipProvider></MemoryRouter>)

beforeEach(() => localStorage.clear())
afterEach(() => {
  cleanup()
  stop()
  setApi(null)
})

describe('grupo', () => {
  test('a barra lateral mostra o grupo escolhido, troca de grupo e guarda a escolha', async () => {
    await started()
    shown()
    const trigger = screen.getByRole('button', { name: 'Grupo: Loja' })
    expect(screen.getAllByRole('listitem').length).toBeGreaterThan(0)
    fireEvent.keyDown(trigger, { key: 'Enter' })
    const menu = await screen.findByRole('menu')
    expect(within(menu).getAllByRole('menuitem').map((one) => one.textContent)).toEqual(['LLoja', 'EEngenharia', 'PPessoal', 'Gerenciar grupos'])
    fireEvent.click(within(menu).getByRole('menuitem', { name: /Engenharia/ }))
    await waitFor(() => expect(screen.getByRole('button', { name: 'Grupo: Engenharia' })).toBeTruthy())
    expect(screen.queryAllByRole('listitem')).toEqual([])
    expect(localStorage.getItem('inGroup')).toBe('group:g-engenharia')
  })

  test('a conversa segue o grupo sem escolher aplicação', async () => {
    const api = await started()
    act(() => chooseGroup('group:g-loja'))
    const first: NewConversation = { agent: null, first: { inGroup: getState().inGroup, text: 'oi', model: '', effort: 'medium', attachments: [] } }
    const made = await api.startConversation(first)
    expect(made.inGroup).toBe('group:g-loja')
    const item = await api.createItem({ ...first.first, text: 'Corrigir o botão' })
    expect(item.application?.name).toBe('Checkout')
  })
})

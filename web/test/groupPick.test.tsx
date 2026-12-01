import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import type { Application, NewConversation } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { boot, chooseGroup, getState, refreshOwnGroups, stop } from '../src/api/store'
import { List } from '../src/screens/talk/List'
import { ApplicationEditor } from '../src/screens/settings/ApplicationEditor'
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

describe('logo e aplicação do grupo', () => {
  test('o logo guardado no grupo aparece na barra lateral', async () => {
    const api = await started()
    await api.setGroupLogo('g-loja', 'data:image/png;base64,AA==')
    act(() => refreshOwnGroups())
    const view = shown()
    await waitFor(() => expect(view.container.querySelector('img')?.getAttribute('src')).toBe('data:image/png;base64,AA=='))
  })

  test('a aplicação muda de grupo no editor', async () => {
    await started()
    const application = getState().applications?.[0] ?? null
    const saved: Application[] = []
    const view = render(<MemoryRouter><TooltipProvider><ApplicationEditor application={application} onSaved={(one) => saved.push(one)} /></TooltipProvider></MemoryRouter>)
    fireEvent.keyDown(await view.findByRole('combobox', { name: 'Grupo' }), { key: 'Enter' })
    fireEvent.keyDown(await view.findByRole('option', { name: /Engenharia/ }), { key: 'Enter' })
    fireEvent.click(view.getByText('Salvar'))
    await waitFor(() => expect(saved[0]?.inGroup).toBe('group:g-engenharia'))
    expect(getState().applications?.find((one) => one.id === application?.id)?.inGroup).toBe('group:g-engenharia')
  })
})

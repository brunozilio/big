import { afterEach, describe, expect, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { api, setApi } from '../src/api'
import type { NewItem as NewItemInput } from '../src/api/contract'
import { mockApi } from '../src/api/mock'
import { boot, stop } from '../src/api/store'
import { chosenBranches, NewItem } from '../src/screens/items/NewItem'
import { TooltipProvider } from '../src/ui/overlay'

afterEach(() => {
  cleanup()
  stop()
  setApi(null)
})


async function chooseApplication(view: ReturnType<typeof render>, name: string) {
  fireEvent.keyDown(await view.findByRole('button', { name: 'Adicionar' }), { key: 'Enter' })
  fireEvent.click(await view.findByRole('menuitem', { name: 'Selecionar aplicação' }))
  fireEvent.click(await within(await view.findByRole('dialog', { name: 'Aplicação' })).findByRole('button', { name }))
  await view.findByRole('button', { name: `Aplicação: ${name}` })
}

describe('branch no composer', () => {
  test('só os repositórios com branch escolhida contam', () => {
    const places = [{ id: 'a', name: 'web' }, { id: 'b', name: 'api' }]
    expect(chosenBranches({}, places)).toEqual([])
    expect(chosenBranches({ a: ' dev ', b: 'dev' }, places)).toEqual(['dev'])
    expect(chosenBranches({ a: 'dev', b: 'main' }, places)).toEqual(['dev', 'main'])
  })

  test('a branch não aparece sozinha; sai do botão de adicionar e vai para o item', async () => {
    const base = mockApi({ tickMs: 0, delayMs: 0 })
    const created: NewItemInput[] = []
    const spy = { ...base, createItem: (input: NewItemInput) => (created.push(input), base.createItem(input)) }
    setApi(spy)
    await act(async () => {
      await boot(spy)
    })
    const view = render(<MemoryRouter><TooltipProvider><NewItem onStart={(draft) => api().createItem(draft).then(() => undefined)} /></TooltipProvider></MemoryRouter>)
    await chooseApplication(view, 'Checkout')
    expect(view.queryByRole('button', { name: /Branch base/ })).toBeNull()
    fireEvent.keyDown(await view.findByRole('button', { name: 'Adicionar' }), { key: 'Enter' })
    fireEvent.click(await view.findByRole('menuitem', { name: 'Selecionar branch' }))
    await view.findByRole('dialog', { name: 'Selecionar branch' })
    const lists = await view.findAllByRole('button', { name: /develop/ })
    for (const button of lists) fireEvent.click(button)
    fireEvent.click(view.getByRole('button', { name: 'Fechar' }))
    expect(await view.findByRole('button', { name: 'Branch base: develop' })).toBeTruthy()
    fireEvent.change(view.getByLabelText('Mensagem'), { target: { value: 'Ajustar frete' } })
    fireEvent.keyDown(view.getByLabelText('Mensagem'), { key: 'Enter' })
    await waitFor(() => expect(created.length).toBe(1))
    expect(Object.values(created[0].git ?? {}).map((g) => g.base)).toEqual(lists.map(() => 'develop'))
  })

  test('a proposta escolhida vira um chip no composer, troca pelo mesmo chip e sai pelo x', async () => {
    const base = mockApi({ tickMs: 0, delayMs: 0 })
    setApi(base)
    await act(async () => {
      await boot(base)
    })
    const view = render(<MemoryRouter><TooltipProvider><NewItem onStart={(draft) => api().createItem(draft).then(() => undefined)} /></TooltipProvider></MemoryRouter>)
    await chooseApplication(view, 'Checkout')
    fireEvent.keyDown(await view.findByRole('button', { name: 'Adicionar' }), { key: 'Enter' })
    fireEvent.click(await view.findByRole('menuitem', { name: 'Importar proposta' }))
    const panel = await view.findByRole('dialog', { name: 'Importar proposta' })
    const [first] = await within(panel).findAllByRole('button', { name: /#42/ })
    fireEvent.click(first)
    const chip = await view.findByRole('button', { name: /^Importar proposta: .+#42$/ })
    expect(view.queryByRole('menuitem', { name: 'Selecionar branch' })).toBeNull()
    expect(view.getByLabelText('Mensagem').getAttribute('placeholder')).toBe('O que precisa ser feito?')
    fireEvent.click(chip)
    expect(await view.findByRole('dialog', { name: 'Importar proposta' })).toBeTruthy()
    fireEvent.keyDown(view.getByPlaceholderText(/Buscar proposta/), { key: 'Escape' })
    fireEvent.click(view.getByRole('button', { name: /^Remover .+#42$/ }))
    await waitFor(() => expect(view.queryByRole('button', { name: /^Importar proposta: / })).toBeNull())
    fireEvent.click(view.getByRole('button', { name: 'Remover Checkout' }))
    await waitFor(() => expect(view.queryByRole('button', { name: 'Aplicação: Checkout' })).toBeNull())
  })
})

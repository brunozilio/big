import { afterEach, beforeEach, describe, expect, setDefaultTimeout, test } from 'bun:test'
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router-dom'
import { setApi } from '../src/api'
import { isLiveEvent } from '../src/api/guards'
import { mockApi } from '../src/api/mock'
import { boot } from '../src/api/store'
import { mentionsIn, piecesOf } from '../src/chat/mentions'
import { grouped, shown } from '../src/screens/talk/inbox'
import { Talk, type TalkRoute } from '../src/screens/talk/Talk'
import { TooltipProvider } from '../src/ui/overlay'

const realFetch = globalThis.fetch
const reached: string[] = []
const wait = { timeout: 12_000 }

setDefaultTimeout(30_000)

beforeEach(() => {
  reached.length = 0
  globalThis.fetch = (async (path: string) => {
    reached.push(String(path))
    return new Response('{}', { status: 500 })
  }) as typeof fetch
})

afterEach(() => {
  setApi(null)
  cleanup()
  globalThis.fetch = realFetch
})

async function started() {
  const api = mockApi({ tickMs: 0, delayMs: 0 })
  setApi(api)
  await act(() => boot(api))
  return api
}

const went: string[] = []
const nav = { home: () => undefined, create: () => went.push('new'), conversation: (id: string) => went.push(id), item: (id: string) => went.push(`item ${id}`), connect: () => undefined, palette: () => undefined }

function shownAt(route: Partial<TalkRoute>) {
  went.length = 0
  return render(<MemoryRouter><TooltipProvider><Talk route={{ conversation: null, item: null, step: null, fresh: false, ...route }} nav={nav} /></TooltipProvider></MemoryRouter>)
}

describe('conversas', () => {
  test('a lista junta agentes, grupos e tarefas, e abre cada uma no lugar dela', async () => {
    await started()
    const view = shownAt({})
    fireEvent.click(await view.findByRole('button', { name: /Lançamento de março/ }, wait))
    fireEvent.click(view.getByRole('button', { name: /Checkout com Pix.*APP-226/ }))
    expect(went[0]).toBe('g-launch')
    expect(went[1]).toMatch(/^item \d+$/)
    const sections = [...view.container.querySelectorAll('section')].map((one) => one.getAttribute('aria-label'))
    expect(sections).toEqual(['Com você', 'Em andamento', 'Conversas', 'Entregue'])
    fireEvent.click(view.getByRole('button', { name: /^Com você/ }))
    expect(view.getByRole('button', { name: /^Com você/ }).getAttribute('aria-expanded')).toBe('false')
    expect(localStorage.getItem('talk.closed')).toBe('["you"]')
    localStorage.removeItem('talk.closed')
    expect(reached).toEqual([])
  })

  test('cada conversa fica em uma seção só, pelo que ela espera', async () => {
    const api = await started()
    const inbox = await api.inbox()
    const groups = grouped(inbox, { query: '', archived: false })
    const ids = groups.flatMap((one) => one.rows.map((row) => row.id))
    expect(new Set(ids).size).toBe(ids.length)
    expect(ids.length).toBe(inbox.conversations.filter((one) => !one.archived).length)
    expect(groups[0]).toMatchObject({ section: null, rows: [{ id: 'c-reno' }] })
    expect(groups.find((one) => one.section?.key === 'you')?.rows.map((one) => one.id)).toContain('g-launch')
    expect(groups.find((one) => one.section?.key === 'talk')?.rows.map((one) => one.id)).toContain('g-close')
  })

  test('a largura da lista muda pelo separador, respeita os limites e fica guardada', async () => {
    await started()
    localStorage.removeItem('talk.width')
    const view = shownAt({})
    const bar = view.getByRole('separator', { name: 'Largura da lista' })
    fireEvent.pointerDown(bar, { button: 0, clientX: 340, pointerId: 1 })
    fireEvent.pointerMove(bar, { clientX: 440, pointerId: 1 })
    fireEvent.pointerUp(bar, { clientX: 440, pointerId: 1 })
    expect(bar.getAttribute('aria-valuenow')).toBe('440')
    expect(localStorage.getItem('talk.width')).toBe('440')
    fireEvent.keyDown(bar, { key: 'End' })
    fireEvent.keyDown(bar, { key: 'ArrowRight' })
    expect(bar.getAttribute('aria-valuenow')).toBe('900')
    fireEvent.doubleClick(bar)
    expect(bar.getAttribute('aria-valuenow')).toBe('340')
    localStorage.removeItem('talk.width')
  })

  test('a conversa mostra as mensagens, e a escolha respondida fica marcada', async () => {
    const api = await started()
    const view = shownAt({ conversation: 'g-launch' })
    fireEvent.click(await view.findByRole('button', { name: 'Formal' }, wait))
    await waitFor(async () => {
      const { messages } = await api.thread('g-launch')
      expect(messages.flatMap((one) => one.blocks).find((block) => block.type === 'choice')).toMatchObject({ answer: 'formal' })
    }, wait)
    expect(reached).toEqual([])
  })

  test('a tarefa abre com as mesmas etapas e a conversa dela como primeira entrada', async () => {
    const api = await started()
    const item = (await api.items()).find((one) => one.origin?.key === 'APP-242' || !one.doneAt)
    if (!item) throw new Error('o mock precisa de uma tarefa')
    const view = shownAt({ item: item.id })
    const steps = await view.findByRole('list', { name: 'Etapas' }, wait)
    expect(steps.querySelectorAll('button').length).toBe(item.steps.length + 1)
    expect(steps.querySelector('button')?.textContent).toBe('Conversa')
    expect(reached).toEqual([])
  })

  test('um pedido claro abre a tarefa sozinho; uma pergunta só conversa', async () => {
    const api = await started()
    const first = { text: 'Corrige o botão de login', model: 'claude-opus', effort: 'medium' as const, attachments: [] }
    const made = await api.startConversation({ members: [], title: null, first })
    expect(made.task).toBe(made.items[0] ?? null)
    expect(made.task).not.toBeNull()
    const asked = await api.startConversation({ members: [], title: null, first: { ...first, text: 'Como foi a semana?' } })
    expect(asked.items).toEqual([])
    const iris = await api.startConversation({ members: ['ag-iris'], title: null, first: { ...first, text: 'Oi' } })
    await api.say(iris.id, { text: 'Cria tarefas para ajustar o CEP e outra para remover o banner', model: 'claude-opus', effort: 'medium', attachments: [], mentions: [] })
    expect((await api.thread(iris.id)).conversation).toMatchObject({ task: null, items: { length: 2 } })
  })

  test('a conversa com sessão abre a conversa dela e as tarefas abertas nela', async () => {
    const api = await started()
    const item = (await api.items()).find((one) => one.origin?.key === 'APP-240')
    const inbox = await api.inbox()
    const own = inbox.conversations.find((one) => one.task === item?.id)
    if (!item || !own) throw new Error('o mock precisa dessa tarefa')
    const talk = { ...own, id: 't-x', title: 'Lume', task: null, says: false, session: `s-${item.id}`, items: [item.id], origin: null }
    setApi({ ...api, inbox: async () => ({ ...inbox, conversations: [talk] }) })
    await act(() => boot({ ...api, inbox: async () => ({ ...inbox, conversations: [talk] }) }))
    const view = shownAt({ conversation: 't-x' })
    expect(await view.findByRole('log', undefined, wait)).toBeTruthy()
    expect(view.getAllByText(item.title).length).toBeGreaterThan(0)
    expect(reached).toEqual([])
  })

  test('no grupo só responde quem foi chamado', async () => {
    const api = await started()
    const before = (await api.thread('g-close')).messages.length
    const message = { text: 'Bom dia', model: null, effort: 'medium' as const, attachments: [], mentions: [] as string[] }
    await api.say('g-close', message)
    expect((await api.thread('g-close')).messages.length).toBe(before + 1)
    await api.say('g-close', { ...message, text: '@Zeca e aí?', mentions: ['ag-zeca'] })
    await waitFor(async () => expect((await api.thread('g-close')).messages.at(-1)?.author).toBe('ag-zeca'), wait)
  })

  test('arquivar vale para conversa e só para tarefa entregue', async () => {
    const api = await started()
    expect((await api.changeConversation('c-nilo', { archived: true })).archived).toBe(true)
    const inbox = await api.inbox()
    expect(shown(inbox, { query: '', archived: true }).some((one) => one.id === 'c-nilo')).toBe(true)
    const open = (await api.items()).find((one) => one.group !== 'delivered')
    const own = inbox.conversations.find((one) => one.task === open?.id)
    await expect(api.changeConversation(own?.id ?? '', { archived: true })).rejects.toThrow()
  })

  test('a menção é reconhecida pelo nome inteiro, com ou sem acento', () => {
    const all = [{ id: 'a', name: 'Lia Torres' }, { id: 'b', name: 'Íris' }]
    expect(mentionsIn('@Lia e @Liana', all)).toEqual(['a'])
    expect(piecesOf('oi @Íris, tudo?', ['Íris']).map((one) => one.mention)).toEqual([false, true, false])
  })

  test('os avisos ao vivo de conversa são validados', async () => {
    const api = await started()
    const { conversations } = await api.inbox()
    expect(isLiveEvent({ type: 'conversation', conversation: conversations[0] })).toBe(true)
    expect(isLiveEvent({ type: 'conversation', conversation: { id: 'x' } })).toBe(false)
    expect(isLiveEvent({ type: 'conversation.message', message: { id: 'm', conversation: 'c', author: 'a', blocks: [] } })).toBe(true)
  })
})

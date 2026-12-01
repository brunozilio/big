import type { Conversation, ConversationMessage, Item, TalkBlock } from '../../contract'
import { now } from '../../clock'
import { contact, member } from './people'
import { RENO_REVIEW } from './scripts'
import { finished, turnBlock } from './turns'

const MINUTE = 60_000
const ago = (minutes: number) => new Date(now() - minutes * MINUTE).toISOString()

let made = 0

export function message(conversation: string, author: string, blocks: TalkBlock[], at = new Date(now()).toISOString()): ConversationMessage {
  made += 1
  return { id: `m-${made}`, conversation, author, at, blocks }
}

const text = (said: string): TalkBlock => ({ type: 'text', text: said })

type Line = [author: string, minutes: number, blocks: TalkBlock[]]

interface Seed {
  id: string
  title?: string
  members: string[]
  unread?: number
  pinned?: boolean
  muted?: boolean
  archived?: boolean
  messages: () => Line[]
}

const SEEDS: Seed[] = [
  {
    id: 'c-reno',
    members: ['ag-reno'],
    pinned: true,
    unread: 1,
    messages: () => [
      ['you', 64, [text('Revisa o contrato da gráfica antes da reunião das 16h?')]],
      ['ag-reno', 62, [turnBlock('ag-reno', finished('ag-reno', RENO_REVIEW, ago(62)), false)]],
    ],
  },
  {
    id: 'g-launch',
    title: 'Lançamento de março',
    members: ['ag-lume', 'ag-mel', 'p-caio', 'p-lia'],
    unread: 3,
    messages: () => [
      ['p-lia', 190, [text('@Lume compara nossos preços com os dos três maiores concorrentes?')]],
      ['ag-lume', 186, [
        { type: 'card', title: 'Plano mensal', rows: [{ label: 'Norte', value: 'R$ 129' }, { label: 'Vértice', value: 'R$ 149' }, { label: 'Plana', value: 'R$ 99' }], total: { label: 'Nosso', value: 'R$ 119' } },
        text('Ficamos no meio da faixa. Só a Plana cobra menos, e não inclui suporte.'),
      ]],
      ['p-caio', 41, [text('Boa. @Mel escreve o anúncio com isso?')]],
      ['ag-mel', 38, [{ type: 'choice', question: 'Qual tom para o anúncio?', answer: null, options: [{ value: 'direto', label: 'Direto' }, { value: 'próximo', label: 'Próximo' }, { value: 'formal', label: 'Formal' }] }]],
    ],
  },
  {
    id: 'c-nilo',
    members: ['ag-nilo'],
    messages: () => [
      ['you', 320, [text('Toda sexta às 17h me manda a agenda da semana seguinte')]],
      ['ag-nilo', 319, [{ type: 'notice', text: 'Nova rotina "Agenda da semana"', icon: 'clock' }, text('Combinado. Sexta às 17h eu mando os compromissos e o que ainda está sem confirmação.')]],
    ],
  },
  {
    id: 'c-weekly',
    members: ['w-weekly'],
    archived: true,
    messages: () => [['w-weekly', 560, [{ type: 'card', title: 'Semana de 24 a 28 de novembro', rows: [{ label: 'Novos clientes', value: '17' }], total: { label: 'Receita', value: 'R$ 84 mil' } }]]],
  },
  {
    id: 'g-close',
    title: 'Fechamento',
    members: ['ag-zeca', 'p-davi'],
    muted: true,
    messages: () => [
      ['p-davi', 2980, [text('@Zeca como ficou novembro?')]],
      ['ag-zeca', 2976, [text('Fechou 4% acima do previsto. Falta só a nota da gráfica.')]],
    ],
  },
]

const TALKS: Record<string, { people: string[]; lines: Line[] }> = {
  'APP-242': { people: ['p-davi'], lines: [['p-davi', 12, [text('Acontece só com valor acima de R$ 1.000.')]]] },
}

export interface Held {
  conversation: Conversation
  messages: ConversationMessage[]
}

function heldOf(base: Pick<Conversation, 'id' | 'title' | 'group' | 'origin' | 'items' | 'task'>, people: string[], lines: Line[], more: Partial<Conversation> = {}): Held {
  const messages = lines.map(([author, minutes, blocks]) => message(base.id, author, blocks, ago(minutes)))
  const last = messages.at(-1) ?? null
  const members = [member('you', base.group), ...people.map((id) => member(id, base.group))]
  return { messages, conversation: { ...base, session: null, says: true, members, last, unread: 0, muted: false, pinned: false, archived: false, updatedAt: last?.at ?? ago(0), ...more } }
}

export function seeded(): Held[] {
  return SEEDS.map(({ id, title, members, messages, unread = 0, pinned = false, muted = false, archived = false }) => {
    const group = members.length > 1
    return heldOf({ id, group, origin: null, task: null, items: [], title: title ?? contact(members[0] ?? '').name }, members, messages(), { unread, pinned, muted, archived })
  })
}

export function ofItem(item: Item, at: number): Held {
  const since = item.doneAt ? 1300 + at * 90 : at * at * 3 + 2
  const talk = item.origin ? TALKS[item.origin.key] : undefined
  const card: Line = ['ag-iris', since + 4, [{ type: 'item', item: item.id, title: item.title }]]
  return heldOf({ id: `t-${item.id}`, title: item.title, group: false, origin: item.origin, task: item.id, items: [item.id] }, ['ag-iris', ...(talk?.people ?? [])], [card, ...(talk?.lines ?? [])], { updatedAt: ago(since) })
}

import type { AgentShape, Contact, Member } from '../../contract'

const agent = (id: string, name: string, about: string, shape: AgentShape, color: string): Contact => ({
  id, name, about, kind: 'agent', agent: true, avatar: { kind: 'agent', shape, color },
})

const person = (id: string, name: string, about: string): Contact => ({ id, name, about, kind: 'person', agent: false, avatar: null })

export const YOU: Contact = { ...person('you', 'Bia Ramos', 'Produto'), you: true }

export const CONTACTS: Contact[] = [
  YOU,
  agent('ag-reno', 'Reno', 'Revisa contratos e propostas', 'triangle', '#4fb39c'),
  agent('ag-lume', 'Lume', 'Pesquisa e resume', 'circle', '#ef6c2f'),
  agent('ag-nilo', 'Nilo', 'Cuida da agenda', 'cloud', '#f0a235'),
  agent('ag-tato', 'Tato', 'Responde clientes', 'squircle', '#8b5cf6'),
  agent('ag-zeca', 'Zeca', 'Fecha números do mês', 'pill', '#3b82f6'),
  agent('ag-mel', 'Mel', 'Escreve e revisa textos', 'drop', '#e94b9b'),
  agent('ag-iris', 'Íris', 'Desenvolve e testa', 'hexagon', '#1c7ed6'),
  person('p-caio', 'Caio Prado', 'Comercial'),
  person('p-lia', 'Lia Torres', 'Operações'),
  person('p-davi', 'Davi Nunes', 'Financeiro'),
]

const WORKFLOWS: Contact[] = [
  { id: 'w-weekly', name: 'Relatório semanal', about: 'Toda segunda às 9h', kind: 'workflow', agent: false, avatar: { kind: 'icon', icon: 'analytics', color: '#0d9488' } },
]

export function contact(id: string): Contact {
  return [...CONTACTS, ...WORKFLOWS].find((one) => one.id === id) ?? person(id, id, '')
}

export function member(id: string, group: boolean): Member {
  const found = contact(id)
  return { contact: found, replies: found.agent && group ? 'mention' : null }
}

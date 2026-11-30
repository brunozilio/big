import { describe, expect, test } from 'bun:test'
import type { Connections, Item, ItemStep } from '../src/api/contract'
import { parsePlan, structured } from '../src/chat/planDoc'
import type { PlanSectionPlugin } from '../src/plugins/registry'
import { planDestination } from '../src/screens/items/ItemModal'

const text = `# Login com SSO

**Contexto**: o login só aceita senha.

## Abordagem
1. Criar o provedor \`saml\`
2. Ligar a rota de callback
   com teste de integração

## Arquivos críticos
- \`crates/server/src/sign_in.rs\` — rota nova
- web/src/screens/Login.tsx

## Riscos
- Sessões antigas expiram

## Verificação
- \`cargo nextest run -p server\`

\`\`\`
## não é seção
\`\`\``

const known: PlanSectionPlugin[] = [
  { id: 'why', matches: (heading) => heading === 'Contexto' },
  { id: 'parts', matches: (heading) => heading === 'Partes', nested: true },
]

describe('plano estruturado', () => {
  test('sem módulo nenhum, as seções saem pelo título, com os itens', () => {
    const doc = parsePlan(text, [])
    expect(doc.title).toBe('Login com SSO')
    expect(doc.intro).toBe('**Contexto**: o login só aceita senha.')
    expect(doc.sections.map((s) => s.heading)).toEqual(['Abordagem', 'Arquivos críticos', 'Riscos', 'Verificação'])
    expect(doc.sections.every((s) => s.known === null)).toBe(true)
    expect(doc.sections[0].items).toEqual(['Criar o provedor `saml`', 'Ligar a rota de callback\ncom teste de integração'])
    expect(doc.sections[3].body).toContain('## não é seção')
    expect(structured(doc)).toBe(true)
  })

  test('um módulo reconhece a seção pelo título, até em negrito na mesma linha, e guarda os títulos de dentro', () => {
    const doc = parsePlan(`${text.split('\n\n').slice(0, 2).join('\n\n')}\n\n## Partes\n### Uma\nA.\n\n### Outra\nB.`, known)
    expect(doc.sections.map((s) => [s.heading, s.known?.id])).toEqual([['Contexto', 'why'], ['Partes', 'parts']])
    expect(doc.sections[0].body).toBe('o login só aceita senha.')
    expect(doc.sections[1].body).toBe('### Uma\nA.\n\n### Outra\nB.')
  })

  test('texto sem seções fica como markdown', () => {
    expect(structured(parsePlan('Só um parágrafo.', []))).toBe(false)
  })
})

const stepOf = (id: string, extra: Partial<ItemStep> = {}): ItemStep => ({ id, label: id, icon: 'sCode', state: 'pending', attempts: 0, seconds: 0, ...extra })
const itemWith = (steps: ItemStep[], origin: Item['origin'] = null) => ({ origin, steps }) as Item

describe('destino do plano', () => {
  const listed = { connections: [{ id: 'c', capabilities: ['tracker'] }], providers: [] } as unknown as Connections
  const steps = [stepOf('plan', { state: 'waiting_human' }), stepOf('ticket', { requires: 'tracker', provider: 'Tracker', logo: '<svg/>' }), stepOf('develop')]

  test('a próxima etapa que cria a issue dá nome ao botão', () => {
    expect(planDestination(itemWith(steps), 'plan', listed)).toEqual({ name: 'Tracker', logo: '<svg/>' })
  })

  test('sem etapa de issue, com issue já ligada ou com a issue já criada, só aprova', () => {
    expect(planDestination(itemWith([steps[0], steps[2]]), 'plan', listed)).toBeNull()
    expect(planDestination(itemWith(steps, { connection: 'c', key: 'K-1', kind: 'issue' } as Item['origin']), 'plan', listed)).toBeNull()
    expect(planDestination(itemWith(steps, { connection: null, key: 'feat/x', kind: 'branch' } as unknown as Item['origin']), 'plan', listed)).not.toBeNull()
    expect(planDestination(itemWith([steps[0], { ...steps[1], state: 'passed' }]), 'plan', listed)).toBeNull()
  })
})

describe('o modal acompanha o workflow', () => {
  test('quem olhava a etapa atual vai para a próxima quando ela começa', async () => {
    const { followed } = await import('../src/screens/items/ItemModal')
    expect(followed('plan', 'ticket', 'plan')).toBe('ticket')
    expect(followed('plan', 'ticket', 'review')).toBeNull()
    expect(followed('plan', 'plan', 'plan')).toBeNull()
    expect(followed('plan', null, 'plan')).toBeNull()
  })
})

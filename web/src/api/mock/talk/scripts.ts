import type { AskQuestion, AskResponse, ToolCall, ToolKind } from '../../contract'
import { drawn } from '../marks'

const LOGOS = { jira: drawn('jira'), github: drawn('github') }

export type ScriptCall = Pick<ToolCall, 'kind' | 'title' | 'tag' | 'logo' | 'input' | 'output'> & { ms: number }

export interface Script {
  rounds: { think?: string[]; calls?: ScriptCall[] }[]
  answer: string
  pause?: string
}

export interface Pause {
  asks: { type: 'ask'; questions: AskQuestion[] } | { type: 'permission'; tool: string; detail: string }
  then(response: AskResponse): Script
}

const call = (kind: ToolKind, title: string, tag: string, ms: number, output?: string, more: Partial<ScriptCall> = {}): ScriptCall => ({ kind, title, tag, ms, output, ...more })
const script = (think: string[], calls: ScriptCall[], answer: string, pause?: string): Script => ({ rounds: [{ think, ...(calls.length ? { calls } : {}) }], answer, pause })

const allowed = (response: AskResponse) => response.kind === 'permission' && response.decision !== 'denied'
const first = (response: AskResponse) => (response.kind === 'ask' ? (response.answers[0] ?? '') : '')

function advert(tone: string): Script {
  const texts: Record<string, string> = {
    direto: '**Seu time pronto por R$ 119 por mês.** Suporte incluído, sem fidelidade. Comece hoje.',
    próximo: '**A gente cuida do trabalho chato, você cuida do seu cliente.** Por R$ 119 por mês, com gente de verdade no suporte.',
    formal: '**Plano mensal a R$ 119, com suporte incluído.** Contratação sem fidelidade e ativação no mesmo dia.',
  }
  const text = texts[tone.trim().toLowerCase()] ?? texts.direto
  return script(
    [`Tom escolhido: ${tone.trim().toLowerCase() || 'direto'}. O preço e o suporte são o que nos diferencia.`],
    [
      call('read', 'Leu a comparação de preços da Lume', 'conversa', 240, 'Norte R$ 129 · Vértice R$ 149 · Plana R$ 99 · Nosso R$ 119'),
      call('read', 'Leu guia-de-voz.md', 'arquivo', 180, 'Frases curtas. Nada de superlativo. Sempre dizer o preço.'),
      call('edit', 'Escreveu anuncio-marco.md', 'arquivo', 1300, text?.replaceAll('**', '')),
    ],
    `Ficou assim:\n\n${text}\n\nSalvei em anuncio-marco.md. Se quiser, faço uma versão menor para o feed.`,
  )
}

export const PAUSES: Record<string, Pause> = {
  'reno-send': {
    asks: { type: 'permission', tool: 'E-mail', detail: 'Enviar contrato-grafica-v3.pdf para Caio Prado' },
    then: (response) => allowed(response)
      ? { rounds: [{ calls: [call('call', 'Enviou contrato-grafica-v3.pdf para Caio Prado', 'e-mail', 1600, 'Para: Caio Prado\nAssunto: Contrato da gráfica, ajustes na multa e no foro\nAnexo: contrato-grafica-v3.pdf')] }], answer: 'Enviei para o Caio a versão com a multa em 10% e o foro em São Paulo. Aviso aqui quando ele responder.' }
      : { rounds: [], answer: 'Certo, não enviei. A versão ajustada está salva em contrato-grafica-v3.pdf.' },
  },
  'tato-reply': {
    asks: { type: 'permission', tool: 'Caixa de atendimento', detail: 'Responder o chamado 4182, de Padaria Aurora' },
    then: (response) => allowed(response)
      ? { rounds: [{ calls: [call('call', 'Respondeu o chamado 4182', 'atendimento', 1200, 'Olá! A segunda via foi enviada para o e-mail do cadastro. O vencimento passou para sexta, sem multa.')] }], answer: 'Respondi o chamado 4182. Os outros dois não dependem de você.' }
      : { rounds: [], answer: 'Certo, a resposta ficou como rascunho no chamado 4182.' },
  },
  'nilo-book': {
    asks: { type: 'permission', tool: 'Agenda', detail: 'Marcar "Reunião" na terça, das 15h às 15h30' },
    then: (response) => allowed(response)
      ? { rounds: [{ calls: [call('call', 'Criou o compromisso', 'agenda', 900, 'Reunião · terça · 15h00 às 15h30')] }], answer: 'Marcado para terça, das 15h às 15h30. O convite já foi.' }
      : { rounds: [], answer: 'Certo, não marquei nada. Quarta às 10h também está livre, se preferir.' },
  },
  'mel-tone': {
    asks: { type: 'ask', questions: [{ question: 'Qual tom para o texto?', header: 'Tom', multiSelect: false, options: [{ label: 'Direto', description: 'Preço e o que está incluído' }, { label: 'Próximo', description: 'Como quem conversa' }, { label: 'Formal' }] }] },
    then: (response) => advert(first(response)),
  },
}

export const RENO_REVIEW: Script = {
  rounds: [
    { think: ['A reunião é às 16h, então começo pelo que muda dinheiro ou prazo.'] },
    { calls: [
      call('search', 'Procurou o contrato da gráfica', 'arquivos', 640, 'contrato-grafica-v2.pdf'),
      call('read', 'Leu contrato-grafica-v2.pdf', 'arquivo', 2400, '14 páginas\nCláusula 7: multa de 30% do valor restante\nCláusula 12: foro de Lisboa'),
      call('read', 'Leu modelo-fornecedor.docx', 'arquivo', 1100, 'Cláusula 7: multa de até 10%\nCláusula 12: foro de São Paulo'),
    ] },
    { think: ['O restante bate com o modelo. Só a multa e o foro precisam mudar.'] },
    { calls: [call('edit', 'Ajustou as cláusulas 7 e 12', 'arquivo', 1800, 'contrato-grafica-v3.pdf')] },
  ],
  answer: 'Duas cláusulas fogem do modelo: a **multa** está em 30% e o **foro** é em Lisboa. Ajustei as duas e posso mandar a nova versão para o Caio.',
  pause: 'reno-send',
}

interface Rule {
  when: RegExp
  play(topic: string): Script
}

const RENO: Rule[] = [
  { when: /multa|rescis/i, play: () => script(['A multa está na cláusula 7.'], [call('read', 'Leu a cláusula 7 de contrato-grafica-v3.pdf', 'arquivo', 900, 'Multa de 10% sobre o valor restante, com aviso de 30 dias.')], 'Na versão ajustada a multa é de 10% do valor restante, com aviso de 30 dias. Na original era 30%, sem aviso.') },
  { when: /envia|manda|encaminh/i, play: () => script(['Preciso da última versão antes de enviar.'], [call('search', 'Procurou a última versão', 'arquivos', 500, 'contrato-grafica-v3.pdf'), call('read', 'Conferiu contrato-grafica-v3.pdf', 'arquivo', 1200, 'Cláusulas 7 e 12 ajustadas')], 'A versão 3 está pronta para sair.', 'reno-send') },
  { when: /contrato|proposta|cl[aá]usula|revis/i, play: () => RENO_REVIEW },
  { when: /./, play: (topic) => script(['Vou ver se isso aparece em algum contrato vigente.'], [call('search', `Procurou "${topic}" nos contratos`, 'arquivos', 900, '12 contratos vigentes, nenhum trecho com esse assunto'), call('read', 'Leu contratos-vigentes.csv', 'arquivo', 400, '12 linhas')], `Procurei "${topic}" nos 12 contratos vigentes e nenhum trata disso. Se me mandar o documento, eu leio e aponto o que foge do modelo.`) },
]

const LUME: Rule[] = [
  { when: /pre[cç]o|concorrent|compar/i, play: () => script(
    ['Comparo o plano mensal, que é o que os três vendem.', 'A página da Plana mudou desde a última vez.'],
    [
      call('search', 'Pesquisou planos da Norte, Vértice e Plana', 'web', 1400, '3 páginas de preço'),
      call('read', 'Leu a página de preços da Norte', 'web', 900, 'Mensal R$ 129, suporte por chat'),
      call('read', 'Leu a página de preços da Vértice', 'web', 800, 'Mensal R$ 149, suporte por telefone'),
      call('read', 'Leu a página de preços da Plana', 'web', 1100, 'Mensal R$ 99, suporte à parte por R$ 39'),
    ],
    'O nosso plano de R$ 119 continua no meio da faixa:\n\n- Plana: R$ 99, mas o suporte custa mais R$ 39\n- Norte: R$ 129\n- Vértice: R$ 149\n\nCom suporte incluído, somos os mais baratos dos quatro.',
  ) },
  { when: /resum/i, play: () => script(['Leio a conversa inteira e separo o que já foi decidido.'], [call('read', 'Leu as mensagens desta conversa', 'conversa', 1200, '41 mensagens desde segunda')], 'O que está decidido: lançamento em março, plano a R$ 119 com suporte incluído. Em aberto: o tom do anúncio, com a Mel.') },
  { when: /./, play: (topic) => script(['Primeiro a base interna, depois a web.'], [call('search', `Buscou "${topic}" na base interna`, 'base', 800, '2 anotações'), call('read', 'Leu pesquisa-clientes-fev.md', 'arquivo', 700, '38 entrevistas'), call('search', `Pesquisou "${topic}"`, 'web', 1500, '8 resultados')], `Sobre "${topic}": na base interna só a pesquisa de fevereiro chega perto, com 38 entrevistas, e ela não responde isso direto. Na web achei 8 resultados, a maioria de 2024. Quer que eu aprofunde em algum ponto?`) },
]

const WEEK = 'Segunda 9h30 · Planejamento\nTerça 14h · Gráfica (sem confirmação)\nQuarta 11h · Lia Torres\nQuinta 16h · Fechamento (sem confirmação)'

const NILO: Rule[] = [
  { when: /marc|agend[ae]r|reuni|encaix/i, play: () => script(['Procuro um horário de 30 minutos em que todos estejam livres.'], [call('call', 'Consultou a agenda da semana', 'agenda', 900, WEEK), call('call', 'Comparou os horários livres', 'agenda', 700, 'Terça 15h\nQuarta 10h')], 'Terça às 15h todos estão livres.', 'nilo-book') },
  { when: /agenda|semana|compromiss|hoje|amanh/i, play: () => script(['Separo o que já está confirmado do que ainda não está.'], [call('call', 'Consultou a agenda da semana', 'agenda', 900, WEEK), call('call', 'Conferiu as confirmações', 'agenda', 800, '2 de 4 confirmados')], 'Você tem quatro compromissos:\n\n- Segunda, 9h30: planejamento\n- Terça, 14h: gráfica, sem confirmação\n- Quarta, 11h: Lia Torres\n- Quinta, 16h: fechamento, sem confirmação\n\nPosso cobrar as duas confirmações.') },
  { when: /./, play: (topic) => script(['Vejo se isso está na agenda ou nos convites.'], [call('search', `Procurou "${topic}" na agenda`, 'agenda', 800, 'Nenhum compromisso nos próximos 30 dias'), call('search', 'Procurou nos convites recebidos', 'e-mail', 900, 'Nenhum convite')], `Não achei "${topic}" na agenda dos próximos 30 dias nem nos convites. Se me disser o dia e a duração, eu marco.`) },
]

const TATO: Rule[] = [
  { when: /./, play: () => script(['Começo pelos chamados que vencem hoje.'], [call('call', 'Listou os chamados abertos', 'atendimento', 800, '4182 Padaria Aurora · segunda via\n4179 Estúdio Luz · nota fiscal\n4175 Casa Verde · troca de plano'), call('read', 'Leu o chamado 4182', 'atendimento', 500, 'Cliente não recebeu o boleto e pede novo vencimento.')], 'Há três chamados abertos. O mais urgente é o 4182, da Padaria Aurora, que pede a segunda via do boleto. Deixei a resposta pronta.', 'tato-reply') },
]

const ZECA: Rule[] = [
  { when: /./, play: () => script(['Comparo o realizado com o previsto, por centro de custo.'], [call('read', 'Leu fechamento-novembro.xlsx', 'planilha', 1100, 'Receita R$ 412 mil\nPrevisto R$ 396 mil'), call('command', 'Somou por centro de custo', 'cálculo', 600, 'Marketing +6%\nOperação -2%\nProduto +1%'), call('search', 'Procurou notas pendentes', 'financeiro', 900, '1 nota: gráfica, R$ 8.400')], 'Novembro está em R$ 412 mil, 4% acima do previsto. Marketing passou 6% do orçamento e falta a nota da gráfica, de R$ 8.400.') },
]

const MEL: Rule[] = [
  { when: /tom para o an[uú]ncio\?\s*(\S+)/i, play: (topic) => advert(/\?\s*(\S+)/.exec(topic)?.[1] ?? 'direto') },
  { when: /revis|corrig/i, play: () => script(['Confiro ortografia e depois a voz da marca.'], [call('read', 'Leu anuncio-marco.md', 'arquivo', 300, '64 palavras'), call('read', 'Leu guia-de-voz.md', 'arquivo', 200, 'Frases curtas. Nada de superlativo.'), call('edit', 'Ajustou duas frases', 'arquivo', 900, '"o melhor plano" virou "o plano com suporte incluído"')], 'Revisei: tirei um superlativo e encurtei a segunda frase. O preço e a chamada ficaram como estavam.') },
  { when: /./, play: () => script(['O texto muda bastante conforme o tom.'], [call('read', 'Leu as mensagens desta conversa', 'conversa', 500, 'Plano a R$ 119, suporte incluído'), call('read', 'Leu guia-de-voz.md', 'arquivo', 200, 'Frases curtas. Nada de superlativo.')], 'Já tenho o que preciso, só falta uma escolha.', 'mel-tone') },
]

const IRIS: Rule[] = [
  { when: /./, play: (topic) => script(['Vejo se já existe tarefa antes de olhar o código.'], [call('search', `Procurou "${topic}" nas tarefas`, 'tarefas', 900, 'Nenhuma tarefa aberta com esse assunto', { logo: LOGOS.jira }), call('search', 'Procurou no repositório acme/checkout', 'código', 700, '3 arquivos', { logo: LOGOS.github }), call('read', 'Leu src/checkout/total.ts', 'arquivo', 60, '112 linhas')], `Não há tarefa aberta sobre "${topic}". No código, o ponto mais próximo é \`src/checkout/total.ts\`. Quer que eu abra uma tarefa?`) },
]

const RULES: Record<string, Rule[]> = { 'ag-reno': RENO, 'ag-lume': LUME, 'ag-nilo': NILO, 'ag-tato': TATO, 'ag-zeca': ZECA, 'ag-mel': MEL, 'ag-iris': IRIS }

const COMMON: Rule[] = [
  { when: /^(oi+|ol[aá]|bom dia|boa tarde|boa noite|e a[ií])[\s!.,?]*$/i, play: () => script(['Só um cumprimento, não preciso consultar nada.'], [], 'Oi! No que posso ajudar?') },
  { when: /^(obrigad[oa]|valeu|ok|beleza|perfeito)[\s!.,]*$/i, play: () => script(['Nada mais a fazer por aqui.'], [], 'De nada. Qualquer coisa, é só chamar.') },
]

function topicOf(asked: string): string {
  const clean = asked.replace(/@\S+\s*/g, '').replace(/\s+/g, ' ').trim().replace(/^e (o|a|os|as) /i, '').replace(/[?!.]+$/, '')
  return clean.length > 60 ? `${clean.slice(0, 57).trimEnd()}...` : clean
}

export function scriptFor(who: string, asked: string): Script {
  const topic = topicOf(asked)
  const rule = [...COMMON, ...(RULES[who] ?? LUME)].find((one) => one.when.test(topic))
  return rule?.play(topic) ?? script(['A mensagem veio sem texto.'], [], 'Recebi. O que você quer que eu faça com isso?')
}

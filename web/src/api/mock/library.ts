import type { LibraryAsk, LibraryHint, LibraryHintField, LibraryHintValue, LibraryStep, LibraryTool, LibraryTrigger, Library, LibraryAssist, LibraryCard, LibraryChange, LibraryDraft, LibraryField, LibraryItem, LibraryTurn, LibraryValue } from '../contract'
import { ApiError } from '../http'
import { say } from './say'

interface Kept {
  section: string
  path: string
  title: string
  description: string
  avatar: LibraryCard['avatar']
  origin: LibraryCard['origin']
  files: string[]
  values: Record<string, LibraryValue>
  body: string | null
  source: string
}

const SECTIONS = [
  { key: 'agents', label: 'Agentes', hint: 'Quem faz o trabalho em cada etapa', icon: 'bot', creatable: true },
  { key: 'skills', label: 'Skills', hint: 'Conhecimento que os agentes carregam quando precisam', icon: 'idea', creatable: true },
  { key: 'prompts', label: 'Prompts', hint: 'Os textos que o sistema envia ao modelo', icon: 'note', creatable: false },
  { key: 'workflows', label: 'Workflows', hint: 'As etapas que um item percorre', icon: 'workflow', creatable: true },
  { key: 'triggers', label: 'Gatilhos', hint: 'O que inicia um workflow, reutilizável pelo nome', icon: 'trigger', creatable: true },
]

const REMOTE: LibraryTool[] = [
  { value: 'mcp__notes__create_page', label: 'create_page', group: 'Notes' },
  { value: 'mcp__notes__list_pages', label: 'list_pages', group: 'Notes' },
  { value: 'mcp__connectors__sample_desk_record', label: 'desk.record', group: 'Sample' },
  { value: 'mcp__connectors__sample_desk_search', label: 'desk.search', group: 'Sample' },
]
const MODES = [{ value: 'auto', label: 'Automático' }, { value: 'ask', label: 'Perguntar' }, { value: 'read', label: 'Leitura' }]
const WAYS = [{ value: 'subagent', label: 'Outros agentes chamam' }, { value: 'observer', label: 'Observador' }]
const SHAPES = ['circle', 'squircle', 'triangle', 'cloud', 'drop', 'pill', 'hexagon']
const TOOLS = ['Read', 'Grep', 'Glob', 'Bash', 'Edit', 'Write', 'WebFetch', 'WebSearch', 'Agent', 'mcp__*']

function agent(name: string, label: string, description: string, shape: string, color: string, tools: string[], body: string): Kept {
  return { section: 'agents', path: `agents/${name}.ts`, title: label, description, avatar: { shape, color }, origin: 'shipped', files: [], values: { label, description, tools, skills: ['verify'], permissionMode: 'auto', 'avatar.color': color, 'avatar.shape': shape, disallowedTools: [], observer: [], invocation: [], model: '' }, body, source: '' }
}

function skill(name: string, description: string, body: string, files: string[] = []): Kept {
  return { section: 'skills', path: `skills/${name}/SKILL.md`, title: name, description, avatar: null, origin: 'shipped', files, values: { name, description, 'disable-model-invocation': false }, body, source: '' }
}

function code(section: string, path: string, title: string, description: string, source: string): Kept {
  return { section, path, title, description, avatar: null, origin: 'shipped', files: [], values: {}, body: null, source }
}

const WORKFLOW = `import { workflow, on } from "sdk";
import { outline, write, check, present, approve, deliver } from "workflows/steps";
import urgentRecord from "./triggers/urgent-record.ts";

export default workflow({
  name: "entrega",
  accepts: ["record", "text"],
  triggers: [
    urgentRecord,
    on("schedule", { cron: "0 9 * * 1-5", zone: "America/Sao_Paulo", title: "Manhã", businessDays: true }),
    on("schedule", { cron: "0 18 * * 5", zone: "America/Sao_Paulo" }),
  ],
  steps: [
    outline({ agent: "editor", status: { category: "todo" } }),
    write({ agent: "writer", status: { category: "doing" } }),
    check({ agent: "verifier", onFail: "write", retries: 3 }),
    present(),
    approve({ agent: "reviewer", onChanges: "write" }),
    deliver({ channel: "email" }),
  ],
});
`

const TRIGGER = `import { on } from "sdk";

export default on("desk.record.created", {}, {
  name: "Registro urgente",
  when: (event) => event.data.priority === "high",
});
`

function initial(): Kept[] {
  return [
    agent('editor', 'Editor', 'Turns an item into an outline the Writer can follow.', 'triangle', '#e94b9b', ['Read', 'Grep', 'Glob'], 'You are the Editor.\n\n## What you receive\n- The item: title and description.\n\n## How to work\n1. **Understand the request.**\n2. **Read the sources.**\n3. **Write the outline.**\n'),
    agent('writer', 'Writer', "Writes what an item's outline asks for and fixes it until the check passes.", 'squircle', '#3b82f6', ['Read', 'Grep', 'Glob', 'Bash', 'Edit', 'Write'], 'You are the Writer.\n\n## How to work\n1. **Read before changing.**\n2. **Change in small steps.**\n3. **Check.**\n'),
    agent('reviewer', 'Reviewer', 'Reads the draft like a careful colleague and asks for what is missing.', 'circle', '#4fb39c', ['Read', 'Grep', 'Glob'], 'You are the Reviewer.\n'),
    skill('verify', 'Verify that a change does what it should by driving the real flow.', '**Verification is runtime observation.**\n\n## Find the change\n\n```bash\nls -t | head\n```\n', ['skills/verify/examples/cli.md']),
    skill('proofread', 'Read the current draft for mistakes.', '# Proofread\n'),
    { ...code('prompts', 'prompts/chore-title.js', 'chore-title', '', ''), body: 'You are naming a session so the user can pick it out of a long list.\n' },
    code('prompts', 'prompts/system.js', 'system', '', 'const role = `You are an interactive agent.`;\n\nexport default function ({ tools }) {\n  return [role, tools].join("\\n\\n");\n}\n'),
    code('workflows', 'workflows/default.ts', 'entrega', 'outline → write → check → present → approve → deliver', WORKFLOW),
    code('triggers', 'workflows/triggers/urgent-record.ts', 'Registro urgente', 'desk.record.created', TRIGGER),
  ]
}

const fileStem = (path: string) => (path.split('/').pop() ?? path).replace(/\.[a-z]+$/, '')

function fieldsOf(kept: Kept, all: Kept[]): LibraryField[] {
  const value = (key: string) => kept.values[key]
  if (kept.section === 'agents') {
    return [
      { key: 'avatar.shape', label: 'Ícone', kind: 'icon', value: value('avatar.shape'), options: SHAPES, tint: 'avatar.color' },
      { key: 'avatar.color', label: 'Cor', kind: 'color', value: value('avatar.color') },
      { key: 'label', label: 'Nome', kind: 'text', value: value('label'), required: true, max: 64 },
      { key: 'description', label: 'Descrição', kind: 'area', value: value('description'), max: 1024 },
      { key: 'tools', label: 'Ferramentas', kind: 'chips', value: value('tools'), options: TOOLS, from: 'tools', mentions: true, copies: true },
      { key: 'skills', label: 'Skills', kind: 'chips', value: value('skills'), options: all.filter((one) => one.section === 'skills').map((one) => one.path.split('/')[1]), mentions: true, copies: true, creates: { section: 'skills', label: 'Criar skill' } },
      { key: 'permissionMode', label: 'Modo', kind: 'select', value: value('permissionMode'), options: MODES },
      { key: 'invocation', label: 'Como é chamado', kind: 'chips', value: value('invocation'), options: WAYS, empty: 'Outros agentes chamam', more: true },
      { key: 'observer', label: 'Observadores', kind: 'chips', value: value('observer'), options: ['observer', ...all.filter((one) => Array.isArray(one.values.invocation) && one.values.invocation.includes('observer')).map((one) => fileStem(one.path))], more: true },
      { key: 'disallowedTools', label: 'Ferramentas bloqueadas', kind: 'chips', value: value('disallowedTools'), options: TOOLS, from: 'tools', copies: true, more: true },
      { key: 'model', label: 'Modelo', kind: 'select', value: value('model'), options: ['', 'inherit'], from: 'models', more: true },
    ]
  }
  if (kept.section === 'skills') {
    return [
      { key: 'name', label: 'Nome', kind: 'text', value: value('name'), required: true, max: 64, pattern: '^[a-z0-9]+(-[a-z0-9]+)*$', hint: 'Minúsculas, dígitos e hífens simples', readOnly: true },
      { key: 'description', label: 'Quando usar', kind: 'area', value: value('description'), required: true, max: 1024 },
      { key: 'disable-model-invocation', label: 'Só quando chamada pelo nome', kind: 'switch', value: value('disable-model-invocation') },
    ]
  }
  return []
}

const text = (value: LibraryValue | undefined, fallback: string) => (typeof value === 'string' && value ? value : fallback)

export function stepsOf(source: string): LibraryStep[] {
  const lines = source.split('\n')
  const from = lines.findIndex((line) => /^\s*steps:\s*\[\s*$/.test(line))
  if (from < 0) return []
  const found: LibraryStep[] = []
  for (let at = from + 1; at < lines.length && !/^\s*\],?\s*$/.test(lines[at]); at += 1) {
    const call = /^\s*([A-Za-z_]\w*)\((.*)\),?\s*$/.exec(lines[at])
    if (!call) continue
    found.push({ line: at + 1, name: call[1], agent: /\bagent:\s*"([^"]+)"/.exec(call[2])?.[1] ?? null, notes: [] })
  }
  return found
}

const ownText = (text: string, key: string) => new RegExp(`\\b${key}:\\s*["']([^"']+)["']`).exec(text)?.[1]

function toldIn(text: string, source: string | null): LibraryTrigger[] {
  const from = source?.indexOf(text) ?? 0
  return [...text.matchAll(/\bon\(\s*["']([^"']+)["'](?:,\s*\{([^}]*)\})?/g)].map((match) => {
    const name = match[1] ?? ''
    const line = source === null ? null : source.slice(0, from + match.index).split('\n').length
    if (name !== 'schedule') return { name, line }
    const own = match[2] ?? ''
    const said = (['title', 'cron', 'zone', 'from', 'until'] as const).flatMap((key) => (ownText(own, key) ? [[key, ownText(own, key)]] : []))
    return { name, line, ...Object.fromEntries(said), ...(/\bbusinessDays:\s*true\b/.test(own) ? { businessDays: true } : {}) }
  })
}

export function triggersOf(source: string, imported: (file: string) => string | null = () => null): LibraryTrigger[] {
  const list = /\btriggers:\s*\[([^\]]*)\]/.exec(source)?.[1] ?? ''
  const files = [...source.matchAll(/\bimport\s+(\w+)\s+from\s+["']\.\/([^"']+)["']/g)].filter((match) => new RegExp(`\\b${match[1]}\\b`).test(list))
  return [...files.flatMap((match) => toldIn(imported(`workflows/${match[2]}`) ?? '', null)), ...toldIn(list, source)]
}

const event = (name: string, alias: string, info: string): LibraryHintValue[] => {
  const filters = /\{ (.*) \}/.exec(info)?.[1].split(', ') ?? []
  const more = filters.length > 0 ? { name, fields: filters.map((one) => ({ name: one, type: 'string' })) } : undefined
  return [name, alias].map((value) => ({ value, info, example: filters.length > 0 ? `on("${value}", { ${filters[0]}: "…" })` : `on("${value}")`, more }))
}

const EVENTS: LibraryHintValue[] = [
  ...event('sample.record.created', 'desk.record.created', 'Sample · Registro criado · { type, status }'),
  ...event('sample.comment.added', 'desk.comment.added', 'Sample · Comentário adicionado'),
  ...event('sample.status.changed', 'desk.status.changed', 'Sample · Status alterado · { from, to }'),
  ...event('sample.verdict.given', 'desk.verdict.given', 'Sample · Avaliação enviada · { verdict, author }'),
  ...event('sample.run.finished', 'desk.run.finished', 'Sample · Execução terminada · { state }'),
  { value: 'item.step.finished', info: 'Uma etapa de outro item terminou' },
  { value: 'factory.gate.escaped', info: 'Um defeito passou por uma verificação' },
  { value: 'factory.step.recurring', info: 'A mesma etapa falha repetidamente' },
  { value: 'schedule', info: 'Em um horário definido', example: 'on("schedule", { cron: "0 9 * * 1-5", zone: "America/Sao_Paulo", title: "Manhã" })', more: { name: 'schedule', fields: ['cron', 'zone', 'title', 'applications', 'label', 'from', 'until', 'businessDays', 'input'].map((name) => ({ name, type: name === 'businessDays' ? 'boolean' : name === 'input' ? 'object' : 'string' })) } },
]

const EXAMPLES: Record<string, string> = {
  name: 'name: "entrega"', accepts: 'accepts: ["record", "text"]', triggers: 'triggers: [on("desk.record.created")]', steps: 'steps: [\n  outline({ agent: "editor" }),\n  deliver({ channel: "email" }),\n]',
  default: 'default: true', schema_version: 'schema_version: 1', run: 'async run(ctx) {\n  const made = await ctx.agent("writer", { prompt: ctx.item.title });\n  return made.text;\n}',
  branches: 'branches: ({ item }) => ({ head: `work/${item.id}`, base: "main" })', statuses: 'statuses: ["A fazer", "Fazendo", "Feito"]',
  reconcile: 'reconcile: {\n  status: { on: "record", local: "status", remote: "/status", rule: "event", event: "desk.status.changed" },\n}',
  groups: 'groups: true', aside: 'aside: true', output: 'output: {\n  schema_version: 1,\n  kind: "document",\n  url: "url",\n  done: { sent: true },\n}',
  agent: 'agent: "editor"', status: 'status: { category: "doing" }', onFail: 'onFail: "write",\nretries: 3', retries: 'onFail: "write",\nretries: 3', onChanges: 'onChanges: "write"', channel: 'channel: "email"', id: 'id: "outline"', label: 'label: "Esboçar"',
  workflow: 'export default workflow({\n  schema_version: 1,\n  name: "entrega",\n  accepts: ["record"],\n  triggers: [on("desk.record.created")],\n  steps: [\n    outline({ agent: "editor", status: { category: "todo" } }),\n    write({ agent: "writer" }),\n    deliver({ channel: "email" }),\n  ],\n});',
  on: 'on("desk.record.created", { status: "A fazer" })', outline: 'outline({ agent: "editor", status: { category: "todo" } })', write: 'write({ agent: "writer" })', check: 'check({ agent: "reviewer", onFail: "write", retries: 3 })', present: 'present()', approve: 'approve({ agent: "reviewer", onChanges: "write" })', deliver: 'deliver({ channel: "email" })',
}

const exampled = <T extends LibraryHintField>(hint: T): T => ({ ...hint, example: hint.example ?? EXAMPLES[hint.name], fields: hint.fields?.map(exampled) })

function hintsFor(source: string, agents: string[]): LibraryHint[] {
  const steps = [...new Set(stepsOf(source).map((step) => step.name))].map((value) => ({ value }))
  const status = { name: 'status', type: 'string | { category }', info: 'Status do item quando a etapa começa', fields: [{ name: 'category', type: 'string', values: [{ value: 'todo', info: 'A fazer' }, { value: 'doing', info: 'Em andamento' }, { value: 'done', info: 'Feito' }] }] }
  const back = { name: 'onFail', type: 'string', info: 'Etapa para onde volta quando falha', values: steps }
  const retries = { name: 'retries', type: 'number', info: 'Quantas vezes volta antes de perguntar a uma pessoa' }
  const agent = { name: 'agent', type: 'string', info: 'Agente que faz o trabalho', values: agents.map((value) => ({ value })) }
  const step = (name: string, info: string, fields: LibraryHintField[]): LibraryHint => ({ name, info, from: 'workflows/steps', within: 'steps', fields: [...fields, { name: 'id', type: 'string', info: 'Nome da etapa dentro do workflow' }, { name: 'label', type: 'string', info: 'Texto mostrado na etapa' }] })
  return [
    {
      name: 'workflow', from: 'sdk', info: 'Declara o workflow',
      fields: [
        { name: 'name', type: 'string', info: 'Nome do workflow, único' },
        { name: 'accepts', type: 'string[]', info: 'De onde um item pode começar', values: [{ value: 'record' }, { value: 'text' }] },
        { name: 'triggers', type: 'on(...)[]', info: 'Eventos que iniciam um item sozinhos' },
        { name: 'steps', type: 'step()[]', info: 'Etapas que o item percorre, em ordem' },
        { name: 'default', type: 'boolean', info: 'Usado quando o item não escolhe outro' },
        { name: 'schema_version', type: 'number', info: 'Versão do formato do workflow' },
        { name: 'run', type: '(ctx) => Promise', info: 'Código que roda o item, no lugar das etapas' },
        { name: 'branches', type: '(asked) => object', info: 'Branch de cada item e de onde ele parte' },
        { name: 'statuses', type: 'string[]', info: 'Status que o workflow usa' },
        { name: 'reconcile', type: 'object', info: 'Como o estado de fora é acompanhado' },
        { name: 'groups', type: 'boolean | object', info: 'Reúne itens em um só' },
        { name: 'aside', type: 'boolean', info: 'Conversa à parte, fora do quadro' },
        { name: 'output', type: 'object', info: 'O que o workflow entrega' },
      ],
    },
    { name: 'on', from: 'sdk', within: 'triggers', info: 'Um evento que inicia um item: on(evento, filtro)', values: EVENTS },
    step('outline', 'Esboçar', [agent, status]),
    step('write', 'Escrever', [agent, status]),
    step('check', 'Verificar', [agent, back, retries]),
    step('present', 'Apresentar', []),
    step('approve', 'Aprovar', [agent, { name: 'onChanges', type: 'string', info: 'Etapa para onde volta quando pedem mudanças', values: steps }]),
    step('deliver', 'Entregar', [{ name: 'channel', type: 'string', info: 'Por onde o resultado é entregue', values: [{ value: 'email' }, { value: 'post' }, { value: 'file' }] }]),
  ]
}

const seenIn = (ask?: LibraryAsk) => (ask?.attachments?.length ?? 0) + (ask?.sources?.length ?? 0) + (ask?.items?.length ?? 0)

export function mockLibrary() {
  let kept = initial()
  const extras = new Map<string, string>([['skills/verify/examples/cli.md', '# CLI\n\nRun the command and read what it prints.\n']])
  const find = (path: string) => kept.find((item) => item.path === path)
  const owner = (path: string) => kept.find((item) => item.path === path || item.files.includes(path))
  const missing = () => new Error('Esse item não existe.')
  const revisions = new Map<string, number>()
  const checked = (path: string, seen?: number | null) => {
    if (typeof seen === 'number' && seen !== (revisions.get(path) ?? 0)) throw new ApiError(409, 'overtaken', say('overtaken'))
  }
  const revised = (path: string) => revisions.set(path, (revisions.get(path) ?? 0) + 1)

  const triggers = (source: string): LibraryTrigger[] => triggersOf(source, (file) => kept.find((item) => item.path === file)?.source ?? null)

  const shown = (path: string): LibraryItem => {
    const item = owner(path)
    if (!item) throw missing()
    const base = { item: item.path, section: item.section, title: item.title, avatar: item.avatar, files: item.files, editable: true, assist: { ideas: ['Deixe mais curto', 'Revise e aponte ambiguidades', 'Explique o que isto faz'] } }
    const revision = revisions.get(path) ?? 0
    if (path !== item.path) return { ...base, revision, outline: null, path, origin: 'shipped', source: extras.get(path) ?? '', mode: 'code', language: 'markdown', fields: [], body: null }
    const form = item.body !== null
    return { ...base, revision, outline: item.section === 'workflows' ? stepsOf(item.source) : null, triggers: item.section === 'workflows' ? triggers(item.source) : [], path, origin: item.origin, source: item.source, mode: form ? 'form' : 'code', language: path.endsWith('.md') ? 'markdown' : path.endsWith('.ts') ? 'typescript' : 'javascript', fields: fieldsOf(item, kept), body: form ? { label: item.section === 'skills' ? 'Instruções' : 'Prompt', text: item.body ?? '', language: 'markdown' } : null }
  }

  const list = (): Library => ({
    editable: true,
    sections: SECTIONS.map((section) => ({
      ...section,
      items: kept.filter((item) => item.section === section.key).map(({ path, title, description, avatar, origin, files }) => ({ path, title, description, avatar, origin, files })),
    })),
  })

  const save = (path: string, change: LibraryChange, seen?: number | null): LibraryItem => {
    checked(path, seen)
    revised(path)
    const item = find(path)
    if (!item) {
      if (!owner(path) || !('source' in change)) throw missing()
      extras.set(path, change.source)
      return shown(path)
    }
    const origin = item.origin === 'own' ? 'own' : 'edited'
    if ('source' in change) kept = kept.map((it) => (it === item ? { ...item, source: change.source, origin } : it))
    else {
      const values = { ...item.values, ...change.values }
      const avatar = item.avatar ? { shape: text(values['avatar.shape'], item.avatar.shape ?? ''), color: text(values['avatar.color'], item.avatar.color ?? '') } : null
      const next: Kept = { ...item, values, avatar, origin, body: change.body ?? item.body, title: text(values.label ?? values.name, item.title), description: text(values.description, '') }
      kept = kept.map((it) => (it === item ? next : it))
    }
    return shown(path)
  }

  const create = (section: string, name: string): LibraryItem => {
    const slug = name.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '')
    if (!slug) throw new Error('O nome precisa de uma letra ou um número.')
    const made = section === 'agents' ? agent(slug, name.trim(), '', 'circle', '#8b5cf6', ['Read', 'Grep', 'Glob'], `You are ${name.trim()}.\n`) : section === 'skills' ? skill(slug, name.trim(), `# ${name.trim()}\n`) : code(section, section === 'triggers' ? `workflows/triggers/${slug}.ts` : `${section}/${slug}.ts`, slug, '', section === 'workflows' ? WORKFLOW : section === 'triggers' ? TRIGGER : '')
    if (find(made.path)) throw new Error('Já existe um item com esse nome.')
    kept = [...kept, { ...made, origin: 'own' }]
    return shown(made.path)
  }

  const restore = (path: string, seen?: number | null) => {
    const item = find(path)
    if (!item) throw missing()
    checked(path, seen)
    revised(path)
    const original = initial().find((it) => it.path === path)
    kept = original ? kept.map((it) => (it === item ? original : it)) : kept.filter((it) => it !== item)
  }

  const assist = (path: string, draft: LibraryDraft, messages: LibraryTurn[], ask?: LibraryAsk): LibraryAssist => {
    const item = shown(path)
    const seen = seenIn(ask)
    const asked = messages[messages.length - 1]?.text ?? ''
    const text = item.mode === 'form' ? (draft.body ?? '') : draft.source
    if (/\?$|expli|revis/i.test(asked.trim())) return { reply: seen > 0 ? `Olhei ${seen === 1 ? 'a referência' : `as ${seen} referências`}: o agente fez o que o prompt pede. Eu só deixaria explícito o que fazer quando os testes falham.` : 'Este item está claro. Eu só deixaria explícito o que fazer quando os testes falham.', values: {}, body: null, source: null }
    const shorter = `${text.split('\n\n')[0].trim()}\n`
    const changed = shorter === text ? `${text.trimEnd()}\n\nSeja direto.\n` : shorter
    return { reply: 'Pronto: enxuguei o texto e mantive a primeira parte.', values: {}, body: item.mode === 'form' ? changed : null, source: item.mode === 'code' ? changed : null }
  }

  const createFile = (itemPath: string, name: string): LibraryItem => {
    const item = find(itemPath)
    const folder = itemPath.slice(0, itemPath.lastIndexOf('/') + 1)
    const path = `${folder}${name.trim()}`
    if (!item || folder.split('/').length < 3 || !name.trim()) throw missing()
    if (owner(path)) throw new Error('Já existe um item com esse nome.')
    kept = kept.map((it) => (it === item ? { ...item, files: [...item.files, path] } : it))
    extras.set(path, '')
    return shown(path)
  }

  const act = (path: string, action: string, seen?: number | null): LibraryItem => {
    shown(path)
    checked(path, seen)
    throw new Error(`Não foi salvo: ${path} não tem a ação ${action}`)
  }

  const hints = (path: string, source: string) => (find(path)?.section === 'workflows' ? hintsFor(source, kept.filter((item) => item.section === 'agents').map((item) => fileStem(item.path))).map(exampled) : [])

  return { tools: () => REMOTE, triggers, hints, list, shown, save, create, restore, assist, createFile, act }
}

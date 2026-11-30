import type { Application, ApplicationDraft, BindingOption, Bindings, DirListing, Grouping, PlaceFound } from '../contract'
import { say } from './say'

export const MOCK_HOME = '/Users/voce'

interface Folder {
  name: string
  remote?: string
}

const TREE: Record<string, Folder[]> = {
  '/': [{ name: 'Users' }],
  '/Users': [{ name: 'voce' }],
  [MOCK_HOME]: [{ name: 'Documents' }, { name: 'Downloads' }, { name: 'projetos' }],
  [`${MOCK_HOME}/Documents`]: [{ name: 'notas' }],
  [`${MOCK_HOME}/Downloads`]: [],
  [`${MOCK_HOME}/Documents/notas`]: [],
  [`${MOCK_HOME}/projetos`]: [{ name: 'checkout', remote: 'acme/checkout' }, { name: 'infra', remote: 'acme/infra' }, { name: 'rascunhos' }, { name: 'web', remote: 'acme/web' }],
  [`${MOCK_HOME}/projetos/checkout`]: [{ name: 'src' }],
  [`${MOCK_HOME}/projetos/infra`]: [],
  [`${MOCK_HOME}/projetos/rascunhos`]: [],
  [`${MOCK_HOME}/projetos/web`]: [{ name: 'src' }],
  [`${MOCK_HOME}/projetos/checkout/src`]: [],
  [`${MOCK_HOME}/projetos/web/src`]: [],
}

export interface DeclaredWorkflow {
  name: string
  groups: Grouping | null
}

const DECLARED: Readonly<Record<string, readonly DeclaredWorkflow[]>> = {
  [`${MOCK_HOME}/projetos/checkout`]: [{ name: 'checkout-release', groups: { link: 'attach', unlink: 'detach' } }],
}

export function workflowsOf(application: Application | undefined): DeclaredWorkflow[] {
  const found: DeclaredWorkflow[] = []
  for (const repository of application?.repositories ?? []) {
    for (const declared of DECLARED[repository.directory.replace(/\/+$/, '')] ?? []) {
      if (!found.some((kept) => kept.name === declared.name)) found.push(declared)
    }
  }
  return found
}

export function declaredInSomeFolder(workflow: string | undefined): boolean {
  return Object.values(DECLARED).some((declared) => declared.some((one) => one.name === workflow))
}

export const CODE_REPOS = ['checkout', 'web', 'infra'].map((name, i) => ({
  id: String(100 + i),
  ref: `acme/${name}`,
  name,
  url: `https://github.com/acme/${name}`,
  default_branch: 'main',
  private: true,
}))

function parentOf(path: string): string | null {
  if (path === '/') return null
  const cut = path.slice(0, path.lastIndexOf('/'))
  return cut || '/'
}

function join(path: string, name: string): string {
  return path === '/' ? `/${name}` : `${path}/${name}`
}

function remoteOf(path: string): string | null {
  const parent = parentOf(path)
  if (parent === null) return null
  return TREE[parent]?.find((f) => join(parent, f.name) === path)?.remote ?? null
}

export function listDirs(path: string | null): DirListing {
  const wanted = (path ?? MOCK_HOME).replace(/\/+$/, '') || '/'
  const folders = TREE[wanted]
  if (!folders) throw new Error(say('folderMissing'))
  const ref = remoteOf(wanted)
  return {
    path: wanted,
    parent: parentOf(wanted),
    home: MOCK_HOME,
    repo: ref !== null,
    remote: { url: ref ? `git@github.com:${ref}.git` : null, ref },
    entries: folders.map((f) => ({ name: f.name, path: join(wanted, f.name), repo: !!f.remote })),
  }
}

export function initialApplications(): Application[] {
  return [
    {
      id: 'app-checkout',
      name: 'Checkout',
      bindings: { tracker: { connection: 'c-jira', value: 'APP', label: 'App' } },
      repositories: [
        { id: 'r-checkout', bindings: { code: { connection: 'c-github', value: 'acme/checkout', label: 'acme/checkout' }, security: { connection: 'c-veracode', value: 'a1b2c3d4-0000-4000-8000-000000000001', label: 'Checkout' }, quality: { connection: 'c-sonar', value: 'acme_checkout', label: 'Checkout' } }, directory: `${MOCK_HOME}/projetos/checkout`, run: ['bun dev'], verify: ['bun test', 'bun run lint'], e2e: ['npx cypress run'], e2eDirectory: 'e2e' },
        { id: 'r-infra', bindings: { code: { connection: 'c-github', value: 'acme/infra', label: 'acme/infra' } }, directory: `${MOCK_HOME}/projetos/infra`, run: [], verify: ['terraform validate'] },
      ],
      env: { CYPRESS_BASE_URL: 'http://localhost:3000' },
    },
  ]
}

let counter = 0

const EXAMPLE_TARGETS = [
  { value: 'production', label: 'Production', profiles: ['Deployment', 'Read only'] },
  { value: 'development', label: 'Development', profiles: ['Developer'] },
]

function checkedBindings(given: Bindings | undefined): Bindings {
  const kept: Bindings = {}
  for (const [capability, bound] of Object.entries(given ?? {})) {
    const connection = bound.connection.trim()
    const value = bound.value.trim()
    const fields = Object.keys(bound.fields ?? {}).length > 0 ? { fields: bound.fields } : {}
    const profiles = (bound.profiles ?? []).length > 0 ? { profiles: bound.profiles } : {}
    if (capability && connection && (value || fields.fields || profiles.profiles)) kept[capability] = { connection, value, ...(bound.label ? { label: bound.label } : {}), ...fields, ...profiles }
  }
  return kept
}

export function fieldOptions(field: string, chosen: Record<string, string>): BindingOption[] | null {
  if (field === 'account') return EXAMPLE_TARGETS.map(({ value, label }) => ({ value, label }))
  if (field === 'role') return (EXAMPLE_TARGETS.find((target) => target.value === chosen.account)?.profiles ?? []).map((role) => ({ value: role, label: role }))
  return null
}

export function checkedApplication(draft: ApplicationDraft, id: string): Application {
  const name = draft.name.trim()
  if (!name) throw new Error(say('appNameRequired'))
  if (draft.repositories.length === 0) throw new Error(say('addRepository'))
  const repositories = draft.repositories.map((r) => {
    if (!r.directory.trim()) throw new Error(say('chooseFolder'))
    counter += 1
    return {
      id: r.id || `r-${Date.now()}-${counter}`,
      directory: r.directory.trim(),
      ...(r.kind?.trim() ? { kind: r.kind.trim() } : {}),
      ...openFields(r),
      bindings: checkedBindings(r.bindings),
      ...(r.readOnly ? { readOnly: true } : {}),
    }
  })
  const env = Object.fromEntries(Object.entries(draft.env ?? {}).map(([k, v]) => [k.trim(), v] as const).filter(([k]) => k))
  return { id, name, bindings: checkedBindings(draft.bindings), repositories, env }
}

const OWN = ['id', 'directory', 'kind', 'bindings', 'readOnly']

function cleaned(value: unknown): unknown {
  if (typeof value === 'string') return value.trim() || undefined
  if (Array.isArray(value) && value.every((line) => typeof line === 'string')) {
    const kept = value.map((line: string) => line.trim()).filter(Boolean)
    return kept.length ? kept : undefined
  }
  return value ?? undefined
}

function openFields(repository: Record<string, unknown>): Record<string, unknown> {
  const kept = Object.entries(repository).filter(([name]) => !OWN.includes(name)).map(([name, value]) => [name, cleaned(value)] as const)
  return Object.fromEntries(kept.filter(([, value]) => value !== undefined))
}

export function openPulls(repo: string) {
  return [
    { key: `${repo}#42`, number: 42, title: say('pullFreight'), head: 'fix/frete', base: 'main', author: 'ana', url: null, draft: false },
    { key: `${repo}#38`, number: 38, title: say('pullOnePage'), head: 'feat/checkout', base: 'main', author: 'bia', url: null, draft: true },
  ]
}

export function codeBranches() {
  return ['main', 'develop', 'release/2.4', 'fix/frete', 'feat/checkout'].map((name) => ({ name, default: name === 'main' }))
}

export function discoveredPlace(directory: string): PlaceFound {
  if (directory.endsWith('/infra')) return { kind: 'infrastructure', fields: { verify: ['terraform validate'] }, variables: ['AWS_REGION'] }
  if (directory.endsWith('/rascunhos')) return { kind: null, fields: {}, variables: [] }
  return { kind: 'application', fields: { run: ['bun dev'], verify: ['bun test', 'bun run lint'], e2e: ['npx cypress run'], e2eDirectory: 'e2e' }, variables: ['API_URL', 'CYPRESS_BASE_URL'] }
}

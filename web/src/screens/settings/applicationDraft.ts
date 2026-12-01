import type { Application, ApplicationDraft, ApplicationRepository, Bindings, RepositoryField } from '@/api/contract'
import type { RemoteChoice } from './remotes'

export function folderName(directory: string): string {
  return directory.split('/').filter(Boolean).pop() ?? directory
}

export function shortPath(directory: string): string {
  return directory.replace(/^\/(Users|home)\/[^/]+(?=\/|$)/, '~')
}

export function parentOf(directory: string): string | null {
  const at = directory.replace(/\/+$/, '').lastIndexOf('/')
  return at > 0 ? directory.slice(0, at) : null
}

export function blankRepository(directory = '', kind = ''): ApplicationRepository {
  return { id: '', directory, kind, bindings: {} }
}

export function withFolders(repositories: ApplicationRepository[], paths: string[], kind = ''): ApplicationRepository[] {
  const known = new Set(repositories.map((r) => r.directory).filter(Boolean))
  const fresh = [...new Set(paths)].filter((path) => !known.has(path))
  const next = repositories.map((r) => (r.directory || fresh.length === 0 ? r : { ...r, directory: fresh.shift() ?? '' }))
  return [...next, ...fresh.map((path) => blankRepository(path, kind))]
}

export function withAccess(repository: ApplicationRepository, readOnly: boolean): ApplicationRepository {
  const { readOnly: _, ...rest } = repository
  return readOnly ? { ...rest, readOnly: true } : rest
}

export function withRemote(repository: ApplicationRepository, field: RepositoryField, { remote, connection }: RemoteChoice): ApplicationRepository {
  const bound = field.suggests ? { [field.suggests]: { connection, value: remote.value, label: remote.value } } : {}
  return { ...repository, [field.key]: remote.url, bindings: { ...repository.bindings, ...bound } }
}

export type Variable = [string, string]

export interface Row {
  key: string
  value: ApplicationRepository
}

export interface Editing {
  name: string
  owner: string | undefined
  bindings: Bindings
  repositories: Row[]
  variables: Variable[]
}

const OWN = ['id', 'directory', 'kind', 'bindings', 'readOnly']

function untouched(repository: ApplicationRepository): boolean {
  return !repository.directory && Object.keys(repository.bindings ?? {}).length === 0 && Object.keys(repository).every((key) => OWN.includes(key) || !repository[key])
}

let serial = 0

function rowOf(value: ApplicationRepository): Row {
  serial += 1
  return { key: `r${serial}`, value }
}

export function draftOf(application: Application | null, kind?: string): ApplicationDraft {
  return application ? { ...structuredClone(application), owner: application.inGroup ?? undefined } : { name: '', bindings: {}, repositories: [blankRepository('', kind)], env: {} }
}

export function editingOf(draft: ApplicationDraft): Editing {
  return { name: draft.name, owner: draft.owner, bindings: draft.bindings ?? {}, repositories: draft.repositories.map((r) => rowOf(structuredClone(r))), variables: Object.entries(draft.env ?? {}) }
}

function envOf(rows: Variable[], before: Record<string, string>): Record<string, string> {
  const kept = ([name, value]: Variable) => name !== '' && (value !== '' || name in before)
  return Object.fromEntries(rows.map(([name, value]): Variable => [name.trim(), value]).filter(kept))
}

function cleanRepository(repository: ApplicationRepository): ApplicationRepository {
  const kept = Object.entries(repository).map(([key, value]) => [key, Array.isArray(value) && value.every((line) => typeof line === 'string') ? value.filter((line) => line.trim()) : value])
  return { ...repository, ...Object.fromEntries(kept), directory: repository.directory.trim() }
}

export function cleanOf(editing: Editing, base: ApplicationDraft): ApplicationDraft {
  return { ...base, owner: editing.owner, name: editing.name.trim(), bindings: editing.bindings, repositories: editing.repositories.map((r) => cleanRepository(r.value)), env: envOf(editing.variables, base.env ?? {}) }
}

export function sameDraft(a: ApplicationDraft, b: ApplicationDraft): boolean {
  return JSON.stringify(a) === JSON.stringify(b)
}

export type Change =
  | { type: 'name'; name: string }
  | { type: 'owner'; owner: string }
  | { type: 'named'; path: string }
  | { type: 'bindings'; bindings: Bindings }
  | { type: 'variables'; variables: Variable[] }
  | { type: 'repository'; key: string; change: (repository: ApplicationRepository) => ApplicationRepository }
  | { type: 'remove'; key: string }
  | { type: 'folders'; paths: string[]; kind?: string }
  | { type: 'blank'; kind?: string }
  | { type: 'remote'; repository: ApplicationRepository; kind?: string }
  | { type: 'found'; names: string[] }
  | { type: 'suggested'; path: string; bindings: Bindings }
  | { type: 'field'; path: string; key: string; value: string }

function withFolderRows(rows: Row[], paths: string[], kind?: string): Row[] {
  const next = withFolders(rows.map((r) => r.value), paths, kind)
  return next.map((value, at) => (at < rows.length ? (rows[at].value === value ? rows[at] : { key: rows[at].key, value }) : rowOf(value)))
}

export function reduce(state: Editing, change: Change): Editing {
  switch (change.type) {
    case 'name':
      return { ...state, name: change.name }
    case 'owner':
      return { ...state, owner: change.owner }
    case 'blank':
      return { ...state, repositories: [...state.repositories, rowOf(blankRepository('', change.kind))] }
    case 'remote': {
      const row = rowOf({ ...blankRepository('', change.kind), ...change.repository })
      const only = state.repositories.length === 1 && untouched(state.repositories[0].value)
      return { ...state, repositories: only ? [row] : [...state.repositories, row] }
    }
    case 'found': {
      const known = new Set(state.variables.map(([name]) => name.trim()))
      const fresh = change.names.filter((name) => !known.has(name)).map((name): Variable => [name, ''])
      return { ...state, variables: [...state.variables, ...fresh] }
    }
    case 'named':
      return state.name.trim() ? state : { ...state, name: folderName(change.path) }
    case 'bindings':
      return { ...state, bindings: change.bindings }
    case 'variables':
      return { ...state, variables: change.variables }
    case 'repository':
      return { ...state, repositories: state.repositories.map((r) => (r.key === change.key ? { key: r.key, value: change.change(r.value) } : r)) }
    case 'remove':
      return { ...state, repositories: state.repositories.filter((r) => r.key !== change.key) }
    case 'folders':
      return { ...state, repositories: withFolderRows(state.repositories, change.paths, change.kind) }
    case 'suggested':
      return { ...state, repositories: state.repositories.map((r) => (r.value.directory === change.path ? { key: r.key, value: { ...r.value, bindings: { ...change.bindings, ...r.value.bindings } } } : r)) }
    case 'field':
      return { ...state, repositories: state.repositories.map((r) => (r.value.directory === change.path ? { key: r.key, value: { ...r.value, [change.key]: change.value } } : r)) }
  }
}

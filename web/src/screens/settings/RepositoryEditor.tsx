import { memo, useCallback, useEffect, useMemo, useState } from 'react'
import type { ApplicationRepository, Bindings, CodeRepo, DirListing, PlaceField, PlaceFound, RepositoryKind } from '@/api/contract'
import { api } from '@/api'
import { useStore } from '@/api/store'
import { IconButton } from '@/ui/button'
import { cn } from '@/ui/cn'
import { Field, Select, Switch } from '@/ui/form'
import { useAdmin, useShared } from '@/api/me'
import { ProviderLogo } from '@/ui/domain'
import { Icon } from '@/ui/icon'
import { Collapse } from '@/ui/motion'
import { useT } from '@/i18n'
import { folderName, withAccess, type Change, type Row } from './applicationDraft'
import { fieldText, kindLabel, useFields, usePlaceName } from './applicationFacts'
import { BindingFields, groupedBySection, type BindingField, type BindingProblem } from './bindings'
import { FolderPopover } from './FolderDialog'
import { DeclaredInputs, DiscoverButton, filledWith } from './PlaceFields'

type Edit = (change: (repository: ApplicationRepository) => ApplicationRepository) => void

function AccessSwitch({ value, onChange }: { value: boolean; onChange: (next: boolean) => void }) {
  const t = useT()
  return (
    <label className="flex shrink-0 cursor-pointer items-center gap-2 rounded-control-sm px-1.5 py-1 text-sm text-fg2 hover:bg-hover">
      <Switch checked={value} label={t('settings.app_readOnly')} onCheckedChange={onChange} />
      <span>{t('settings.app_readOnly')}</span>
    </label>
  )
}

function KindSelect({ value, kinds, onChange }: { value: string | undefined; kinds: RepositoryKind[]; onChange: (next: string) => void }) {
  const t = useT()
  const names = value && !kinds.some((k) => k.key === value) ? [...kinds.map((k) => k.key), value] : kinds.map((k) => k.key)
  if (names.length === 0) return null
  const options = names.map((name) => ({ value: name, label: kindLabel(kinds, name) }))
  return (
    <Field label={t('settings.app_kind')}>
      <Select label={t('settings.app_kind')} className="w-full" value={value || kinds[0]?.key || ''} options={options} onValueChange={onChange} />
    </Field>
  )
}

export function DirectoryField({ value, onChoose }: { value: string; onChoose: (listing: DirListing) => void }) {
  const t = useT()
  const [open, setOpen] = useState(false)
  const trigger = (
    <button type="button" aria-label={t('settings.app_directory')} title={value || undefined} className="ring-field flex h-10 w-full items-center gap-2 rounded-control bg-surface px-3 text-left shadow-card transition-colors hover:bg-hover">
      <Icon name="folder" size={16} className="text-faint" />
      <span className={value ? 'min-w-0 flex-1 truncate text-base text-fg' : 'min-w-0 flex-1 truncate text-base text-muted'}>{value ? folderName(value) : t('settings.app_chooseFolder')}</span>
    </button>
  )
  return (
    <div className="space-y-2">
      <span className="block text-base font-medium text-fg">{t('settings.app_directory')}</span>
      <FolderPopover open={open} onOpenChange={setOpen} start={value || null} trigger={trigger} onChoose={(listing) => {
        setOpen(false)
        onChoose(listing)
      }} />
    </div>
  )
}

export function useCodeRepos(connection: string | undefined): CodeRepo[] {
  const [repos, setRepos] = useState<CodeRepo[]>([])
  useEffect(() => {
    if (!connection) return
    let alive = true
    void api().call(connection, 'code.repos', {}).then((listed) => {
      if (alive) setRepos(listed as CodeRepo[])
    }).catch(() => {
      if (alive) setRepos([])
    })
    return () => {
      alive = false
    }
  }, [connection])
  return repos
}

function refOf(url: string): string {
  return url.replace(/\/+$/, '').replace(/\.git$/, '').split('/').slice(-2).join('/') || url
}

export function RemoteField({ field, value, onChange }: { field: PlaceField; value: string; onChange: (remote: string) => void }) {
  const known = useStore((s) => s.connections)
  const connection = field.suggests ? known?.connections.find((c) => c.capabilities.includes(field.suggests ?? '')) : undefined
  const provider = known?.providers.find((p) => p.key === connection?.provider)
  const repos = useCodeRepos(connection?.id)
  const options = useMemo(() => {
    const icon = provider ? <ProviderLogo logo={provider.logo} name={provider.name} size={15} /> : undefined
    const listed = repos.filter((repo) => repo.url).map((repo) => ({ value: repo.url as string, label: repo.ref, icon }))
    return value && !listed.some((option) => option.value === value) ? [...listed, { value, label: refOf(value), icon }] : listed
  }, [repos, value, provider])
  return (
    <Field label={field.label}>
      <Select label={field.label} className="w-full" value={value} options={options} placeholder={field.placeholder} onValueChange={onChange} />
    </Field>
  )
}

interface BodyProps {
  value: ApplicationRepository
  fields: BindingField[]
  kinds: RepositoryKind[]
  problem: BindingProblem | null
  edit: Edit
  onChoose: (listing: DirListing) => void
  onVariables: (names: string[]) => void
}

function RepositoryBody({ value, fields, kinds, problem, edit, onChoose, onVariables }: BodyProps) {
  const groups = useMemo(() => groupedBySection(fields), [fields])
  const bound = useCallback((bindings: Bindings) => edit((r) => ({ ...r, bindings })), [edit])
  const shared = useShared()
  const admin = useAdmin()
  const declared = useFields()
  const remote = declared.find((f) => f.type === 'remote')
  const found = (next: PlaceFound) => {
    edit((r) => filledWith(r, next))
    onVariables(next.variables)
  }
  return (
    <div className="space-y-5 border-t px-3 py-4">
      {value.directory && <div className="flex justify-end"><DiscoverButton directory={value.directory} onFound={found} /></div>}
      <div className="grid gap-4 sm:grid-cols-2">
        {shared && remote && <RemoteField field={remote} value={fieldText(value, remote.key)} onChange={(next) => edit((r) => ({ ...r, [remote.key]: next }))} />}
        {admin && !shared && <DirectoryField value={value.directory} onChoose={onChoose} />}
        <BindingFields fields={groups[0].fields} bindings={value.bindings} problem={problem} onChange={bound} />
        <KindSelect value={value.kind} kinds={kinds} onChange={(kind) => edit((r) => ({ ...r, kind }))} />
      </div>
      <DeclaredInputs value={value} fields={declared} edit={edit} />
      {groups.slice(1).map((group) => (
        <div key={group.section} className="space-y-3" data-testid={`repository-section-${group.section}`}>
          <p className="text-sm font-medium text-muted">{group.section}</p>
          <div className="grid gap-4 sm:grid-cols-2">
            <BindingFields fields={group.fields} bindings={value.bindings} problem={problem} onChange={bound} />
          </div>
        </div>
      ))}
    </div>
  )
}

export interface RepositoryProps {
  row: Row
  index: number
  removable: boolean
  open: boolean
  fields: BindingField[]
  kinds: RepositoryKind[]
  problem: BindingProblem | null
  change: (change: Change) => void
  onToggle: (key: string) => void
  onFolder: (key: string, listing: DirListing) => void
}

export const RepositoryCard = memo(function RepositoryCard({ row, index, removable, open, fields, kinds, problem, change, onToggle, onFolder }: RepositoryProps) {
  const t = useT()
  const { key, value } = row
  const nameOf = usePlaceName()
  const edit = useCallback<Edit>((next) => change({ type: 'repository', key, change: next }), [change, key])
  const onVariables = useCallback((names: string[]) => change({ type: 'found', names }), [change])
  const chosen = useCallback((listing: DirListing) => onFolder(key, listing), [onFolder, key])
  return (
    <div className={cn('rounded-card bg-inset', problem && 'shadow-[inset_0_0_0_1px_rgb(var(--danger)/0.45)]')} data-testid={`repository-${index}`}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 px-3 py-2.5">
        <button type="button" aria-expanded={open} onClick={() => onToggle(key)} className="flex min-w-[min(100%,11rem)] flex-[1_1_11rem] items-center gap-2 rounded-control-sm text-left outline-none focus-visible:bg-hover">
          <Icon name={open ? 'down' : 'right'} size={15} className="shrink-0 text-muted" />
          <span className="min-w-0 truncate text-base font-medium text-fg">{nameOf(value, index)}</span>
        </button>
        <AccessSwitch value={value.readOnly === true} onChange={(readOnly) => edit((r) => withAccess(r, readOnly))} />
        {removable && <IconButton tooltip={t('settings.app_removeRepository')} size="sm" onClick={() => change({ type: 'remove', key })}><Icon name="trash" size={15} /></IconButton>}
      </div>
      <Collapse open={open}>
        <RepositoryBody value={value} fields={fields} kinds={kinds} problem={problem} edit={edit} onChoose={chosen} onVariables={onVariables} />
      </Collapse>
    </div>
  )
})

import { memo, useCallback, useMemo, useState, type ReactNode } from 'react'
import type { ApplicationRepository, Binding, Bindings, DirListing, RepositoryField, RepositoryFound, RepositoryKind } from '@/api/contract'
import { IconButton } from '@/ui/button'
import { cn } from '@/ui/cn'
import { Field, Select, Switch } from '@/ui/form'
import { useAdmin, useShared } from '@/api/me'
import { ProviderLogo } from '@/ui/domain'
import { Icon } from '@/ui/icon'
import { Collapse } from '@/ui/motion'
import { useT } from '@/i18n'
import { folderName, withAccess, withRemote, type Change, type Row } from './applicationDraft'
import { fieldText, kindLabel, useFields, usePlaceName } from './applicationFacts'
import { BindingFields, groupedBySection, useBoundLook, type BindingField, type BindingProblem } from './bindings'
import { FolderPopover } from './FolderDialog'
import { DeclaredInputs, DiscoverButton, filledWith } from './RepositoryFields'
import { RemoteLogo, refOf, useRemoteChoices, type RemoteChoice } from './remotes'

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

export function DirectoryField({ value, source, onChoose }: { value: string; source?: ReactNode; onChoose: (listing: DirListing) => void }) {
  const t = useT()
  const [open, setOpen] = useState(false)
  const trigger = (
    <button type="button" aria-label={t('settings.app_directory')} title={value || undefined} className="ring-field flex h-10 w-full items-center gap-2 rounded-control bg-surface px-3 text-left shadow-card transition-colors hover:bg-hover">
      <Icon name="folder" size={16} className="shrink-0 text-faint" />
      <span className={cn('min-w-0 truncate text-base', value ? 'text-fg' : 'text-muted')}>{value ? folderName(value) : t('settings.app_chooseFolder')}</span>
      {value && source}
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

function BoundSource({ capability, binding }: { capability: string; binding: Binding }) {
  const { text, source } = useBoundLook()(capability, binding)
  return (
    <span className="ml-auto flex min-w-0 items-center gap-1.5 text-sm text-muted">
      {source && <ProviderLogo logo={source.provider.logo} name={source.provider.name} size={14} />}
      <span className="truncate">{text}</span>
    </span>
  )
}

export function RemoteField({ field, value, bound, onChange }: { field: RepositoryField; value: string; bound: Binding | undefined; onChange: (choice: RemoteChoice) => void }) {
  const choices = useRemoteChoices(field)
  const options = choices.map((choice) => ({ value: choice.remote.url, label: choice.remote.value, icon: choice.icon }))
  const current = value || choices.find(({ remote, connection }) => connection === bound?.connection && remote.value === bound.value)?.remote.url || bound?.value || ''
  const known = options.some((option) => option.value === current)
  const saved = { value: current, label: bound?.label || bound?.value || refOf(current), icon: <RemoteLogo capability={field.suggests} connection={bound?.connection} /> }
  return (
    <Field label={field.label}>
      <Select label={field.label} className="w-full" value={current} options={current && !known ? [...options, saved] : options} placeholder={field.placeholder} onValueChange={(next) => {
        const choice = choices.find(({ remote }) => remote.url === next)
        if (choice) onChange(choice)
      }} />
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
}

function RepositoryBody({ value, fields, kinds, problem, edit, onChoose }: BodyProps) {
  const shared = useShared()
  const admin = useAdmin()
  const declared = useFields()
  const remote = declared.find((f) => f.type === 'remote')
  const lead = remote?.suggests
  const origin = lead ? value.bindings?.[lead] : undefined
  const told = shared ? remote !== undefined : admin && origin !== undefined
  const groups = useMemo(() => groupedBySection(told ? fields.filter((f) => f.capability !== lead) : fields), [fields, told, lead])
  const bound = useCallback((bindings: Bindings) => edit((r) => ({ ...r, bindings })), [edit])
  return (
    <div className="space-y-5 border-t px-3 py-4">
      <div className="grid gap-4 sm:grid-cols-2">
        {shared && remote && <RemoteField field={remote} value={fieldText(value, remote.key)} bound={origin} onChange={(choice) => edit((r) => withRemote(r, remote, choice))} />}
        {admin && !shared && <DirectoryField value={value.directory} source={lead && origin && <BoundSource capability={lead} binding={origin} />} onChoose={onChoose} />}
        <KindSelect value={value.kind} kinds={kinds} onChange={(kind) => edit((r) => ({ ...r, kind }))} />
        <BindingFields fields={groups[0].fields} bindings={value.bindings} problem={problem} onChange={bound} />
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
  const found = (next: RepositoryFound) => {
    edit((r) => filledWith(r, next))
    change({ type: 'found', names: next.variables })
    if (!open) onToggle(key)
  }
  const chosen = useCallback((listing: DirListing) => onFolder(key, listing), [onFolder, key])
  return (
    <div className={cn('rounded-card bg-inset', problem && 'shadow-[inset_0_0_0_1px_rgb(var(--danger)/0.45)]')} data-testid={`repository-${index}`}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 px-3 py-2.5">
        <button type="button" aria-expanded={open} onClick={() => onToggle(key)} className="flex min-w-0 items-center gap-2 rounded-control-sm text-left outline-none focus-visible:bg-hover">
          <Icon name={open ? 'down' : 'right'} size={15} className="shrink-0 text-muted" />
          <span className="min-w-0 truncate text-base font-medium text-fg">{nameOf(value, index)}</span>
        </button>
        {value.directory && <DiscoverButton directory={value.directory} onFound={found} />}
        <span className="ml-auto" />
        <AccessSwitch value={value.readOnly === true} onChange={(readOnly) => edit((r) => withAccess(r, readOnly))} />
        {removable && <IconButton tooltip={t('settings.app_removeRepository')} size="sm" onClick={() => change({ type: 'remove', key })}><Icon name="trash" size={15} /></IconButton>}
      </div>
      <Collapse open={open}>
        <RepositoryBody value={value} fields={fields} kinds={kinds} problem={problem} edit={edit} onChoose={chosen} />
      </Collapse>
    </div>
  )
})

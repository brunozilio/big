import { type ReactNode } from 'react'
import type { ApplicationRepository, Binding, Bindings, PlaceField, RepositoryKind } from '@/api/contract'
import { useStore } from '@/api/store'
import { ProviderLogo } from '@/ui/domain'
import { Icon, isIconName, type IconName } from '@/ui/icon'
import { useT } from '@/i18n'
import { useBoundLook } from './bindings'

const NO_KINDS: RepositoryKind[] = []

export function useKinds(): RepositoryKind[] {
  return useStore((s) => s.connections?.repositoryKinds) ?? NO_KINDS
}

export function kindLabel(kinds: RepositoryKind[], name: string): string {
  return kinds.find((k) => k.key === name)?.label ?? name
}

export function Fact({ label, value, logo }: { label: string; value: string; logo?: ReactNode }) {
  return (
    <span className="inline-flex h-6 min-w-0 max-w-full items-center gap-1.5 rounded-full border bg-surface px-2 text-xs">
      <span className="shrink-0 text-faint">{label}</span>
      {logo}
      <span className="truncate font-medium text-fg2">{value}</span>
    </span>
  )
}

export function BoundFacts({ bindings }: { bindings: Bindings | undefined }) {
  const look = useBoundLook()
  return (
    <>
      {Object.entries(bindings ?? {}).map(([capability, binding]: [string, Binding]) => {
        const { label, text, source } = look(capability, binding)
        if (!source) return <Fact key={capability} label={label} value={text} />
        return (
          <span key={capability} title={label} className="inline-flex h-6 min-w-0 max-w-full items-center gap-1.5 rounded-full border bg-surface px-2 text-xs">
            <ProviderLogo logo={source.provider.logo} name={source.provider.name} size={14} />
            <span className="truncate font-medium text-fg2">{text}</span>
          </span>
        )
      })}
    </>
  )
}

function CommandChips({ icon, label, commands }: { icon: IconName; label: string; commands: string[] }) {
  return (
    <>
      {commands.filter((c) => c.trim()).map((c, i) => (
        <span key={`${c}-${i}`} title={label} className="inline-flex h-6 min-w-0 max-w-[16rem] items-center gap-1 rounded-control-sm bg-inset px-1.5 font-mono text-xs text-fg2">
          <Icon name={icon} size={11} className="shrink-0 text-faint" />
          <span className="truncate">{c}</span>
        </span>
      ))}
    </>
  )
}

const NO_FIELDS: PlaceField[] = []

export function useFields(): PlaceField[] {
  return useStore((s) => s.connections?.repositoryFields) ?? NO_FIELDS
}

export function fieldLines(repository: ApplicationRepository, key: string): string[] {
  const value = repository[key]
  if (typeof value === 'string') return value.trim() ? [value.trim()] : []
  return Array.isArray(value) ? value.filter((line): line is string => typeof line === 'string' && line.trim() !== '') : []
}

export function fieldText(repository: ApplicationRepository, key: string): string {
  const value = repository[key]
  return typeof value === 'string' ? value : ''
}

function DeclaredFacts({ repository, fields }: { repository: ApplicationRepository; fields: PlaceField[] }) {
  const within = new Set(fields.map((f) => f.within).filter(Boolean))
  return (
    <>
      {fields.map((field) => {
        if (field.type === 'lines') {
          const folder = field.within ? fieldText(repository, field.within) : ''
          const commands = fieldLines(repository, field.key).map((c) => (folder ? `${folder}: ${c}` : c))
          return <CommandChips key={field.key} icon={field.icon && isIconName(field.icon) ? field.icon : 'play'} label={field.label} commands={commands} />
        }
        if (field.type === 'text' && !within.has(field.key) && fieldText(repository, field.key)) return <Fact key={field.key} label={field.label} value={fieldText(repository, field.key)} />
        return null
      })}
    </>
  )
}

export function RepositoryFacts({ repository }: { repository: ApplicationRepository }) {
  const t = useT()
  const kinds = useKinds()
  const fields = useFields()
  return (
    <>
      {repository.kind && <Fact label={t('settings.app_kind')} value={kindLabel(kinds, repository.kind)} />}
      {repository.readOnly && <Fact label={t('settings.app_access')} value={t('settings.app_readOnly')} />}
      <BoundFacts bindings={repository.bindings} />
      <DeclaredFacts repository={repository} fields={fields} />
    </>
  )
}

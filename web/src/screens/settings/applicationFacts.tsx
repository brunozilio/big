import { type ReactNode } from 'react'
import type { ApplicationRepository, Binding, BindingScope, Bindings, RepositoryField, RepositoryKind } from '@/api/contract'
import { useShared } from '@/api/me'
import { useStore } from '@/api/store'
import { ProviderLogo } from '@/ui/domain'
import { useT } from '@/i18n'
import { folderName } from './applicationDraft'
import { useBindingFields, useBoundLook } from './bindings'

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

export function LeadFact({ scope, bindings }: { scope: BindingScope; bindings: Bindings | undefined }) {
  const lead = useBindingFields(scope)[0]?.capability
  const binding = lead ? bindings?.[lead] : undefined
  return lead && binding ? <BoundFacts bindings={{ [lead]: binding }} /> : null
}

const NO_FIELDS: RepositoryField[] = []

export function useFields(): RepositoryField[] {
  return useStore((s) => s.connections?.repositoryFields) ?? NO_FIELDS
}

export function fieldText(repository: ApplicationRepository, key: string): string {
  const value = repository[key]
  return typeof value === 'string' ? value : ''
}

export function usePlaceName(): (repository: ApplicationRepository, index: number) => string {
  const t = useT()
  const shared = useShared()
  const look = useBoundLook()
  const lead = useBindingFields('repository')[0]?.capability
  return (repository, index) => {
    const binding = lead ? repository.bindings?.[lead] : undefined
    const bound = lead && binding ? look(lead, binding).text : ''
    return bound || (shared ? '' : folderName(repository.directory)) || t('settings.app_repositoryN', { n: index + 1 })
  }
}

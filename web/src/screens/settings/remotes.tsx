import { useEffect, useState, type ReactNode } from 'react'
import { api } from '@/api'
import type { RepositoryField, RemoteOption } from '@/api/contract'
import { useStore } from '@/api/store'
import { ProviderLogo } from '@/ui/domain'

export interface RemoteChoice {
  remote: RemoteOption
  connection: string
}

export interface ShownRemote extends RemoteChoice {
  icon: ReactNode
}

export function refOf(url: string): string {
  return url.replace(/\/+$/, '').replace(/\.git$/, '').split('/').slice(-2).join('/') || url
}

export function RemoteLogo({ capability, connection }: { capability: string | undefined; connection?: string }) {
  const known = useStore((s) => s.connections)
  const offering = known?.connections.filter((c) => c.capabilities.includes(capability ?? ''))
  const source = offering?.find((c) => c.id === connection) ?? offering?.[0]
  const provider = known?.providers.find((p) => p.key === source?.provider)
  return provider ? <ProviderLogo logo={provider.logo} name={provider.name} size={15} /> : null
}

function optionsOf(found: unknown, row: RepositoryField['row']): RemoteOption[] {
  if (!row || !Array.isArray(found)) return []
  const text = (entry: Record<string, unknown>, key: string | undefined) => String((key && entry[key]) ?? '')
  return found.map((entry) => ({ value: text(entry, row.value), name: text(entry, row.name ?? row.value), url: text(entry, row.url) })).filter((option) => option.url)
}

export function useRemoteChoices(field: RepositoryField, active = true): ShownRemote[] {
  const { suggests: capability, action } = field
  const value = field.row?.value ?? ''
  const name = field.row?.name ?? ''
  const url = field.row?.url ?? ''
  const known = useStore((s) => s.connections)
  const [listed, setListed] = useState<RemoteChoice[]>([])
  const ids = (active ? (known?.connections ?? []) : []).filter((c) => capability && c.capabilities.includes(capability)).map((c) => c.id).join('|')
  useEffect(() => {
    if (!ids || !action || !value) return
    const row = { value, name: name || value, url }
    let alive = true
    const each = ids.split('|').map((connection) =>
      api().call(connection, action, {}).then((found) => optionsOf(found, row).map((remote) => ({ remote, connection })), () => []),
    )
    void Promise.all(each).then((all) => {
      if (!alive) return
      const seen = new Set<string>()
      setListed(all.flat().filter(({ remote }) => !seen.has(remote.url) && seen.add(remote.url)))
    })
    return () => {
      alive = false
    }
  }, [ids, action, value, name, url])
  return listed.map((choice) => ({ ...choice, icon: <RemoteLogo capability={capability} connection={choice.connection} /> }))
}

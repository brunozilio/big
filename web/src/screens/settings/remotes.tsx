import { useEffect, useState, type ReactNode } from 'react'
import { api } from '@/api'
import type { CodeRepo } from '@/api/contract'
import { useStore } from '@/api/store'
import { ProviderLogo } from '@/ui/domain'

export interface RemoteChoice {
  repo: CodeRepo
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

export function useRemoteChoices(capability: string | undefined, active = true): ShownRemote[] {
  const known = useStore((s) => s.connections)
  const [listed, setListed] = useState<RemoteChoice[]>([])
  const ids = (active ? (known?.connections ?? []) : []).filter((c) => capability && c.capabilities.includes(capability)).map((c) => c.id).join('|')
  useEffect(() => {
    if (!ids) return
    let alive = true
    const each = ids.split('|').map((connection) =>
      api().call(connection, 'code.repos', {}).then((repos) => (repos as CodeRepo[]).filter((repo) => repo.url).map((repo) => ({ repo, connection })), () => []),
    )
    void Promise.all(each).then((all) => {
      if (!alive) return
      const seen = new Set<string | null>()
      setListed(all.flat().filter(({ repo }) => !seen.has(repo.url) && seen.add(repo.url)))
    })
    return () => {
      alive = false
    }
  }, [ids])
  return listed.map((choice) => ({ ...choice, icon: <RemoteLogo capability={capability} connection={choice.connection} /> }))
}

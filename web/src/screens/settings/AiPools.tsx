import type { AiPool, AiRouting } from '@/api/settingsContract'
import { Button, IconButton } from '@/ui/button'
import { Card } from '@/ui/display'
import { Input } from '@/ui/form'
import { Icon } from '@/ui/icon'
import { useT } from '@/i18n'
import { accountUse, blankPool } from './aiRules'
import { RefList, useRefLook } from './AiRefList'

function PoolCard({ pool, routing, pools, onChange, onRemove }: { pool: AiPool; routing: AiRouting; pools: AiPool[]; onChange: (pool: AiPool) => void; onRemove: () => void }) {
  const t = useT()
  const look = useRefLook(routing, pools)
  const name = pool.name.trim() || t('routing.unnamed')
  return (
    <Card data-pool={pool.id} className="space-y-2.5 p-3">
      <div className="flex items-center gap-2">
        <Icon name="layers" size={16} className="shrink-0 text-muted" />
        <Input aria-label={t('routing.poolName')} placeholder={t('routing.unnamed')} value={pool.name} className="h-9 flex-1" onChange={(e) => onChange({ ...pool, name: e.target.value })} />
        <IconButton size="sm" tooltip={t('routing.remove')} aria-label={t('routing.removeNamed', { name })} onClick={onRemove}>
          <Icon name="trash" size={14} />
        </IconButton>
      </div>
      <RefList label={t('routing.accountsOf', { name })} refs={pool.accounts.map(accountUse)} options={look.accountOptions} addLabel={t('routing.addAccount')} look={look} onChange={(refs) => onChange({ ...pool, accounts: refs.flatMap((ref) => ('account' in ref ? [ref.account] : [])) })} />
    </Card>
  )
}

export function PoolsSection({ pools, routing, onChange }: { pools: AiPool[]; routing: AiRouting; onChange: (pools: AiPool[], dropped?: string) => void }) {
  const t = useT()
  return (
    <section aria-labelledby="ai-pools">
      <div className="mb-3 flex items-center gap-3">
        <h2 id="ai-pools" className="flex-1 text-base font-medium text-fg">{t('routing.pools')}</h2>
        <Button size="sm" icon={<Icon name="plus" size={14} />} onClick={() => onChange([...pools, blankPool(t('routing.newPoolName', { n: pools.length + 1 }))])}>{t('routing.addPool')}</Button>
      </div>
      {pools.length === 0 ? (
        <p className="text-sm text-muted">{t('routing.poolsEmpty')}</p>
      ) : (
        <div className="grid gap-3 lg:grid-cols-2">
          {pools.map((pool) => (
            <PoolCard
              key={pool.id}
              pool={pool}
              routing={routing}
              pools={pools}
              onChange={(next) => onChange(pools.map((p) => (p.id === pool.id ? next : p)))}
              onRemove={() => onChange(pools.filter((p) => p.id !== pool.id), pool.id)}
            />
          ))}
        </div>
      )}
    </section>
  )
}

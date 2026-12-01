import { type FormEvent, useEffect, useState } from 'react'
import { api } from '@/api'
import { ApiError } from '@/api/http'
import type { Behavior, Grant, ListProblem, PermissionList } from '@/api/settingsContract'
import { IconButton } from '@/ui/button'
import { Card } from '@/ui/display'
import { ChipPicker } from '@/ui/chipPicker'
import { Icon } from '@/ui/icon'
import { formatDate, useT } from '@/i18n'
import { PermissionsDiscovery } from './PermissionsDiscovery'

type Named = Pick<Grant, 'kind' | 'value' | 'scope'>

const same = (a: Named, b: Named) => a.kind === b.kind && a.value === b.value && JSON.stringify(a.scope ?? null) === JSON.stringify(b.scope ?? null)

const BEHAVIORS: Behavior[] = ['allow', 'ask', 'deny']

export function withBehavior(grants: Grant[], grant: Grant, behavior: Behavior): Grant[] {
  return grants.map((known) => (same(known, grant) ? { ...known, behavior } : known))
}

const LOOK: Record<Behavior, { icon: 'checkCircle' | 'help' | 'stop'; tone: string }> = {
  allow: { icon: 'checkCircle', tone: 'text-success-fg' },
  ask: { icon: 'help', tone: 'text-warning-fg' },
  deny: { icon: 'stop', tone: 'text-danger-fg' },
}

function BehaviorPicker({ value, onChange, name }: { value: Behavior; onChange: (behavior: Behavior) => void; name: string }) {
  const t = useT()
  const label = { allow: t('settings.perm_allow'), ask: t('settings.perm_ask'), deny: t('settings.perm_deny') }
  const options = BEHAVIORS.map((behavior) => ({ value: behavior, label: label[behavior], icon: <Icon name={LOOK[behavior].icon} size={14} className={LOOK[behavior].tone} /> }))
  return <ChipPicker label={t('settings.perm_behaviorOf', { name })} placeholder={t('settings.perm_changeTo')} value={value} options={options} onChange={onChange} />
}

type Loaded = { state: 'loading' } | { state: 'failed' } | { state: 'ready'; grants: Grant[]; problem: ListProblem | null; version?: string }

export function ruleOf(grant: Grant): string {
  if (grant.kind === 'command') return grant.value === '*' ? 'Bash' : `Bash(${grant.value}:*)`
  if (grant.kind === 'site') return `Site(${grant.value})`
  return grant.value
}

const WORD = /^[A-Za-z0-9_.-]+$/

function toolNamed(tool: string): boolean {
  if (!tool.startsWith('mcp__')) return /^[A-Z][A-Za-z0-9]*$/.test(tool)
  const [server, ...rest] = tool.slice(5).split('__')
  const name = rest.join('__')
  return WORD.test(server ?? '') && rest.length === 1 && (name === '*' || WORD.test(name.replace(/\*$/, '')))
}

function siteOf(text: string): string | null {
  let host = text.trim().replace(/^domain:/, '').toLowerCase()
  if (host.includes('://')) {
    try {
      host = new URL(host).hostname
    } catch {
      return null
    }
  }
  const label = '[a-z0-9]([a-z0-9-]*[a-z0-9])?'
  const valid = new RegExp(`^(\\*\\.)?(${label}\\.)+[a-z]{2,}$`).test(host) || host === 'localhost'
  return valid ? host : null
}

export function grantOf(rule: string): Grant | null {
  const text = rule.trim()
  if (!text) return null
  if (text === 'Bash' || text === 'Bash(*)') return { kind: 'command', value: '*' }
  const call = /^(\w+)\((.*)\)$/s.exec(text)
  if (call) {
    const inner = call[2].trim()
    if (call[1] === 'Bash') {
      const command = inner.replace(/:\*$/, '').trim()
      return command && !command.includes('\n') ? { kind: 'command', value: command } : null
    }
    if (call[1] === 'Site' || call[1] === 'WebFetch') {
      const site = siteOf(inner)
      return site ? { kind: 'site', value: site } : null
    }
    return null
  }
  return toolNamed(text) ? { kind: 'tool', value: text } : null
}

function usePermissions() {
  const t = useT()
  const [loaded, setLoaded] = useState<Loaded>({ state: 'loading' })
  const [error, setError] = useState<string | null>(null)
  const ready = (answer: PermissionList) => setLoaded({ state: 'ready', grants: answer.grants, problem: answer.problem ?? null, version: answer.version })
  useEffect(() => {
    let alive = true
    api()
      .permissions()
      .then((answer) => alive && ready(answer))
      .catch(() => alive && setLoaded({ state: 'failed' }))
    return () => {
      alive = false
    }
  }, [])
  const settled = (pending: Promise<PermissionList>) => {
    setError(null)
    pending.then(ready).catch((failed: unknown) => {
      const told = failed instanceof ApiError && (failed.status === 400 || failed.status === 409)
      setError(told ? failed.message : t('settings.perm_saveFailed'))
      if (told && failed.status === 409) api().permissions().then(ready).catch(() => undefined)
    })
  }
  const save = (grants: Grant[]) => settled(api().savePermissions(grants, loaded.state === 'ready' ? loaded.version : undefined))
  const revoke = (grant: Grant) => settled(api().revokePermission(grant))
  return { loaded, error, save, revoke }
}

export function grantNote(grant: Grant, t: ReturnType<typeof useT>): string | null {
  if (grant.source?.via === 'approval') return t('settings.perm_fromApproval', { date: formatDate(grant.source.at, { day: 'numeric', month: 'short' }) })
  if (grant.source?.via === 'defaults') return t('settings.perm_fromDefaults')
  return null
}

function Row({ grant, onBehavior, onRevoke }: { grant: Grant; onBehavior: (behavior: Behavior) => void; onRevoke: () => void }) {
  const t = useT()
  const rule = ruleOf(grant)
  const note = grantNote(grant, t)
  const allows = (grant.behavior ?? 'allow') === 'allow'
  return (
    <li className="group flex items-center gap-3 px-4 py-2">
      <div className="min-w-0 flex-1">
        <code className="block truncate font-mono text-sm text-fg" title={rule}>{rule}</code>
        {note && <p className="truncate text-xs text-muted">{note}</p>}
      </div>
      <BehaviorPicker name={rule} value={grant.behavior ?? 'allow'} onChange={onBehavior} />
      <IconButton size="sm" tooltip={allows ? t('settings.perm_revoke') : t('settings.remove')} aria-label={allows ? t('settings.perm_revokeNamed', { name: rule }) : t('settings.removeNamed', { name: rule })} onClick={onRevoke} className="opacity-60 group-hover:opacity-100">
        <Icon name="close" size={14} />
      </IconButton>
    </li>
  )
}

function Adder({ grants, onAdd }: { grants: Grant[]; onAdd: (grant: Grant) => void }) {
  const t = useT()
  const [value, setValue] = useState('')
  const [problem, setProblem] = useState<string | null>(null)
  const [behavior, setBehavior] = useState<Behavior>('allow')
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!value.trim()) return
    const grant = grantOf(value)
    if (!grant) return setProblem(t('settings.perm_invalid'))
    if (grants.some((known) => same(known, grant))) return setProblem(t('settings.perm_duplicate'))
    onAdd({ ...grant, behavior })
    setValue('')
  }
  return (
    <li>
      <form onSubmit={submit} className="px-4 py-2">
        <div className="flex items-center gap-3">
          <Icon name="plus" size={14} className="text-muted" />
          <input
            aria-label={t('settings.perm_new')}
            aria-invalid={problem !== null}
            placeholder={t('settings.perm_new')}
            value={value}
            onChange={(e) => {
              setValue(e.target.value)
              setProblem(null)
            }}
            className="min-w-0 flex-1 bg-transparent font-mono text-sm text-fg outline-none placeholder:font-sans placeholder:text-muted"
          />
          <BehaviorPicker name={t('settings.perm_new')} value={behavior} onChange={setBehavior} />
        </div>
        {problem && <p role="alert" className="mt-1 pl-[26px] text-xs text-danger-fg">{problem}</p>}
      </form>
    </li>
  )
}

export function BrokenList({ problem }: { problem: ListProblem }) {
  const t = useT()
  return (
    <div role="alert" className="rounded-md bg-danger-soft px-4 py-3 text-sm text-danger-fg">
      {problem.fallback && <p>{problem.fallback === 'last_good' ? t('settings.perm_brokenLastGood') : t('settings.perm_brokenClosed')}</p>}
      {problem.error && <code className="mt-1 block break-all font-mono text-xs text-muted">{problem.error}</code>}
      {problem.dropped && problem.dropped.length > 0 && (
        <p className={problem.fallback ? 'mt-2' : undefined}>
          {t('settings.perm_dropped', { rules: problem.dropped.map(ruleOf).join(', ') })}
        </p>
      )}
    </div>
  )
}

export function PermissionsView() {
  const t = useT()
  const { loaded, error, save, revoke } = usePermissions()
  if (loaded.state === 'loading') return null
  if (loaded.state === 'failed') return <p role="alert" className="text-sm text-danger-fg">{t('settings.perm_loadFailed')}</p>
  const { grants, problem } = loaded
  return (
    <section className="space-y-3">
      {problem && <BrokenList problem={problem} />}
      <PermissionsDiscovery onAdd={(found) => save([...found.filter((grant) => !grants.some((g) => same(g, grant))), ...grants])} />
      <Card>
        <ul aria-label={t('settings.tab_permissions')} className="divide-y">
          <Adder grants={grants} onAdd={(grant) => save([grant, ...grants])} />
          {grants.length === 0 ? <li className="px-4 py-3 text-sm text-muted">{t('settings.perm_empty')}</li> : grants.map((grant) => <Row key={`${grant.kind}:${grant.value}:${JSON.stringify(grant.scope ?? null)}`} grant={grant} onBehavior={(behavior) => save(withBehavior(grants, grant, behavior))} onRevoke={() => revoke(grant)} />)}
        </ul>
      </Card>
      {error && <p role="alert" className="text-sm text-danger-fg">{error}</p>}
    </section>
  )
}

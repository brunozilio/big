import { ApiError } from '../http'
import type { Grant, PermissionList } from '../settingsContract'
import { say } from './say'

const HOUR = 60 * 60 * 1000
const DAY = 24 * HOUR

const sameGrant = (a: Grant, b: Grant) => a.kind === b.kind && a.value === b.value && JSON.stringify(a.scope ?? null) === JSON.stringify(b.scope ?? null)

export function initialGrants(now: number): Grant[] {
  return [
    { kind: 'command', value: 'make preview', expiresAt: now + 30 * DAY - 2 * HOUR, source: { via: 'approval', at: now - 2 * HOUR, session: 's-checkout-42' } },
    { kind: 'tool', value: 'mcp__connectors__desk_retry', expiresAt: now + 25 * DAY, source: { via: 'approval', at: now - 5 * DAY, session: 's-checkout-17' } },
    { kind: 'command', value: 'bun test', expiresAt: now + 27 * DAY, source: { via: 'approval', at: now - 3 * DAY, session: 's-checkout-17' } },
    { kind: 'site', value: 'docs.example.com', expiresAt: now + 12 * DAY, source: { via: 'approval', at: now - 18 * DAY, session: 's-infra-3' } },
    { kind: 'command', value: 'rm -rf build', behavior: 'deny', source: { via: 'settings', at: now - 40 * DAY } },
    { kind: 'site', value: 'example.org', source: { via: 'settings', at: now - 9 * DAY } },
    { kind: 'command', value: 'git push' },
    { kind: 'command', value: 'git status', source: { via: 'defaults', at: now - 60 * DAY } },
    { kind: 'command', value: 'git diff', source: { via: 'defaults', at: now - 60 * DAY } },
    { kind: 'command', value: 'ls', source: { via: 'defaults', at: now - 60 * DAY } },
  ]
}

export function mockPermissions(now: () => number) {
  let grants = initialGrants(now())
  const live = (): PermissionList => ({ grants: grants.filter((grant) => (grant.expiresAt ?? Infinity) > now()), problem: null, version: JSON.stringify(grants) })
  return {
    list: live,
    save: (next: Grant[], version?: string): PermissionList => {
      if (version !== undefined && version !== JSON.stringify(grants)) throw new ApiError(409, 'overtaken', say('overtaken'))
      grants = next.map((grant) => (grant.source || grants.some((known) => sameGrant(known, grant)) ? grant : { ...grant, source: { via: 'settings', at: now() } }))
      return structuredClone(live())
    },
    revoke: (gone: Grant): PermissionList => {
      grants = grants.filter((grant) => !sameGrant(grant, gone))
      return structuredClone(live())
    },
  }
}

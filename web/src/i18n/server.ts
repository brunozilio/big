import type { Said } from '@/api/contract'
import { MESSAGES } from './messages'
import type { MessageKey, T } from '.'

function known(key: string): key is MessageKey {
  return key in MESSAGES['pt-BR']
}

export function spoken(t: T, said: Said | null | undefined, fallback: string): string {
  if (!said) return fallback
  const key = `server.${said.key}`
  return known(key) ? t(key, said.vars) : fallback
}

export function groupName(providers: readonly { group: string; groupLabel?: string | null }[], group: string): string {
  return providers.find((p) => p.group === group && p.groupLabel)?.groupLabel ?? group
}

export function titleOf(t: T, item: { title: string; untitled?: boolean }): string {
  return item.untitled ? t('server.untitled') : item.title
}

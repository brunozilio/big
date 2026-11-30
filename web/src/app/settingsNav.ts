export type SettingsTab = 'connections' | 'ai' | 'library' | 'browser' | 'permissions' | 'memory' | 'applications' | 'routines' | 'usage' | 'audit' | 'appearance' | 'account' | 'people'

export type SettingsGroup = 'workspace' | 'agent' | 'preferences'

export const SETTINGS_GROUPS: readonly { key: SettingsGroup; tabs: readonly SettingsTab[] }[] = [
  { key: 'workspace', tabs: ['connections', 'ai', 'applications', 'routines', 'permissions', 'memory'] },
  { key: 'agent', tabs: ['library', 'browser', 'usage', 'audit'] },
  { key: 'preferences', tabs: ['appearance', 'account', 'people'] },
]

export const SETTINGS_TABS: readonly SettingsTab[] = SETTINGS_GROUPS.flatMap((g) => g.tabs)

const ADMIN_ONLY: readonly SettingsTab[] = ['ai', 'permissions', 'memory', 'browser', 'audit']

export function tabShown(tab: SettingsTab, admin: boolean, author = admin): boolean {
  if (tab === 'people') return admin
  if (tab === 'library') return admin || author
  return admin || !ADMIN_ONLY.includes(tab)
}

export function settingsTab(raw: string | undefined): SettingsTab {
  return SETTINGS_TABS.find((x) => x === raw) ?? 'connections'
}

export function connectTab(provider: string, providers: readonly { key: string; ai?: boolean }[] | undefined): SettingsTab {
  return providers?.find((p) => p.key === provider)?.ai ? 'ai' : 'connections'
}

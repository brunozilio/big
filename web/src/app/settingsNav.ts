export type SettingsTab = 'connections' | 'ai' | 'library' | 'devices' | 'permissions' | 'memory' | 'applications' | 'usage' | 'appearance' | 'account' | 'people'

export type SettingsGroup = 'workspace' | 'agent' | 'preferences'

export const SETTINGS_GROUPS: readonly { key: SettingsGroup; tabs: readonly SettingsTab[] }[] = [
  { key: 'workspace', tabs: ['connections', 'ai', 'applications', 'permissions', 'memory'] },
  { key: 'agent', tabs: ['library', 'devices', 'usage'] },
  { key: 'preferences', tabs: ['appearance', 'account', 'people'] },
]

export const SETTINGS_TABS: readonly SettingsTab[] = SETTINGS_GROUPS.flatMap((g) => g.tabs)

const ADMIN_ONLY: readonly SettingsTab[] = ['ai', 'permissions', 'memory', 'library']

export function tabShown(tab: SettingsTab, admin: boolean): boolean {
  if (tab === 'people') return admin
  return admin || !ADMIN_ONLY.includes(tab)
}

export function tabLabel(tab: SettingsTab, shared: boolean): SettingsTab | 'teams' {
  return tab === 'people' && !shared ? 'teams' : tab
}

export function settingsTab(raw: string | undefined): SettingsTab {
  return SETTINGS_TABS.find((x) => x === raw) ?? 'connections'
}

export function connectTab(provider: string, providers: readonly { key: string; ai?: boolean }[] | undefined): SettingsTab {
  return providers?.find((p) => p.key === provider)?.ai ? 'ai' : 'connections'
}

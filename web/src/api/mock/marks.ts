const hueOf = (name: string): number => [...name].reduce((sum, c) => (sum * 31 + (c.codePointAt(0) ?? 0)) % 360, 7)

const INSTALLED = ((import.meta as { env?: { VITE_MOCK_LOGOS?: Record<string, string> } }).env?.VITE_MOCK_LOGOS ?? {}) as Record<string, string>

const FOLDERS: Record<string, string> = { sonar: 'sonarqube', deployment: 'aws', local: 'llamacpp' }

export function drawn(name: string): string {
  const declared = INSTALLED[FOLDERS[name] ?? name]
  if (declared) return declared
  const initial = (name.trim()[0] ?? '?').toUpperCase().replace(/[^\p{L}\p{N}]/u, '?')
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" rx="6" fill="hsl(${hueOf(name)} 45% 45%)"/><text x="12" y="16.5" text-anchor="middle" font-family="sans-serif" font-size="13" font-weight="600" fill="#fff">${initial}</text></svg>`
}

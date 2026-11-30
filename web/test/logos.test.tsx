import { describe, expect, test } from 'bun:test'
import { render } from '@testing-library/react'
import { mockApi } from '../src/api/mock'
import { ProviderLogo } from '../src/ui/domain'
import { iconData } from '../src/ui/iconData'

describe('marcas', () => {
  test('a marca é a que o conector declara; sem ela aparece a inicial do nome', () => {
    const declared = render(<ProviderLogo logo='<svg viewBox="0 0 8 8"><path d="M1 1h6"/></svg>' name="Acme" />)
    expect(declared.container.querySelector('path')?.getAttribute('d')).toBe('M1 1h6')
    const bare = render(<ProviderLogo logo="acme" name="Zeta" />)
    expect(bare.container.querySelector('svg')).toBeNull()
    expect(bare.container.textContent).toBe('Z')
  })

  test('todo ícone do núcleo segue a cor do texto: nenhuma marca com cor própria', () => {
    expect(Object.entries(iconData).filter(([, icon]) => /="(#|rgb)/i.test(icon.body)).map(([name]) => name)).toEqual([])
  })

  test('no mock toda marca vem desenhada, como o servidor manda', async () => {
    const api = mockApi({ tickMs: 0, delayMs: 0 })
    const { providers } = await api.connections()
    const { models } = await api.models()
    for (const logo of [...providers, ...models].map((one) => one.logo)) expect(logo).toStartWith('<svg')
  })
})

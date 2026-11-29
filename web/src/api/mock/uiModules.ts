import type { UiModule } from '../contract'
import type { UiHost } from '@/plugins/host'
import { say } from './say'

export const EXAMPLE_MODULE = 'mock/ui/example.tsx'

export const EXAMPLE_BLOCK = 'tally'

function example(host: UiHost) {
  const { React } = host
  const h = React.createElement
  host.block(EXAMPLE_BLOCK, ({ block }) => h('p', { className: 'text-base text-fg2' }, say('moduleTally', { count: Number(block.count ?? 0) })))
  host.board((items) => {
    const action = React.useMemo(() => h(host.ui.Button, { size: 'sm', variant: 'ghost' }, say('moduleAction')), [])
    const hidden = React.useMemo(() => new Set<string>(), [items])
    return React.useMemo(() => ({ action, hidden }), [action, hidden])
  })
}

export function mockUiModules(): UiModule[] {
  return [{ id: EXAMPLE_MODULE, load: () => Promise.resolve({ default: example }) }]
}

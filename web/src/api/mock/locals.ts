import { ApiError } from '../http'
import type { LocalModel, SettingsApi } from '../settingsContract'
import { say } from './say'

type Wait = <T>(value: () => T) => Promise<T>

const GB = 1e9
const STEP = 0.35 * GB

const initial = (): LocalModel[] => [
  { provider: 'local', key: 'acme--Inkling-Mini--16GB', name: 'Inkling-Mini-16GB', detail: 'acme/Inkling-Mini', state: 'installing', reason: null, received: 3.3 * GB, total: 15.8 * GB, bytes: 15.8 * GB, run: null },
  { provider: 'local', key: 'acme--Qwen3-8B', name: 'Qwen3-8B', detail: 'acme/Qwen3-8B', state: 'installed', reason: null, received: 0, total: null, bytes: 4.6 * GB, run: 'running' },
  { provider: 'local', key: 'acme--Llama-3B', name: 'Llama-3B', detail: 'acme/Llama-3B', state: 'installed', reason: null, received: 0, total: null, bytes: 2.1 * GB, run: null },
  { provider: 'local', key: 'acme--Gemma-12B', name: 'Gemma-12B', detail: 'acme/Gemma-12B', state: 'paused', reason: say('localCut'), received: 5.1 * GB, total: 7.4 * GB, bytes: 7.4 * GB, run: null },
  { provider: 'local', key: 'acme--Phi-4', name: 'Phi-4', detail: 'acme/Phi-4', state: 'paused', reason: null, received: 1.2 * GB, total: 8.9 * GB, bytes: 8.9 * GB, run: null },
]

export function localsApi(wait: Wait): Pick<SettingsApi, 'localModels' | 'resumeLocalModel' | 'removeLocalModel'> {
  let locals = initial()
  const grown = (m: LocalModel): LocalModel => {
    if (m.state !== 'installing' || m.total === null) return m
    const received = Math.min(m.total, m.received + STEP)
    return received === m.total ? { ...m, received, state: 'installed' } : { ...m, received }
  }
  const held = (provider: string, key: string) => {
    if (!locals.some((m) => m.provider === provider && m.key === key)) throw new ApiError(404, 'not_found', say('localUnknown'))
  }
  return {
    localModels: () =>
      wait(() => {
        locals = locals.map(grown)
        return { locals: structuredClone(locals) }
      }),
    resumeLocalModel: (provider, key) =>
      wait(() => {
        held(provider, key)
        locals = locals.map((m) => (m.key === key ? { ...m, state: 'installing', reason: null } : m))
        return { locals: structuredClone(locals) }
      }),
    removeLocalModel: (provider, key) =>
      wait(() => {
        held(provider, key)
        locals = locals.filter((m) => m.key !== key)
      }),
  }
}

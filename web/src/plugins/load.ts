import { api } from '@/api'
import { host } from './host'
import { addFailure } from './registry'

type Registration = (given: typeof host) => void | Promise<void>

function registrationOf(loaded: unknown): Registration | null {
  const found = loaded && typeof loaded === 'object' && 'default' in loaded ? (loaded as { default: unknown }).default : loaded
  return typeof found === 'function' ? (found as Registration) : null
}

let loading: Promise<void> | null = null

export function loadPlugins(): Promise<void> {
  loading ??= api()
    .uiModules()
    .then((modules) =>
      Promise.all(
        modules.map(async (module) => {
          try {
            const register = registrationOf(await module.load())
            if (!register) throw new Error('no default export')
            await register(host)
          } catch (e) {
            console.warn(`the page module ${module.id} was not loaded`, e)
            addFailure(module.id)
          }
        }),
      ),
    )
    .then(() => undefined)
    .catch(() => undefined)
  return loading
}

export function forgetLoaded() {
  loading = null
}

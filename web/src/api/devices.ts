const WAIT_MS = 150000

export interface PairingAnswer {
  ok: boolean
  reason?: string
}

export function pairingAgent(): string | null {
  return globalThis.document?.documentElement?.dataset.deviceRelay ?? null
}

export function offerPairing(server: string, code: string, waitMs = WAIT_MS): Promise<PairingAnswer> {
  const source = pairingAgent()
  if (!source) return Promise.resolve({ ok: false, reason: 'missing' })
  const id = globalThis.crypto.randomUUID()
  return new Promise((resolve) => {
    const finish = (answer: PairingAnswer) => {
      clearTimeout(timer)
      globalThis.removeEventListener('message', listen)
      resolve(answer)
    }
    const listen = (event: MessageEvent) => {
      if (event.source !== globalThis.window) return
      const data = event.data as { source?: string; type?: string; id?: string; ok?: boolean; reason?: string } | null
      if (data?.source !== source || data.type !== 'device-pair-done' || data.id !== id) return
      finish({ ok: data.ok === true, reason: data.reason })
    }
    const timer = setTimeout(() => finish({ ok: false, reason: 'timeout' }), waitMs)
    globalThis.addEventListener('message', listen)
    globalThis.postMessage({ source, type: 'device-pair', id, server, code }, globalThis.location.origin)
  })
}
